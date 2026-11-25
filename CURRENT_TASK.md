# Current Task
_Last updated: 2026-11-25 (Session 3)_

## Next: M2 decision gates. DG-1 (Iceberg Rust capability matrix), then DG-4 (catalog) and DG-5 (DataFusion)
**Why next:** M1 is complete except dataset search (US-5.6, small; can follow). M1's "queryable" criterion and all of M2–M4 depend on the lakehouse table layer, and the spec makes Iceberg-Rust maturity an explicit gate (doc 02 §13).

**DG-1 scope (a spike with tests, not production code)**
1. Pin `iceberg` (0.11.x) + `iceberg-datafusion`; record the dependency tree and versions in TECHNICAL_DECISIONS.
2. Capability tests against RustFS-compatible storage (memory/local here, RustFS in CI) and a catalog (SQL catalog on Postgres, or the REST catalog if DG-4 picks one): create a namespace per tenant/project, create a table from a bronze Parquet schema, append (fast-append) data files, read back via scan, snapshot list + time travel by snapshot id, schema evolution (add column), partition spec, maintenance (expire snapshots), concurrent commit conflict handling.
3. Record a pass/fail matrix with the exact versions. Decide: Iceberg-Rust as writer, or fallback (versioned Parquet + our own snapshot manifest in Postgres, with Iceberg export later).

**DG-4:** compare the Iceberg REST catalog options (Apache Polaris, Lakekeeper, Gravitino, the iceberg-rust SQL catalog) on Rust client compatibility, multi-tenant namespace auth, deployment footprint and maturity. Recommend one with rationale.

**DG-5:** DataFusion over the chosen tables: tenant-scoped table providers, memory limits, cancellation, query timeouts.

**Then:** US-6.2 (tables from ingested files), US-6.3 (SQL API), US-5.6 search.
