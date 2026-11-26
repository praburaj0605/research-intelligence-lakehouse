# Current Task
_Last updated: 2026-11-26 (Session 4)_

## Done this session
- DG-1, DG-4, DG-5 (TD-018/019/020)
- US-6.2: ingested files become silver Iceberg tables through Lakekeeper (TD-021); KI-022 closed

## Next: US-6.3 (SQL API over project tables), built on TD-020
1. **Query endpoint.** `POST /v1/tenants/{t}/projects/{p}/query` with body `{ sql }`; requires a new `Action::QueryRun`.
   - Build a per-request `SessionContext` from `dataset_tables` rows the caller may read: `IcebergStaticTableProvider` pinned to the registry snapshot, registered as `data.<friendly name>`.
   - Add `iceberg-datafusion` 0.11 and DataFusion 54 to `rdl-lake`.
2. **Limits (config).**
   - Memory pool per query.
   - Deadline (`tokio::time::timeout`), with cancellation when the client disconnects.
   - Row cap with a `truncated` flag.
   - Concurrency limit per tenant.
3. **Read-only.** `SQLOptions` with DDL, DML and statements disabled; no information_schema; no file functions.
4. **Audit and security.** Audit `query.run` with a hash of the SQL, row count, duration and outcome; no result data. Record rejected statements as security events.
5. **Results.** JSON rows plus a column schema; 64-bit integers and decimals as strings.
6. **Friendly names.** Table alias from the file name (sanitized, de-duplicated). Store the alias in `dataset_tables` (migration 0010).
7. **Web.** A query page per project: editor, results table and error display.
8. **Tests.**
   - Cross-tenant: a query naming another tenant's table fails.
   - Each limit, each rejected statement type, the audit row.
   - Mutation checks as in DG-5.

**Then:** US-5.6 dataset search; US-1.2 staging/prod; DG-6 open rows (lifecycle, backup).
