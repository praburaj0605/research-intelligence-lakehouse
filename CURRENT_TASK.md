# Current Task
_Last updated: 2026-11-26 (Session 5)_

## Done this session
- M3 CI-verified (run 45753992432). M4 AI copilot CI-verified (run 45761195183, all jobs green).
- M5 reproducible statistics (TD-028): `services/stats` engine, `rdl-stats`, migration 0016, API, statistics worker image and compose service, Analyze page. Commit 624f1e4; CI pending.

## Next
1. Confirm CI for 624f1e4 (new: engine tests + pip-audit in the rust job, stats-worker image and smoke test in containers).
2. Copilot uses statistics tools: plan may propose an allow-listed analysis (parameters only), approved like SQL; the answer cites the statistical result as evidence (doc 03).
3. M6 reports (US-9.4, US-9.5 bundle): report from runs with methodology, results, figures, caveats and evidence links; export.
4. KI-027 engine sandbox (separate UID and no network); KI-028 hash-pinned Python lock.
5. US-1.2 staging/prod, US-1.5 flags/secrets, US-7.8 rerun button.

## Needs the user
- A model provider and API key for real copilot use and evaluation (`RDL_AI__PROVIDER`, `RDL_AI__API_KEY`, `RDL_AI__MODEL`).
- M7 pilot users.
