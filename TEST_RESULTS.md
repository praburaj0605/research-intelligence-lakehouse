# Test Results

## 2026-12-20: gap-analysis work
| Check | How | Result |
|---|---|---|
| Owner dual control (S2) | `owners.rs` 5 tests, 4 mutants killed; web Owner requests test | pass |
| Step-up (S4) | `step_up.rs`: old, missing, future, fresh, off by default; 3 mutants killed | pass |
| Isolation catalogue (S7) | `rls_catalogue.rs` reads pg_catalog; FORCE mutant killed | pass |
| Unique operation ids (S10) | `openapi.rs`; duplicate mutant killed | pass |
| Own-data export (C2) | `my_data.rs`; 2 SQL mutants killed; web test, 1 mutant killed | pass |
| Alert definitions (R5) | `observability_defs.rs`; 2 mutants killed | pass |
| Accessibility (U1) | axe-core on 9 pages; planted defects failed all 9 | pass |
| Sandbox read roots | unit test, 1 mutant killed; engine tests ran here for the first time with a real venv (`RDL_TEST_STATS_PYTHON`) and passed | pass locally, CI pending |
| Web suite | 144 tests, typecheck and lint clean | pass |
| Full CI | first real run: web, manifests, storage-drill, supply-chain, containers green; rust and terraform red until the fixes above | pending |
