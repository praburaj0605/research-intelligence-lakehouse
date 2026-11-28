# Current Task

## Next: Phase I – Enhancements (confirmed 2026-11-28, before the M7 pilot)
30 items in BACKLOG_TRACKER.md (EN-1.1 … EN-6.2). P1 order: EN-1.5 connector safety → EN-1.1 database import → EN-1.2 re-import; EN-2.1 register Iceberg tables; EN-3.1 Azure Blob, EN-3.2 GCS → EN-3.4 reference deployments; EN-4.1 Bedrock, EN-4.3 Azure OpenAI; EN-5.1 IdP guides, EN-5.2 per-organisation IdP → EN-5.3 SAML.
Done: EN-1.5, EN-1.1, EN-1.2 and EN-1.3 (TD-051). EN-2.1 done (TD-052). EN-3.1, 3.2, 3.3 done (TD-053); EN-3.4 blocked on cloud accounts. EN-4.1, 4.3 done (TD-054). EN-5.1–5.3 done (TD-055). All P1 items are done except EN-3.4 (blocked on cloud accounts). P2 done: EN-1.3, EN-4.2, EN-4.4, EN-5.5, EN-5.6. EN-2.2 done (TD-057), EN-2.5 done (TD-058). EN-3.5 done (TD-059). P3 EN-3.6, 4.5, 6.1, 6.2 done (TD-060). EN-1.6 done (TD-061), EN-5.4 done (TD-062). EN-2.3 done (TD-063). EN-1.4 done (TD-064). EN-2.4 done (TD-065). **Phase I is complete except EN-3.4 reference deployments, blocked on cloud accounts and CI (KI-034).** Threat model v2 and the readiness review are done; next is the external pentest (DG-7) and real-service runs. Then, EN-4.1/4.3, EN-5.1/5.2/5.3, then P2 and P3.
_Last updated: 2026-11-28 (Session 6)_

## Done this session
- M3 CI-verified (run 45753992432). M4 AI copilot CI-verified (run 45761195183, all jobs green).
- M5 reproducible statistics (TD-028): engine, `rdl-stats`, migration 0016, API, statistics worker, Analyze page. CI run 45765106076: rust and web green (engine tests, pip-audit, real-engine tests); containers pending.
- M6 Report Studio (TD-029). M4, M5 and M6 are all CI-verified (runs 45761195183, 45765106076, 45767330325, every job green).
- ID-005 / US-3.5 project-level access (TD-030), commit 2e292d0.
- US-10.1 sensitivity labels (TD-031), commit 3172ccc.
- US-10.3 archive/restore/erasure/retention (TD-032), commit 7b9932c.
- US-10.4 SSO role mapping (TD-033): migration 0021, sign-in sync, SSO API, Workspace settings page.
- US-1.2 / US-1.5 / US-10.5 deployment packaging (TD-034): Kustomize overlays, release workflow, file secrets, feature flags, web image, runbook. Fixed the CI role race (KI-030). CI green (rust, web, manifests).
- Copilot statistics tools (TD-035): one allow-listed analysis per plan, approved with the SQL, pinned stats run, cited as E2. 
- US-10.3 project export archive (TD-036). Local: 169 Rust + 53 web tests.
- US-10.2 audit coverage (TD-037).
- US-10.6 per-tenant AI provider (TD-038). **M8 complete locally.**
- DG-7 threat model (`docs/security/threat-model.md`); RLS coverage test.
- KI-033 rate limiting and KI-028 hash-pinned engine dependencies (TD-039).
- KI-027 Landlock sandbox for the statistics engine (TD-040).
- KI-031 p-value bounds; readable analysis names on the copilot page. Local: 178 Rust + 55 web tests.
- Approve the SQL without its analysis (TD-035). Local: 179 Rust + 56 web tests.
- US-2.5 isolation across data layers; US-1.4 job telemetry. Local: 181 Rust + 56 web tests.
- US-3.2 research design (TD-041). Local: 184 Rust + 58 web tests.
- US-3.4 activity feed (TD-042). Local: 185 Rust + 60 web tests.
- US-3.3 documents (TD-043). Local: 187 Rust + 62 web tests.
- US-5.3–5.5 column meanings, join suggestions and review (TD-044). Local: 201 Rust + 65 web tests.
- US-5.6 search by column meaning (TD-044, migration 0028).
- UI redesign proposal (TD-045): audit, research, brand contract, Facet icons, five clickable directions in `mockups/`; axe WCAG 2.2 AA 0 violations on 30 screens. All five directions are now switchable themes in the app (TD-047); a choice of default can still be made.
- Container hardening (TD-046): digest pins, distroless runtimes, trixie, Node 24, nginx 1.30, Trivy gates, SHA-pinned actions, Dependabot. Builds verified once CI runs (KI-036).

## Next
1. Confirm CI for the copilot-statistics commit and the conditional attestation.
2. Show the Analyze page's readable analysis labels on the copilot page (shared labels module); KI-031 bound-aware number checks.
3. **Blocked on the user:** GitHub Actions billing (KI-034); then confirm CI, especially the engine sandbox in the container. The local follow-ups are done. Then the remaining backlog stories: US-3.2 research design (done, TD-041), US-3.3 documents, US-3.4 activity feed (done, TD-042), US-5.3–5.5.
4. KI-027 engine sandbox (separate UID, no network); KI-028 hash-pinned Python lock.
5. US-7.8 rerun button; US-5.3–5.5.

## Needs the user
- A model provider and API key for real copilot use and evaluation (`RDL_AI__PROVIDER`, `RDL_AI__API_KEY`, `RDL_AI__MODEL`).
- M7 pilot users.
- To deploy for real: a Kubernetes cluster, PostgreSQL, S3 storage, Lakekeeper, ClamAV and an OIDC IdP (see `deploy/k8s/README.md`).
