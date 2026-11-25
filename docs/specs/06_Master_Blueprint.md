**Master Product & Engineering Blueprint**

Personal and Institutional Research Intelligence Lakehouse

**PRODUCT • ARCHITECTURE • ENGINEERING • RESEARCH INTELLIGENCE**

# Executive Summary

The product is a secure multi-tenant research data platform that
transforms fragmented research data into a persistent, queryable
lakehouse and combines it with specialized AI research intelligence. The
system is designed to help researchers explore large datasets, join
data, perform rigorous analysis, discover relationships, generate
evidence-grounded reports, and reproduce their work.

# Product Thesis

  -----------------------------------------------------------------------
  **The lakehouse is the foundation. Research intelligence is the
  product. Trust and reproducibility are the differentiators.\
  **The platform should remove the need for researchers to manage data
  infrastructure manually while preserving transparent, inspectable,
  scientifically defensible workflows.
  -----------------------------------------------------------------------

  -----------------------------------------------------------------------

# Vision

A researcher should be able to bring structured and unstructured data
into a secure personal or institutional workspace, have the platform
understand and organize it, ask research questions in natural language,
run large-scale analyses through real compute engines, and receive
verified results with evidence, methodology, limitations,
visualizations, and reproducible artifacts.

# Product Pillars

  -----------------------------------------------------------------------
  **Pillar**                          **Description**
  ----------------------------------- -----------------------------------
  Personal Research Lakehouse         Persistent, queryable, versioned
                                      data environment for each
                                      researcher/project

  Automated Data Intelligence         Profiling, schema understanding,
                                      semantic discovery, quality, and
                                      relationship suggestions

  Research AI                         Specialized agents and skills for
                                      methodology, analytics, literature,
                                      visualization, and reporting

  Analytical Compute                  Rust-native query and processing
                                      foundation, with mature scientific
                                      workers where needed

  Evidence & Reproducibility          Traceable results, source data
                                      versions, code, parameters, and
                                      rerunnable workflows

  Privacy & Governance                Tenant isolation, encryption,
                                      access policies, audit, and
                                      deployment flexibility
  -----------------------------------------------------------------------

# Recommended Technology Foundation

  -----------------------------------------------------------------------
  **Layer**               **Chosen /              **Notes**
                          Recommended**           
  ----------------------- ----------------------- -----------------------
  Frontend                React 19.x +            Pin latest stable patch
                          TypeScript + Vite       at bootstrap; verify
                                                  security updates

  Frontend state          TanStack Query +        Server state vs local
                          Zustand                 app state separation

  UI                      Accessible component    Research-focused, dense
                          primitives + design     data UI
                          system                  

  API                     Rust + Axum + Tokio     Primary API and service
                                                  runtime

  Internal APIs           REST initially; gRPC    Keep contracts
                          selectively             versioned and typed

  Metadata                PostgreSQL + SQLx       Control-plane data,
                                                  jobs, catalog metadata,
                                                  policy

  Object storage          RustFS                  S3-compatible;
                                                  compatibility and
                                                  operational validation
                                                  required

  Table format            Apache Iceberg          Snapshots,
                                                  schema/partition
                                                  evolution, table
                                                  metadata

  File format             Apache Parquet          Columnar persistent
                                                  analytics format

  Memory format           Apache Arrow            Columnar in-memory
                                                  interchange

  SQL engine              Apache DataFusion       Rust-native query
                                                  engine; primary MVP
                                                  candidate

  Dataframe engine        Polars                  Profiling,
                                                  transformation, feature
                                                  prep, dataframe
                                                  workflows

  Streaming               RisingWave              Optional for real-time
                                                  streams and incremental
                                                  materialized views

  Statistical compute     Rust where suitable;    Sandboxed,
                          Python workers for      deterministic,
                          mature libraries        versioned execution

  AI orchestration        Rust service with typed Model/provider
                          tool/skill contracts    abstraction, policy,
                                                  workflow, evaluation

  Observability           OpenTelemetry           Traces, metrics, logs,
                                                  job and query telemetry

  Deployment              Containers; Kubernetes  Cloud, dedicated,
                          for scale; simpler      private cloud, on-prem
                          Compose for dev/pilot   
  -----------------------------------------------------------------------

# Recommended Data Flow

> Upload / Connect\
> → Quarantine and security validation\
> → Raw immutable object\
> → Format detection and schema inference\
> → Arrow conversion / streaming batches\
> → Bronze Parquet / Iceberg\
> → Profiling and data quality\
> → Semantic metadata and relationship candidates\
> → Researcher review\
> → Silver / Gold / Feature datasets\
> → DataFusion SQL / Polars analysis\
> → Statistical or ML worker\
> → Evidence validation\
> → AI interpretation\
> → Charts / report / reproducibility bundle

# Critical Technology Decision Rules

-   Use Iceberg for table semantics, not as a synonym for Parquet or
    object storage.

-   Use Parquet for durable analytical files; Arrow for in-memory
    interchange.

-   Use DataFusion as the default SQL engine; do not force Polars to
    become the SQL engine.

-   Use Polars where dataframe expressions and transformation pipelines
    are advantageous.

-   Use RisingWave only when streaming/continuous computation is
    justified by product requirements.

-   Use RustFS as an object-storage candidate but validate S3 behavior,
    deployment, durability, backup, and compatibility against the exact
    chosen version.

-   Use PostgreSQL for platform metadata/control-plane; avoid putting
    large research files or analytical datasets into the relational
    control plane.

-   Keep AI model providers interchangeable and configurable per tenant.

-   Use Python/R scientific workers where their ecosystem is materially
    more mature; isolate them and use Arrow/Parquet contracts.

-   Pin versions and create a compatibility matrix across Iceberg Rust,
    DataFusion, Arrow, Polars, RustFS, and catalog implementations.

# MVP Definition

-   React researcher studio.

-   Rust API and ingestion/query workers.

-   Personal and organization tenants.

-   Project workspaces.

-   CSV/XLSX/JSON/Parquet upload.

-   RustFS object storage.

-   PostgreSQL metadata catalog.

-   Iceberg-managed curated tables.

-   Parquet + Arrow data interchange.

-   DataFusion query service.

-   Polars profiling/transformation.

-   Natural-language research questions.

-   AI dataset discovery and analysis plan.

-   Policy-checked SQL generation and execution.

-   Basic statistics and visualization.

-   Evidence-linked findings and reproducibility artifacts.

# Product Expansion

  -----------------------------------------------------------------------
  **Phase**                           **Capabilities**
  ----------------------------------- -----------------------------------
  MVP                                 Data upload, profiling, lakehouse,
                                      SQL, AI analysis, charts, report
                                      export

  Research Pro                        Advanced statistics, methodology
                                      assistant, reproducibility, project
                                      memory

  Multimodal                          PDF, papers, OCR, interview
                                      transcripts, audio, image analysis,
                                      literature synthesis

  Institutional                       Groups, shared data, SSO, audit,
                                      policies, dedicated deployments

  Streaming                           RisingWave, live experiments,
                                      sensor data, continuously refreshed
                                      metrics

  Discovery                           Proactive research opportunities,
                                      anomalies, potential relationships,
                                      research-gap suggestions
  -----------------------------------------------------------------------

# Go-to-Market Recommendation

Start with education research as the initial domain because datasets and
workflows can be made concrete: student demographics, enrollment,
attendance, LMS engagement, assessment, surveys, completion, and
outcomes. Build domain packs rather than hard-coding the platform to
education. Pilot with individual researchers and research groups before
pursuing large institutional procurement.

# Strategic Differentiation

-   A persistent researcher-specific data environment rather than
    disposable file chat.

-   Large-scale compute over real data rather than model-context-only
    reasoning.

-   Research methodology awareness.

-   Data lineage and reproducibility.

-   Evidence-grounded results.

-   Unified structured and unstructured data.

-   Proactive research discovery.

-   Privacy-aware individual, institutional, private-cloud, and
    on-premises deployment.

# Major Risks and Mitigations

  -----------------------------------------------------------------------
  **Risk**                            **Mitigation**
  ----------------------------------- -----------------------------------
  Scope explosion                     Strict MVP; defer connectors,
                                      streaming, multimodal, and
                                      institutional complexity

  AI incorrect findings               Deterministic execution, evidence
                                      checks, methodology validation,
                                      human review

  Data leakage                        Platform-enforced tenant isolation;
                                      threat model; security testing

  Stack integration complexity        Compatibility tests and pinned
                                      versions; isolate components behind
                                      interfaces

  Scientific ecosystem gaps in Rust   Use isolated Python/R workers when
                                      appropriate

  Operational cost                    Quotas, caching, query
                                      optimization, model routing,
                                      storage lifecycle

  User adoption                       Excel/CSV-first onboarding;
                                      education research pilot; guided
                                      experience

  Trust and reproducibility           Versioned datasets, execution
                                      metadata, source/evidence
                                      references
  -----------------------------------------------------------------------

# Immediate Next Steps

1.  Validate the problem with 10--20 researchers from different
    disciplines.

2.  Select the initial education research pilot and secure
    representative non-sensitive datasets.

3.  Create architecture proof-of-concepts for RustFS + Iceberg Rust +
    DataFusion + Parquet.

4.  Create a compatibility and capability matrix for chosen versions and
    catalog.

5.  Benchmark upload, profiling, query, joins, and analytical workloads.

6.  Design tenant isolation and AI execution threat model before
    production data.

7.  Build an MVP prototype with one complete end-to-end research
    question workflow.

8.  Measure time-to-first-insight, analysis correctness, user trust, and
    cost.

9.  Use pilot feedback to refine the product before expanding domains.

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
