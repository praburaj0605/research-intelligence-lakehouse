#!/usr/bin/env python3
"""Bulk upload to a project (EN-1.6, TD-061): files and whole folders,
resumable, scriptable. Python 3.9+, standard library only.

  export RDL_TOKEN=...                      # an access token (sign in, or `dev-token` locally)
  python3 rdl-upload.py --api https://research.uni.edu/api \\
      --tenant <workspace id> --project <project id> data/ survey.csv

Each file becomes one upload, named after its path below the folder given
(`visits/2024.csv` → `visits__2024.csv`). Progress is kept in a state file
(default `.rdl-upload-state.json`), so running the same command again skips
finished files and resumes a file from its first part not yet sent. Transient
failures (network, 429, 5xx) are retried. Exit status: 0 when every file was
uploaded, 1 otherwise; `--json` prints one result per file for scripts.
"""
import argparse, json, os, pathlib, sys, time, urllib.error, urllib.request

RETRIES = 5


class ApiError(Exception):
    def __init__(self, status, message):
        super().__init__(f"{status}: {message}")
        self.status = status


def call(api, token, method, path, body=None, data=None, sleep=time.sleep):
    """One request with retries on transient failures; returns the JSON reply (or None)."""
    url = api.rstrip("/") + path
    headers = {"authorization": f"Bearer {token}"}
    if body is not None:
        data = json.dumps(body).encode()
        headers["content-type"] = "application/json"
    elif data is not None:
        headers["content-type"] = "application/octet-stream"
    for attempt in range(RETRIES):
        req = urllib.request.Request(url, data=data, method=method, headers=headers)
        try:
            with urllib.request.urlopen(req, timeout=300) as r:
                raw = r.read()
                return json.loads(raw) if raw else None
        except urllib.error.HTTPError as e:
            raw = e.read()
            try:
                message = json.loads(raw)["error"]["message"]
            except Exception:
                message = raw.decode(errors="replace")[:200] or e.reason
            if e.code in (429, 500, 502, 503, 504) and attempt < RETRIES - 1:
                sleep(2 ** attempt)
                continue
            raise ApiError(e.code, message) from None
        except (urllib.error.URLError, TimeoutError, ConnectionError) as e:
            if attempt < RETRIES - 1:
                sleep(2 ** attempt)
                continue
            raise ApiError(0, f"could not reach the API: {e}") from None


def files_in(paths):
    """(path, upload name) for every non-hidden file, in a stable order."""
    out = []
    for p in map(pathlib.Path, paths):
        if p.is_file():
            out.append((p, p.name))
        elif p.is_dir():
            for f in sorted(p.rglob("*")):
                rel = f.relative_to(p)
                if f.is_file() and not any(part.startswith(".") for part in rel.parts):
                    out.append((f, "__".join(rel.parts)))
        else:
            raise SystemExit(f"{p}: no such file or folder")
    names = [n for _, n in out]
    dup = {n for n in names if names.count(n) > 1}
    if dup:
        raise SystemExit(f"two files would get the same name: {', '.join(sorted(dup))}")
    return out


def upload(args, path, name, state, save, sleep=time.sleep):
    size = path.stat().st_size
    key = f"{args.project}:{path.resolve()}:{size}:{int(path.stat().st_mtime)}"
    entry = state.setdefault(key, {})
    if entry.get("done"):
        return {"file": str(path), "status": "skipped", "file_id": entry.get("file_id")}
    t, p = args.tenant, args.project
    if not entry.get("session"):
        r = call(args.api, args.token, "POST", f"/v1/tenants/{t}/projects/{p}/uploads", {"file_name": name, "size": size}, sleep=sleep)
        part = min(args.part_mb * 1024 * 1024 if args.part_mb else r["recommended_part_size"], r["max_part_size"])
        entry.update(session=r["session"]["id"], part_size=part, parts=[])
        save()
    session, part_size = entry["session"], entry["part_size"]
    with path.open("rb") as f:
        n = 1
        while True:
            chunk = f.read(part_size)
            if not chunk and n > 1:
                break
            if n not in entry["parts"]:
                call(args.api, args.token, "PUT", f"/v1/tenants/{t}/uploads/{session}/parts/{n}", data=chunk, sleep=sleep)
                entry["parts"].append(n)
                save()
            n += 1
            if not chunk:
                break
    r = call(args.api, args.token, "POST", f"/v1/tenants/{t}/uploads/{session}/complete", sleep=sleep)
    entry.update(done=True, file_id=((r or {}).get("file") or {}).get("id"))
    save()
    return {"file": str(path), "status": "uploaded", "file_id": entry["file_id"]}


def main(argv=None, sleep=time.sleep):
    a = argparse.ArgumentParser(description="Upload files and folders to a project, resumably.")
    a.add_argument("paths", nargs="+", help="files and folders to upload")
    a.add_argument("--api", default=os.environ.get("RDL_API"), help="API address, e.g. https://research.uni.edu/api (or RDL_API)")
    a.add_argument("--token", default=os.environ.get("RDL_TOKEN"), help="access token (or RDL_TOKEN; prefer the variable, so it stays out of shell history)")
    a.add_argument("--tenant", required=True, help="workspace (tenant) id")
    a.add_argument("--project", required=True, help="project id")
    a.add_argument("--state", default=".rdl-upload-state.json", help="where progress is kept")
    a.add_argument("--part-mb", type=int, help="part size in MB (default: the server's recommendation)")
    a.add_argument("--dry-run", action="store_true", help="list what would be uploaded")
    a.add_argument("--json", action="store_true", help="print one JSON result per file")
    args = a.parse_args(argv)
    if not args.api or not args.token:
        a.error("--api and a token (RDL_TOKEN) are required")
    todo = files_in(args.paths)
    if args.dry_run:
        for path, name in todo:
            print(f"{path} -> {name} ({path.stat().st_size} bytes)")
        return 0
    state_path = pathlib.Path(args.state)
    state = json.loads(state_path.read_text()) if state_path.exists() else {}

    def save():
        tmp = state_path.with_suffix(".tmp")
        tmp.write_text(json.dumps(state, indent=1))
        tmp.replace(state_path)

    failed = 0
    for path, name in todo:
        try:
            r = upload(args, path, name, state, save, sleep=sleep)
        except ApiError as e:
            failed += 1
            r = {"file": str(path), "status": "failed", "error": str(e)}
            # An expired or unknown session cannot be resumed: start it again next time.
            if e.status in (404, 409, 410):
                for k in list(state):
                    if k.endswith(f":{path.resolve()}:{path.stat().st_size}:{int(path.stat().st_mtime)}") and not state[k].get("done"):
                        del state[k]
                save()
        print(json.dumps(r) if args.json else f"{r['status']:>8}  {r['file']}" + (f"  ({r['error']})" if "error" in r else ""))
    if not args.json:
        print(f"{len(todo) - failed} of {len(todo)} files done" + (f"; {failed} failed: run the same command again to retry" if failed else ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
