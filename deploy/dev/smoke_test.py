"""Smoke test for the dev compose stack (KI-003). Standard library only.

Checks: API readiness, dev-token auth, personal tenant provisioning, project
create/read, audit trail, unauthenticated rejection, and basic S3 reachability
of RustFS.
"""
import base64, hashlib, hmac, io, json, os, sys, time, urllib.error, urllib.request, zipfile

API = os.environ.get("API", "http://localhost:8080")
S3 = os.environ.get("S3", "http://localhost:9000")
WEB = os.environ.get("WEB", "http://localhost:8081")
CATALOG = os.environ.get("CATALOG", "http://localhost:8181/catalog")


def env_file(path=".env"):
    vals = {}
    with open(path) as f:
        for line in f:
            line = line.strip()
            if line and not line.startswith("#") and "=" in line:
                k, v = line.split("=", 1)
                vals[k] = v
    return vals


def b64(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def dev_token(secret, sub):
    header = b64(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
    claims = {"sub": sub, "iss": "rdl-dev", "aud": "rdl-api", "exp": int(time.time()) + 600, "email": f"{sub}@example.org"}
    payload = b64(json.dumps(claims).encode())
    sig = hmac.new(secret.encode(), f"{header}.{payload}".encode(), hashlib.sha256).digest()
    return f"{header}.{payload}.{b64(sig)}"


def call(method, path, token=None, body=None):
    req = urllib.request.Request(API + path, method=method)
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    data = None
    if body is not None:
        data = json.dumps(body).encode()
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, data, timeout=10) as r:
            raw = r.read()
            return r.status, json.loads(raw) if raw and raw[:1] in b"[{" else raw.decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def wait_ready(url, seconds=180):
    deadline = time.time() + seconds
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=3) as r:
                if r.status < 500:
                    return
        except urllib.error.HTTPError as e:
            if e.code < 500:
                return
        except Exception:
            pass
        time.sleep(2)
    sys.exit(f"timed out waiting for {url}")


def check(cond, msg):
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond:
        sys.exit(1)


def main():
    env = env_file()
    wait_ready(API + "/readyz")
    check(call("GET", "/readyz") == (200, "ready"), "API ready (migrations ran, DB reachable as non-superuser)")
    check(call("GET", "/v1/me")[0] == 401, "unauthenticated request rejected")
    tok = dev_token(env["RDL_AUTH__HS256_SECRET"], "smoke-alice")
    st, me = call("GET", "/v1/me", tok)
    check(st == 200 and me["tenants"][0]["kind"] == "personal", "first sign-in provisions personal tenant")
    tid = me["personal_tenant_id"]
    st, ws = call("GET", f"/v1/tenants/{tid}/workspaces", tok)
    check(st == 200 and ws[0]["name"] == "Personal", "personal workspace exists")
    st, p = call("POST", f"/v1/tenants/{tid}/workspaces/{ws[0]['id']}/projects", tok, {"title": "Smoke study", "domain": "education"})
    check(st == 201, "project created")
    st, got = call("GET", f"/v1/tenants/{tid}/projects/{p['id']}", tok)
    check(st == 200 and got["title"] == "Smoke study", "project readable")
    st, audit = call("GET", f"/v1/tenants/{tid}/audit", tok)
    actions = [e["action"] for e in audit["events"]] if st == 200 else []
    check(actions[:2] == ["project.create", "tenant.provision"], f"audit trail recorded: {actions}")
    other = dev_token(env["RDL_AUTH__HS256_SECRET"], "smoke-bob")
    check(call("GET", f"/v1/tenants/{tid}/projects/{p['id']}", other)[0] == 404, "other user cannot see the project")
    # Upload a CSV through the resumable API and wait for the worker to ingest it.
    csv = b"student_id,score\n1,91.5\n2,78\n3,88\n"
    st, sess = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/uploads", tok, {"file_name": "grades.csv", "size": len(csv)})
    check(st == 201, "upload session created")
    uid = sess["session"]["id"]
    req = urllib.request.Request(API + f"/v1/tenants/{tid}/uploads/{uid}/parts/1", data=csv, method="PUT")
    req.add_header("Authorization", f"Bearer {tok}")
    req.add_header("Content-Type", "application/octet-stream")
    with urllib.request.urlopen(req, timeout=10) as r:
        check(r.status == 200, "part uploaded to RustFS staging")
    st, done = call("POST", f"/v1/tenants/{tid}/uploads/{uid}/complete", tok)
    check(st == 202 and done["job"]["kind"] == "ingest.file", "upload completed; ingestion queued")
    fid = done["file"]["id"]
    deadline = time.time() + 90
    f = {}
    while time.time() < deadline:
        st, f = call("GET", f"/v1/tenants/{tid}/files/{fid}", tok)
        if f.get("status") in ("ready", "rejected", "failed"):
            break
        time.sleep(1)
    check(f.get("status") == "ready" and f.get("row_count") == 3 and f.get("column_count") == 2,
          f"worker ingested the CSV (status={f.get('status')}, rows={f.get('row_count')})")
    st, job = call("GET", f"/v1/tenants/{tid}/jobs/{done['job']['id']}", tok)
    check(job.get("status") == "succeeded", "ingest job succeeded")
    deadline = time.time() + 60
    prof = {}
    while time.time() < deadline:
        st, prof = call("GET", f"/v1/tenants/{tid}/files/{fid}/profile", tok)
        if st == 200:
            break
        time.sleep(1)
    score = next((c for c in prof.get("columns", []) if c.get("name") == "score"), {})
    check(st == 200 and prof.get("row_count") == 3 and score.get("numeric", {}).get("max") == 91.5,
          f"worker profiled the file (status={st}, rows={prof.get('row_count')})")

    # US-6.2: the worker writes a silver Iceberg table through Lakekeeper.
    deadline = time.time() + 120
    tbl = {}
    while time.time() < deadline:
        st, tbl = call("GET", f"/v1/tenants/{tid}/files/{fid}/table", tok)
        if st == 200:
            break
        time.sleep(1)
    check(st == 200 and tbl.get("row_count") == 3 and tbl.get("column_count") == 2,
          f"worker wrote the Iceberg table (status={st}, rows={tbl.get('row_count')})")
    check("location" not in tbl, "table response hides the storage location")
    # Cross-check with the catalog itself (an external engine's view).
    cfg = json.loads(urllib.request.urlopen(CATALOG + "/v1/config?warehouse=rdl", timeout=10).read())
    prefix = cfg.get("overrides", {}).get("prefix") or cfg.get("defaults", {}).get("prefix")
    meta = json.loads(urllib.request.urlopen(
        f"{CATALOG}/v1/{prefix}/namespaces/{tbl['catalog_namespace']}/tables/{tbl['table_name']}", timeout=10).read())
    check(str(meta["metadata"]["current-snapshot-id"]) == tbl.get("snapshot_id"),
          "catalog's current snapshot matches the registry")
    loc = meta["metadata"]["location"]
    check(loc.startswith(f"s3://rdl-dev/tenants/{tid}/projects/{p['id']}/silver/tables/"),
          f"table stored under the tenant's silver prefix ({loc})")

    # US-6.3: read-only SQL over the project's tables, by alias.
    st, r = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/query", tok,
                 {"sql": f"SELECT count(*) AS n, max(score) AS top FROM {tbl['alias']}"})
    check(st == 200 and r.get("rows") == [["3", 91.5]], f"SQL over the Iceberg table (status={st}, rows={r.get('rows')})")
    st, r = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/query", tok, {"sql": f"DELETE FROM {tbl['alias']}"})
    check(st == 403, f"write statements refused (status={st})")

    # US-6.4: a background run on the worker, its stored result paged back.
    st, run = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/query-runs", tok,
                   {"sql": f"SELECT * FROM {tbl['alias']} ORDER BY score DESC"})
    check(st == 202, f"background query queued (status={st})")
    deadline = time.time() + 120
    while time.time() < deadline:
        st, run = call("GET", f"/v1/tenants/{tid}/query-runs/{run['id']}", tok)
        if run.get("status") in ("succeeded", "failed", "cancelled"):
            break
        time.sleep(1)
    check(run.get("status") == "succeeded" and run.get("row_count") == 3,
          f"worker ran the query (status={run.get('status')}, error={run.get('error_message')})")
    st, page = call("GET", f"/v1/tenants/{tid}/query-runs/{run['id']}/results?limit=1", tok)
    check(st == 200 and page.get("rows") and page["rows"][0][1] == 91.5, f"stored result paged back (status={st})")

    # M5: a statistical run on the statistics worker, then a pinned rerun
    # that must reproduce the result exactly (same output hash).
    def stats_wait(rid):
        deadline = time.time() + 180
        while time.time() < deadline:
            st, r = call("GET", f"/v1/tenants/{tid}/stats-runs/{rid}", tok)
            if r.get("status") in ("succeeded", "failed", "cancelled"):
                return r
            time.sleep(1)
        return r
    st, sr = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/stats-runs", tok,
                  {"analysis": "correlation", "table": tbl["alias"], "params": {"x": "student_id", "y": "score", "method": "pearson"}})
    check(st == 202, f"statistical run queued (status={st}, body={sr})")
    sr = stats_wait(sr["id"])
    check(sr.get("status") == "succeeded" and sr["result"]["n"] == 3,
          f"statistics worker ran the analysis (status={sr.get('status')}, error={sr.get('error_message')})")
    check(sr["engine"]["engine_version"] == "1" and len(sr["output_sha256"]) == 64, f"engine versions and output hash recorded ({sr['engine']})")
    # KI-027: the engine ran confined by Landlock inside the container.
    check(str(sr["engine"].get("sandbox") or "").startswith("landlock-abi"), f"engine ran in the Landlock sandbox ({sr['engine'].get('sandbox')})")
    st, rr = call("POST", f"/v1/tenants/{tid}/stats-runs/{sr['id']}/rerun", tok, {"data": "pinned"})
    rr = stats_wait(rr["id"])
    check(rr.get("output_sha256") == sr["output_sha256"], "pinned rerun reproduces the result exactly")

    # M6: a report citing the query and the analysis, finalized and exported.
    st, rep = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/reports", tok, {"title": "Smoke report"})
    check(st == 201, f"report created (status={st})")
    blocks = [{"type": "text", "heading": "Question", "body": "Does the score track the id?"},
              {"type": "query_run", "id": run["id"], "note": ""}, {"type": "stats_run", "id": sr["id"], "note": ""}]
    st, _ = call("PUT", f"/v1/tenants/{tid}/reports/{rep['id']}", tok, {"title": "Smoke report", "blocks": blocks})
    st, fin = call("POST", f"/v1/tenants/{tid}/reports/{rep['id']}/finalize", tok)
    check(st == 200 and fin["status"] == "final" and len(fin["document_sha256"]) == 64, f"report finalized (status={st}, body={fin})")
    req = urllib.request.Request(API + f"/v1/tenants/{tid}/reports/{rep['id']}/export/bundle.zip")
    req.add_header("Authorization", f"Bearer {tok}")
    body = urllib.request.urlopen(req, timeout=30).read()
    import io, zipfile
    names = zipfile.ZipFile(io.BytesIO(body)).namelist()
    check({"report.html", "manifest.json", "stats/S1/reproduce.py", "queries/Q1.sql"} <= set(names), f"reproducibility bundle exported ({names})")

    # KI-016: the EICAR test file must be rejected by the malware scan. Built
    # reversed at run time so this script never trips antivirus on its own.
    eicar = r"*H+H$!ELIF-TSET-SURIVITNA-DRADNATS-RACIE$}7)CC7)^P(45XZP\4[PA@%P!O5X"[::-1].encode()
    st, sess = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/uploads", tok, {"file_name": "notes.csv", "size": len(eicar)})
    uid = sess["session"]["id"]
    req = urllib.request.Request(API + f"/v1/tenants/{tid}/uploads/{uid}/parts/1", data=eicar, method="PUT")
    req.add_header("Authorization", f"Bearer {tok}")
    req.add_header("Content-Type", "application/octet-stream")
    urllib.request.urlopen(req, timeout=10).read()
    st, done = call("POST", f"/v1/tenants/{tid}/uploads/{uid}/complete", tok)
    fid = done["file"]["id"]
    deadline = time.time() + 120
    while time.time() < deadline:
        st, f = call("GET", f"/v1/tenants/{tid}/files/{fid}", tok)
        if f.get("status") in ("ready", "rejected", "failed"):
            break
        time.sleep(1)
    check(f.get("status") == "rejected" and "malware" in (f.get("rejection_reason") or ""),
          f"EICAR upload rejected by ClamAV (status={f.get('status')}, reason={f.get('rejection_reason')})")

    # US-10.3: archive, then erase the project (Iceberg tables via Lakekeeper,
    # objects in RustFS, then rows) and confirm it is gone.
    st, arch = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/archive", tok)
    check(st == 200 and arch.get("archived_at"), f"project archived (status={st}, body={arch})")
    # US-10.3: an archived project can still be exported (tables read through
    # Lakekeeper, originals from RustFS), and the archive matches its checksum.
    st, ex = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/exports", tok)
    check(st == 202, f"export queued (status={st}, body={ex})")
    deadline = time.time() + 180
    while time.time() < deadline:
        st, exports = call("GET", f"/v1/tenants/{tid}/projects/{p['id']}/exports", tok)
        e = next((x for x in exports if x["id"] == ex["id"]), {})
        if e.get("status") in ("succeeded", "failed", "cancelled"):
            break
        time.sleep(1)
    check(e.get("status") == "succeeded", f"export built (status={e.get('status')}, error={e.get('error')})")
    req = urllib.request.Request(API + f"/v1/tenants/{tid}/projects/{p['id']}/exports/{ex['id']}/download")
    req.add_header("Authorization", f"Bearer {tok}")
    with urllib.request.urlopen(req, timeout=60) as r:
        archive = r.read()
    check(hashlib.sha256(archive).hexdigest() == e.get("sha256"), "export archive matches its checksum")
    names = zipfile.ZipFile(io.BytesIO(archive)).namelist()
    check("manifest.json" in names and any(n.startswith("tables/") and n.endswith("/data.parquet") for n in names)
          and any(n.startswith("originals/") for n in names), f"export holds tables, originals and a manifest ({len(names)} files)")
    st, d = call("POST", f"/v1/tenants/{tid}/projects/{p['id']}/deletion", tok, {"confirm_title": p["title"], "reason": "smoke test"})
    check(st == 202, f"deletion queued (status={st}, body={d})")
    deadline = time.time() + 180
    while time.time() < deadline:
        st, job = call("GET", f"/v1/tenants/{tid}/jobs/{d['job_id']}", tok)
        if job.get("status") in ("succeeded", "failed", "cancelled"):
            break
        time.sleep(1)
    check(job.get("status") == "succeeded", f"erasure job finished (status={job.get('status')}, error={job.get('error')}, result={job.get('result')})")
    st, _ = call("GET", f"/v1/tenants/{tid}/projects/{p['id']}", tok)
    check(st == 404, f"deleted project is gone (status={st})")

    st, spec = call("GET", "/openapi.json")
    check(st == 200 and spec["openapi"].startswith("3.1"), "OpenAPI contract served")
    wait_ready(S3 + "/", 60)
    print("PASS RustFS S3 endpoint reachable")

    # US-1.2: the web image serves the app with its security headers and
    # proxies /api to the API.
    wait_ready(WEB + "/healthz", 120)
    res = urllib.request.urlopen(WEB + "/projects", timeout=10)
    html = res.read().decode()
    csp = res.headers.get("Content-Security-Policy", "")
    check("Research Intelligence Lakehouse" in html and "/config.js" in html, "web UI served with SPA fallback")
    check("frame-ancestors 'none'" in csp and "script-src 'self'" in csp, f"web UI sends a strict CSP ({csp})")
    cfg = urllib.request.urlopen(WEB + "/config.js", timeout=10).read().decode()
    check("__RDL_CONFIG__" in cfg, "runtime configuration served")
    check(urllib.request.urlopen(WEB + "/api/healthz", timeout=10).status == 200, "web proxies /api to the API")
    print("smoke test passed")


if __name__ == "__main__":
    main()
