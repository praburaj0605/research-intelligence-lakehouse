# Current Task
_Last updated: 2026-11-27 (Session 5)_

## Done this session
- M3 CI-verified (run 45753992432). M4 AI copilot CI-verified (run 45761195183, all jobs green).
- M5 reproducible statistics (TD-028): engine, `rdl-stats`, migration 0016, API, statistics worker, Analyze page. CI run 45765106076: rust and web green (engine tests, pip-audit, real-engine tests); containers pending.
- M6 Report Studio (TD-029). M4, M5 and M6 are all CI-verified (runs 45761195183, 45765106076, 45767330325, every job green).
- ID-005 / US-3.5 project-level access (TD-030), commit 2e292d0.
- US-10.1 sensitivity labels (TD-031): migration 0019, classification API, export blocks, copilot exclusions, Sensitivity card. Local: 159 Rust + 45 web tests.

## Next
1. Confirm CI for the project-access commit.
2. Copilot uses statistics tools: plan may propose an allow-listed analysis (parameters only), approved like SQL; the answer cites the statistical result as evidence (doc 03).
3. M8 institutional items that need no external input: US-10.3/10.5 governance (sensitivity labels, retention/erasure, policy), US-1.2/1.5; DG-7 threat model.
4. KI-027 engine sandbox (separate UID and no network); KI-028 hash-pinned Python lock.
5. US-1.2 staging/prod, US-1.5 flags/secrets, US-7.8 rerun button.

## Needs the user
- A model provider and API key for real copilot use and evaluation (`RDL_AI__PROVIDER`, `RDL_AI__API_KEY`, `RDL_AI__MODEL`).
- M7 pilot users.
