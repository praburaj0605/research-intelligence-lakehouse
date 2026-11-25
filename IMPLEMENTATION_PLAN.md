# Implementation Plan
_Last updated: 

## Status
Draft skeleton. Becomes concrete once BL-001 (requirements) is done.

## Sequencing (provisional)
1. **Phase 0 — Bootstrap:** repo, state files, session protocol. ✅
2. **Phase 1 — Requirements:** sources to ingest, data types, scale, query and use cases, where it runs, budget.
3. **Phase 2 — Architecture:** storage layout (raw / curated zones), file formats, catalog and metadata, ingestion approach, query engine. Record each choice in TECHNICAL_DECISIONS.md.
4. **Phase 3 — Foundation:** project skeleton, config, test harness, CI.
5. **Phase 4 — Ingestion:** connectors per source, with tests.
6. **Phase 5 — Processing and catalog:** normalization, dedup, metadata, search and indexing.
7. **Phase 6 — Access layer:** query, search, notebooks, API, or UI, depending on Phase 1.
8. **Phase 7 — Hardening:** backups, observability, security, docs, production-readiness review.

## Session protocol
**Start:** read all state files → `git status` and `git log -10` → review recent diffs → run tests → confirm the last verified item → continue from the next incomplete backlog item.
**End:** update the state files → record completed items, tests run with their actual results, changed files, remaining work, next task and its dependencies, and blockers → commit so the repository is coherent.
