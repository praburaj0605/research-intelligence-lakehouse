"""Tests for rdl-upload.py against a small fake API (EN-1.6)."""
import importlib.util, io, json, pathlib, sys, tempfile, threading, unittest
from contextlib import redirect_stdout
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

spec = importlib.util.spec_from_file_location("rdl_upload", pathlib.Path(__file__).with_name("rdl-upload.py"))
up = importlib.util.module_from_spec(spec)
spec.loader.exec_module(up)


class Fake:
    """Records sessions and parts; `fail` maps (session index, part) → status codes to answer first."""

    def __init__(self):
        self.sessions, self.parts, self.completed, self.fail, self.gone = [], {}, [], {}, set()


def handler(fake):
    class H(BaseHTTPRequestHandler):
        def log_message(self, *a):
            pass

        def reply(self, code, body=None):
            data = json.dumps(body).encode() if body is not None else b""
            self.send_response(code)
            self.send_header("content-length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_POST(self):
            n = int(self.headers.get("content-length") or 0)
            body = json.loads(self.rfile.read(n) or b"null")
            assert self.headers["authorization"] == "Bearer tok"
            if self.path.endswith("/uploads"):
                sid = f"s{len(fake.sessions)}"
                fake.sessions.append((sid, body["file_name"], body["size"]))
                return self.reply(201, {"session": {"id": sid}, "recommended_part_size": 4, "max_part_size": 1 << 20, "max_parts": 1000})
            sid = self.path.split("/")[-2]
            if sid in fake.gone:
                return self.reply(404, {"error": {"message": "Not found."}})
            fake.completed.append(sid)
            return self.reply(202, {"file": {"id": f"f-{sid}"}, "job": {"id": "j"}})

        def do_PUT(self):
            n = int(self.headers.get("content-length") or 0)
            data = self.rfile.read(n)
            parts = self.path.split("/")
            sid, part = parts[-3], int(parts[-1])
            codes = fake.fail.get((sid, part))
            if codes:
                return self.reply(codes.pop(0), {"error": {"message": "busy"}})
            if sid in fake.gone:
                return self.reply(404, {"error": {"message": "Not found."}})
            fake.parts.setdefault(sid, {})[part] = data
            return self.reply(200, {})

    return H


class UploadTests(unittest.TestCase):
    def setUp(self):
        self.fake = Fake()
        self.srv = ThreadingHTTPServer(("127.0.0.1", 0), handler(self.fake))
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()
        self.dir = pathlib.Path(tempfile.mkdtemp())
        (self.dir / "data" / "visits").mkdir(parents=True)
        (self.dir / "data" / "visits" / "2024.csv").write_text("a,b\n1,2\n")  # 8 bytes: 2 parts of 4
        (self.dir / "data" / ".hidden").write_text("x")
        (self.dir / "survey.csv").write_text("q\n1\n")

    def tearDown(self):
        self.srv.shutdown()

    def run_cli(self, *extra):
        out = io.StringIO()
        with redirect_stdout(out):
            code = up.main(["--api", f"http://127.0.0.1:{self.srv.server_port}", "--token", "tok", "--tenant", "t1", "--project", "p1",
                            "--state", str(self.dir / "state.json"), "--json", str(self.dir / "data"), str(self.dir / "survey.csv"), *extra],
                           sleep=lambda s: None)
        return code, [json.loads(l) for l in out.getvalue().splitlines()]

    def test_uploads_folders_and_files_with_unique_names(self):
        code, results = self.run_cli()
        self.assertEqual(code, 0)
        self.assertEqual([s[1] for s in self.fake.sessions], ["visits__2024.csv", "survey.csv"])
        self.assertEqual(b"".join(v for _, v in sorted(self.fake.parts["s0"].items())), b"a,b\n1,2\n")
        self.assertEqual([r["status"] for r in results], ["uploaded", "uploaded"])
        self.assertEqual(results[0]["file_id"], "f-s0")

    def test_resumes_where_it_stopped_and_skips_finished_files(self):
        # Part 2 of the first file keeps failing: that file fails, the next one is uploaded.
        self.fake.fail[("s0", 2)] = [503] * up.RETRIES
        code, results = self.run_cli()
        self.assertEqual((code, [r["status"] for r in results]), (1, ["failed", "uploaded"]))
        self.assertEqual(sorted(self.fake.parts["s0"]), [1])
        # Again: the same session continues from part 2; the finished file is skipped.
        self.fake.parts["s0"].clear()
        code, results = self.run_cli()
        self.assertEqual((code, [r["status"] for r in results]), (0, ["uploaded", "skipped"]))
        self.assertEqual(sorted(self.fake.parts["s0"]), [2], "part 1 was not sent again")
        self.assertEqual(len(self.fake.sessions), 2, "no new session for the resumed file")

    def test_retries_transient_errors(self):
        self.fake.fail[("s0", 1)] = [503, 429]
        code, _ = self.run_cli()
        self.assertEqual(code, 0)

    def test_an_expired_session_starts_again_next_time(self):
        self.fake.fail[("s0", 2)] = [503] * up.RETRIES
        self.run_cli()
        self.fake.gone.add("s0")
        code, results = self.run_cli()
        self.assertEqual(results[0]["status"], "failed")
        code, results = self.run_cli()
        self.assertEqual((code, results[0]["status"]), (0, "uploaded"))
        self.assertEqual(self.fake.sessions[-1][1], "visits__2024.csv", "a fresh session")

    def test_refuses_two_files_with_the_same_name(self):
        (self.dir / "other").mkdir()
        (self.dir / "other" / "survey.csv").write_text("z")
        with self.assertRaises(SystemExit):
            up.files_in([self.dir / "survey.csv", self.dir / "other"])


if __name__ == "__main__":
    unittest.main()
