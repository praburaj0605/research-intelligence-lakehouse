# Current Task
_Last updated: 2026-11-25 (Session 4)_

## Done this session: DG-1 passed (TD-018)
Iceberg-Rust 0.11 is adopted as the writer for silver/gold tables. Evidence: `spikes/dg1-iceberg` (9 tests) and the `dg1-spike.yml` workflow, which runs the matrix on memory/SQL catalogs × local FS/S3 (RustFS).

## Next: DG-4 (catalog selection), then DG-5 (DataFusion controls)
**DG-4:** compare the iceberg-rust SQL catalog (already proven in DG-1: in-process, stored in the product Postgres), Lakekeeper, Apache Polaris and Gravitino. Criteria:
- Rust client compatibility (`iceberg-catalog-rest` 0.11)
- multi-tenant namespace authorization and credential vending
- deployment footprint
- maturity
- whether it can run inside the CI containers job

Default if nothing beats it: the SQL catalog in a dedicated `iceberg` schema, created by a migration (KI-020), with tenancy enforced by the API (TD-018 finding 4).

**DG-5:** extend the spike, or start `rdl-lake`, to test:
- a per-request `SessionContext` that registers only the caller's tables
- `RuntimeEnv` memory-pool limits, with the query failing cleanly on overflow
- cancellation by dropping the stream
- a query timeout
- refusal of `INSERT`/DDL through the read-only SQL path

**Then:** US-6.2 (new crate `rdl-lake`: bronze → silver Iceberg table per dataset file, catalog migration), US-6.3 (SQL API), US-5.6 search.
