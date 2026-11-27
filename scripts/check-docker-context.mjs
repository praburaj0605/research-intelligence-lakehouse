#!/usr/bin/env node
// Checks what `docker build` would send from the repository root (TD-049), using Docker's own
// .dockerignore matching rules (@balena/dockerignore):
//   - every path the Dockerfiles COPY from the context is sent,
//   - no build output, dependencies or secrets are sent,
//   - the context stays small.
// Usage: NODE_PATH=<dir with @balena/dockerignore> node scripts/check-docker-context.mjs [--report]
import { readFileSync, readdirSync, statSync } from "node:fs";
import { createRequire } from "node:module";
import { join, relative } from "node:path";

const require = createRequire(join(process.env.NODE_PATH ?? process.cwd(), "x.js"));
const ignore = require("@balena/dockerignore");
const root = new URL("..", import.meta.url).pathname;
const ig = ignore({ ignorecase: false }).add(readFileSync(join(root, ".dockerignore"), "utf8"));

const sent = [];
let bytes = 0;
let skipped = 0;
(function walk(dir) {
  for (const name of readdirSync(dir)) {
    const abs = join(dir, name);
    const rel = relative(root, abs);
    if (rel === ".git") continue; // Docker excludes nothing by default, but .git is never COPY'd
    const st = statSync(abs);
    if (st.isDirectory()) {
      walk(abs);
    } else if (ig.ignores(rel)) {
      skipped += st.size;
    } else {
      sent.push(rel);
      bytes += st.size;
    }
  }
})(root);

const fail = [];
// Every context path the Dockerfiles copy must be present.
for (const f of readdirSync(join(root, "deploy/docker")).filter((n) => n.endsWith(".Dockerfile"))) {
  for (const line of readFileSync(join(root, "deploy/docker", f), "utf8").split("\n")) {
    const m = /^COPY\s+(?!--from)(.+)\s+\S+$/.exec(line.trim());
    if (!m) continue;
    for (const src of m[1].split(/\s+/)) {
      const ok = sent.some((p) => p === src || p.startsWith(src.replace(/\/?$/, "/")));
      if (!ok) fail.push(`${f}: COPY ${src} would find nothing in the context`);
    }
  }
}
const forbidden = /(^|\/)(target|node_modules|dist|coverage|__pycache__|\.venv)\/|(^|\/)\.env(\.|$)|\.(pem|key|pyc)$/;
for (const p of sent) if (forbidden.test(p)) fail.push(`would send ${p}`);
const mb = bytes / 1048576;
if (mb > 50) fail.push(`context is ${mb.toFixed(1)} MB (limit 50 MB)`);

console.log(`context: ${sent.length} files, ${mb.toFixed(1)} MB sent; ${(skipped / 1048576).toFixed(0)} MB left out`);
if (process.argv.includes("--report")) console.log(sent.join("\n"));
if (fail.length) {
  console.error(fail.join("\n"));
  process.exit(1);
}
console.log("docker context OK");
