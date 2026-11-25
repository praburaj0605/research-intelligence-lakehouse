**Technical Architecture Blueprint**

React Frontend • Rust Backend • Research Lakehouse

**PRODUCT • ARCHITECTURE • ENGINEERING • RESEARCH INTELLIGENCE**

# Executive Architecture

The system is organized as a modular, service-oriented platform. Rust is
the primary backend language. React and TypeScript provide the research
studio. Object storage is the durable data foundation; Iceberg provides
table-level snapshots and evolution; Parquet is the columnar storage
format; Arrow is the in-memory interchange; DataFusion provides SQL
execution; Polars provides dataframe transformations; RisingWave is
reserved for streaming and continuously updated analytics.

> RESEARCHER / INSTITUTION\
> │\
> ▼\
> React + TypeScript Research Studio\
> │ HTTPS / WebSocket / SSE\
> ▼\
> Rust API Gateway / BFF (Axum)\
> │\
> ├── Identity & Tenant Service\
> ├── Workspace / Project Service\
> ├── Data Asset & Catalog Service\
> ├── Upload / Ingestion Service\
> ├── Workflow / Job Service\
> ├── Query & Analytics Service\
> ├── AI Research Orchestrator\
> ├── Report / Artifact Service\
> └── Governance / Audit Service\
> │\
> ▼\
> COMPUTE & DATA PLANE\
> ├── DataFusion SQL execution\
> ├── Polars transformations\
> ├── Arrow RecordBatch interchange\
> ├── Iceberg table operations\
> ├── Statistical compute workers\
> ├── RisingWave streaming pipelines\
> └── Search / vector retrieval\
> │\
> ▼\
> DATA FOUNDATION\
> ├── RustFS object storage (S3 API)\
> ├── Parquet files\
> ├── Apache Iceberg tables\
> ├── PostgreSQL metadata / control plane\
> ├── Catalog / REST catalog\
> └── Research artifacts / versions

# 1. Architectural Principles

-   Separate control plane from data plane.

-   Separate tenant authorization from AI prompt logic.

-   Use asynchronous workflows for ingestion and long-running analytics.

-   Use open table and file formats for portability.

-   Avoid a premature microservice explosion; begin with modular
    services and split by scale/ownership.

-   All compute operations must be resource-bounded and observable.

-   Use a common Arrow-based data interchange where possible.

-   Preserve source data and make transformations versioned and
    traceable.

-   Treat AI-generated SQL and code as untrusted executable input.

# 2. Frontend Stack

  ------------------------------------------------------------------------
  **Component**           **Recommendation**      **Role**
  ----------------------- ----------------------- ------------------------
  React                   React 19.x latest       Component UI and
                          stable patch at project application rendering
                          bootstrap               

  TypeScript              Strict mode             Type safety across
                                                  UI/API contracts

  Build                   Vite                    Fast dev/build pipeline

  Routing                 React Router or         Application routing and
                          TanStack Router         layouts

  Server state            TanStack Query          API cache, mutations,
                                                  retries, invalidation

  Client state            Zustand or Redux        Workspace/session/UI
                          Toolkit (choose one)    state

  Forms                   React Hook Form + Zod   Validated forms and
                                                  schema-based inputs

  UI primitives           Radix UI or equivalent  Accessible interaction
                          accessible primitives   foundations

  Design system           Tailwind CSS + tokens,  Consistent research UI
                          or CSS modules with     
                          token system            

  Charts                  Apache ECharts /        Exploratory and
                          Vega-Lite / Plotly      publication-ready charts

  Data grids              TanStack Table +        Large result previews
                          virtualization          

  Editor                  Monaco                  SQL/code/notebook-like
                                                  editing

  Testing                 Vitest, Testing         Unit, component,
                          Library, Playwright     end-to-end testing
  ------------------------------------------------------------------------

## Frontend application structure

> apps/web/\
> src/\
> app/ \# routes, shell, providers\
> features/\
> auth/\
> workspaces/\
> projects/\
> datasets/\
> ingestion/\
> catalog/\
> query-studio/\
> analytics/\
> ai-research/\
> reports/\
> governance/\
> components/\
> design-system/\
> data-grid/\
> charts/\
> editor/\
> api/ \# generated or typed API client\
> hooks/\
> stores/\
> schemas/\
> types/\
> utils/\
> styles/

# 3. Rust Backend

  -----------------------------------------------------------------------
  **Technology**                      **Role / Recommendation**
  ----------------------------------- -----------------------------------
  Rust stable                         Primary backend language; pinned
                                      toolchain and reproducible builds

  Tokio                               Async runtime

  Axum                                HTTP API, middleware, routing,
                                      request handling

  Tower                               Composable middleware and service
                                      layers

  Serde                               Serialization / schema-bound API
                                      contracts

  SQLx                                Async SQL for PostgreSQL
                                      metadata/control plane

  Tonic                               gRPC for internal service
                                      interfaces where justified

  Tracing + OpenTelemetry             Structured logs, traces, metrics
                                      instrumentation

  Clap                                Service/worker CLI configuration

  Config                              Layered configuration with
                                      environment and secrets integration

  Rustls                              TLS implementation where applicable

  jsonwebtoken / OIDC libraries       Token validation; integrate with an
                                      identity provider rather than
                                      hand-building auth
  -----------------------------------------------------------------------

# 4. Data Plane and Lakehouse

  --------------------------------------------------------------------------
  **Technology**          **Use**                 **Boundary**
  ----------------------- ----------------------- --------------------------
  RustFS                  S3-compatible object    Durable object layer;
                          storage for raw files,  verify
                          Parquet, Iceberg data,  deployment/compatibility
                          artifacts               needs

  Apache Iceberg          Table metadata,         Lakehouse table format;
                          snapshots,              catalog required
                          schema/partition        
                          evolution, atomic table 
                          commits                 

  Parquet                 Compressed columnar     Physical file format
                          durable data files      

  Apache Arrow            Columnar in-memory      Memory/data
                          representation and      interchange---not
                          interchange             persistent table
                                                  management

  Apache DataFusion       Rust-native SQL         Primary interactive
                          execution, query        analytical query engine
                          planning, execution and candidate
                          extensibility           

  Polars                  High-performance        Batch/interactive
                          dataframe transforms,   transformation library;
                          profiling, ETL,         not the catalog or table
                          expression engine       format

  RisingWave              Streaming SQL,          Optional streaming
                          incremental             subsystem; not replacement
                          materialized views,     for Iceberg lakehouse
                          event-driven analytics  

  PostgreSQL              Tenant/workspace        Control-plane relational
                          metadata, catalog       database
                          metadata, job state,    
                          policies                
  --------------------------------------------------------------------------

# 5. Recommended Data Zones

> Tenant / Project Namespace\
> ├── raw/\
> │ ├── source uploads (immutable)\
> │ ├── source metadata\
> │ └── checksum / ingestion manifest\
> ├── bronze/\
> │ └── parsed, minimally normalized records\
> ├── silver/\
> │ └── cleaned, typed, deduplicated, validated datasets\
> ├── gold/\
> │ └── research-ready models, facts, dimensions, aggregates\
> ├── features/\
> │ └── ML and statistical feature datasets\
> ├── documents/\
> │ └── extracted text, metadata, chunking, embeddings references\
> └── artifacts/\
> ├── query results\
> ├── figures\
> ├── reports\
> ├── notebooks\
> └── reproducibility bundles

# 6. Data Ingestion Pipeline

1.  Authenticate upload and resolve tenant, workspace, project, and
    policy.

2.  Create upload session and presigned object upload where appropriate.

3.  Upload to quarantine/raw; calculate checksum and record immutable
    source manifest.

4.  Validate file signatures, limits, malware scan, encoding, and
    parseability.

5.  Create ingestion job with idempotency key.

6.  Detect format, infer schema, profile data, and sample safely.

7.  Convert supported data to Arrow batches.

8.  Write raw/bronze Parquet; create Iceberg table when table semantics
    are appropriate.

9.  Run quality rules and capture diagnostics.

10. Generate metadata, semantic suggestions, sensitivity indicators, and
    relationship candidates.

11. Persist lineage and job logs.

12. Publish dataset-ready event and update catalog.

13. Notify user; allow review/approval of inferred models.

# 7. Query and Analytical Execution

> Natural-language question\
> → AI planning\
> → dataset discovery + semantic context\
> → SQL / dataframe plan proposal\
> → policy and query validation\
> → cost/resource guardrails\
> → DataFusion execution (Iceberg/Parquet sources)\
> → Arrow result batches\
> → optional Polars statistical/transformation stage\
> → result validation\
> → artifact persistence\
> → AI interpretation with result evidence

## Engine selection guidance

-   DataFusion: default SQL engine for interactive lakehouse querying
    and custom table providers.

-   Polars: dataframe transformations, profiling, ETL, feature
    preparation, and user-facing analytical operations.

-   RisingWave: continuous ingestion and streaming materialized views
    where freshness requirements justify it.

-   Iceberg: table-level snapshots, schema/partition evolution,
    transaction semantics, and interoperable catalog-managed tables.

-   Arrow: in-memory interchange across Rust analytical components.

-   Parquet: efficient durable analytical files.

# 8. Iceberg Catalog Strategy

Do not embed catalog ownership inside a single application service in a
way that prevents interoperability. Use a catalog abstraction and
evaluate an Iceberg REST Catalog implementation. Keep tenant and
authorization policy in the platform control plane; enforce data access
through catalog credentials, scoped storage credentials, query planning,
and storage-level policy where supported.

-   Catalog namespace strategy: tenant/workspace/project or
    tenant/workspace with project-level authorization metadata.

-   Evaluate catalog options for deployment model, REST protocol
    compatibility, authentication, authorization, lifecycle operations,
    and operational maturity.

-   Iceberg Rust implementation is promising but should be
    version-pinned and capability-tested for required write, commit,
    schema evolution, maintenance, and catalog operations.

-   Use integration tests across Rust writers, DataFusion readers, and
    any external engine expected in future.

# 9. Streaming Architecture with RisingWave

-   Use RisingWave only for use cases requiring continuous ingestion or
    incremental computation.

-   Potential use cases: live experiment telemetry, sensor streams,
    event ingestion, activity streams, continuously refreshed research
    metrics.

-   Materialized views can feed low-latency dashboards and alerting.

-   Persist curated outputs to the lakehouse through a controlled
    sink/connector or application pipeline.

-   Avoid introducing streaming infrastructure into the MVP unless a
    pilot research domain requires it.

# 10. Control Plane

-   PostgreSQL: users, organizations, tenants, memberships, projects,
    dataset metadata, schemas, policies, jobs, artifacts, billing/usage,
    audit pointers.

-   Identity provider: OIDC-compatible authentication, MFA,
    institutional SSO later.

-   Workflow orchestration: durable job/workflow system or
    database-backed state machine initially; adopt a dedicated workflow
    engine if retries, long-lived jobs, and complex compensation become
    substantial.

-   Message bus: start with a reliable queue abstraction; introduce
    NATS/Kafka/Redpanda according to event throughput and streaming
    needs.

-   Secrets: central secret manager; never store provider keys in
    plaintext database records.

# 11. Service Boundaries

  -----------------------------------------------------------------------
  **Service**                         **Responsibilities**
  ----------------------------------- -----------------------------------
  API/BFF                             Auth-aware request routing, API
                                      composition, rate limiting, API
                                      versioning

  Identity/Tenant                     Membership, roles, tenant policies,
                                      workspace resolution

  Catalog                             Dataset assets, schemas, metadata,
                                      lineage, sensitivity labels

  Ingestion                           Upload processing, parsers,
                                      profiling, normalization, data
                                      quality

  Query                               SQL sessions, plans, execution,
                                      quotas, result persistence

  AI Orchestrator                     Agent plan, skill registry, tool
                                      invocation, context assembly, model
                                      routing

  Research Workflow                   Research questions, analysis runs,
                                      reproducibility bundles, experiment
                                      state

  Artifact                            Reports, charts, notebooks,
                                      generated files, export lifecycle

  Governance                          Audit, retention, policy
                                      evaluation, sharing and approval
                                      flows
  -----------------------------------------------------------------------

# 12. Deployment Topologies

  -----------------------------------------------------------------------
  **Topology**            **Characteristics**     **Target**
  ----------------------- ----------------------- -----------------------
  SaaS shared             Shared control plane;   Individual researchers
                          logically isolated      and small teams
                          tenants; quotas         

  Institutional dedicated Dedicated tenant        Universities, labs,
                          resources, keys,        hospitals
                          optional dedicated      
                          compute                 

  Private cloud           Customer-controlled     Organizations with data
                          VPC/network; managed or residency/security
                          customer-operated       constraints

  On-premises             Kubernetes or supported Sensitive research and
                          VM/compose footprint;   disconnected
                          local object storage    environments
                          and compute             
  -----------------------------------------------------------------------

# 13. Architectural Risks and Decision Gates

  -----------------------------------------------------------------------
  **Risk**                            **Decision / Gate**
  ----------------------------------- -----------------------------------
  Iceberg Rust maturity               Capability matrix, test coverage,
                                      version pinning, fallback
                                      interoperability plan

  Rust ecosystem gaps                 Use Python/R statistical worker
                                      containers for mature scientific
                                      libraries; keep data contracts
                                      Arrow/Parquet

  RisingWave complexity               Do not include in MVP unless
                                      continuous workloads are validated

  DataFusion integration              Prove Iceberg scans, catalog
                                      integration, tenant filters,
                                      cancellation, memory limits

  Polars/DataFusion overlap           Define engine ownership; avoid
                                      duplicating query plans without a
                                      reason

  Object store compatibility          Run S3 integration tests against
                                      RustFS; validate multipart,
                                      lifecycle, IAM, consistency, backup

  Multi-tenant isolation              Threat-model and penetration-test
                                      tenant boundary before production

  AI execution safety                 Allow-listed tools, sandboxing, SQL
                                      policy checks, budgets, approval
                                      gates
  -----------------------------------------------------------------------

# Reference links and technical sources

-   **React official versions / release information:**
    https://react.dev/versions

-   **React 19.3 release announcement:**
    https://react.dev/blog/2026/09/09/react-19-3

-   **Apache Iceberg Rust project:** https://rust.iceberg.apache.org/

-   **Apache Iceberg Rust release information:**
    https://iceberg.apache.org/blog/

-   **Apache DataFusion:** https://datafusion.apache.org/

-   **Apache Arrow Rust implementation:**
    https://github.com/apache/arrow-rs

-   **Polars:** https://pola.rs/

-   **Polars Rust documentation:** https://docs.rs/polars/latest/polars/

-   **RisingWave documentation:** https://docs.risingwave.com/

-   **RustFS documentation:** https://docs.rustfs.com/en/

-   **Apache Parquet:** https://parquet.apache.org/

-   **OpenTelemetry:** https://opentelemetry.io/
