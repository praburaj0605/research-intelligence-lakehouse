# Production-standard gap analysis (2026-12-20)

Scope: the platform after AM-1 (platform admin), AM-2 (owners, expiry), AM-3 (teams) and AM-4.1 (plan ceilings). Severity: **B** blocks production, **H** fix before first customer, **M** fix within the first quarter, **L** track.

## Security
| ID | Gap | Sev | Fix |
|---|---|---|---|
| S1 | No external penetration test or threat-model review (DG-7) | B | Commission before launch; fix findings |
| S2 | Ownership grant and platform-member changes need no second confirmation (KI-049) | H | Pending-grant with confirmation by a second owner |
| S3 | First platform owner is claimed through the API's allow-list (KI-048) | H | Seed through a migration or one-time operator command; remove runtime route |
| S4 | No MFA step-up on sensitive actions (SSO/SCIM changes, ownership, deletion request, export) | H | Require fresh MFA claim (`acr`/`auth_time`) on those routes |
| S5 | Support break-glass not built (AM-5.1); until then, support has no sanctioned path | M | Per-organisation switch, owner approval, time-boxed read-only access |
| S6 | PARTLY DONE: hash chain built (0047); no external WORM/SIEM sink yet | M | Ship chained audit to WORM storage or a SIEM |
| S7 | Secrets via environment variables; no rotation procedure tested | M | Secret manager, documented rotation drill |
| S8 | RLS is strong but only the suites we wrote prove it; no fuzz or property tests across all tables | M | Table-by-table policy audit test generated from the catalogue |

## Data protection and compliance
| ID | Gap | Sev | Fix |
|---|---|---|---|
| C1 | RESOLVED (TD-076): erasure runs after the grace period; remaining: encryption keys and backup expiry (KI-051) | M | Worker job reusing TD-032 erasure, then `erased` tombstone and certificate |
| C2 | No access reviews, guest policy or offboarding reassignment (AM-5.2 to 5.4) | M | Build; needed for SOC 2 CC6 evidence |
| C3 | Verified domains and sign-in routing are operator-edited (AM-2.5) | M | DNS TXT claim flow |
| C4 | No data-processing records, subprocessor list, retention schedule document | H | Legal/privacy deliverables |
| C5 | Workspace-level team grants and SCIM Groups missing (KI-050) | M | Extend AM-3 |

## Reliability and operations
| ID | Gap | Sev | Fix |
|---|---|---|---|
| R1 | Real-cloud smoke tests of the Terraform modules not run (EN-3.4 verified in CI only) | B | Apply to a throwaway account in each cloud, run the smoke suite, destroy |
| R2 | Backup/restore and point-in-time recovery never drilled | B | Scheduled restore test with recorded RTO/RPO |
| R3 | No load or soak test; no measured capacity per plan | H | Load profile per plan; tune quotas from data |
| R4 | No metering or 80% alerts (AM-4.3); quotas are enforced but invisible until hit | M | Usage counters and alert events |
| R5 | No SLOs, dashboards or paging rules; logs are not shipped anywhere by default | H | Define SLIs (latency, error rate, job lag), alerts, on-call runbook |
| R6 | Single database; no failover design documented | H | Managed HA Postgres, failover test |
| R7 | Migrations are forward-only; no tested rollback plan for 0041 to 0044 | M | Expand/contract policy and a release rehearsal |
| R8 | CI does not run the full workspace suite after every migration change on a fresh and an upgraded database | M | Add upgrade-path job |

## Product and UX
| ID | Gap | Sev | Fix |
|---|---|---|---|
| U1 | No platform console or organisation console in the web app (AM-6); everything is API-only | H | Build screens for provisioning, lifecycle, teams, quotas, audit |
| U2 | Team and expiry features have no UI, so admins cannot use them without calling the API | H | As above |
| U3 | Theme refactor (five themes) and accessibility audit pending | M | Run per the existing plan |

## Known limits of the work verified so far
- Verified by tests and mutation checks: platform lifecycle, suspension (people and workers), owners, expiry, bulk invites, teams (visibility, capped writes, IdP sync, source rules), plan ceilings.
- Full backend regression re-run after AM-1.8: all pass (see TEST_RESULTS.md).
- Not built (backlog): AM-1.9, AM-2.5, AM-3.3 SCIM Groups, AM-3.4, AM-4.2 to 4.4, AM-5.1 to 5.5, AM-6.1 and 6.2.

## Recommended order
1. C1 erasure, R1 and R2 drills, S1 pen test (blockers).
2. S2, S3, S4, S6, U1, U2, R5, R6, C4 (before first customer).
3. AM-4.2 to 4.4, AM-5.x, C2, C3, C5, R3, R4, R7, R8, S5, S7, S8.


## Update (2026-12-20, access-management backlog finished)
Built and verified: guests with expiry, offboarding and successor, owners, access reviews (KI-055), support break-glass (TD-081), budgets and fair share (KI-056), layered platform policy with MFA (KI-057), SCIM Groups to teams, verified domains (KI-058), Access page and platform console additions. Full backend regression (41 test files) and 130 web tests pass; clippy, typecheck and lint are clean.

Still open: KI-048/049/051 (erasure keys, backup expiry), KI-053/054, KI-059 (per-workspace delegation, deferred by design), a platform usage and audit view (no UI), an external audit sink, the external pen test (S1), restore and failover drills (R1/R2), and real-service runs of the cloud deployments.

Update: AM-3.4 (workspace owners, TD-087) and AM-6.1 (platform usage and audit views) are done.
