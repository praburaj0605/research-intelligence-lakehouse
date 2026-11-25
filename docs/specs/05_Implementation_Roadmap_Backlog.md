**Implementation Roadmap & Product Backlog**

Epics • User Stories • Acceptance Criteria • Dependencies

**PRODUCT • ARCHITECTURE • ENGINEERING • RESEARCH INTELLIGENCE**

# Delivery Strategy

Build a modular monolith and a small number of independently scalable
workers first. Avoid premature microservices. Establish secure tenant
boundaries, durable data ingestion, reproducible query execution, and a
narrow AI workflow before expanding connectors and research domains.

# Suggested Milestone Sequence

  -----------------------------------------------------------------------
  **Milestone**           **Goal**                **Exit Criteria**
  ----------------------- ----------------------- -----------------------
  M0 --- Foundation       Repo, CI/CD, design     Secure skeleton
                          system, auth, tenancy,  deployed; tenant
                          observability           isolation tests pass

  M1 --- Data Upload      Upload, quarantine,     CSV/XLSX/JSON/Parquet
                          parsing, profiling,     assets become
                          catalog                 profiled/queryable

  M2 --- Lakehouse        RustFS, Iceberg,        Versioned analytical
                          Parquet, catalog,       tables; query and
                          DataFusion              snapshot tests

  M3 --- Research Query   SQL studio, query jobs, Researcher can query
                          result artifacts,       large datasets with
                          visualization           quotas and cancel

  M4 --- AI Copilot       Dataset discovery,      Natural-language
                          plan, SQL generation,   question produces
                          evidence                validated analysis

  M5 --- Research         Statistics, methodology Common analyses are
  Analytics               agent, reproducibility  deterministic and
                                                  rerunnable

  M6 --- Reports          Report templates,       Report traceable to
                          evidence, export        data versions and
                                                  execution artifacts

  M7 --- Pilot            Education research      Pilot users complete
                          pilot, feedback,        real research workflows
                          reliability             

  M8 --- Institutional    SSO, collaboration,     Institution-ready
                          policy, deployment      controls and deployment
                          options                 packaging
  -----------------------------------------------------------------------

# Epic 1 --- Platform Foundation

-   US-1.1: As a developer, I want a monorepo or clearly managed
    multi-repo structure with shared contracts.

-   US-1.2: As an operator, I want dev/test/staging/production
    environments with automated deployment.

-   US-1.3: As a developer, I want CI for formatting, linting, tests,
    security scans, and reproducible builds.

-   US-1.4: As an operator, I want OpenTelemetry instrumentation across
    API and jobs.

-   US-1.5: As a platform admin, I want configurable secrets,
    environment, and feature flags.

# Epic 2 --- Identity and Tenant Isolation

-   US-2.1: A user can sign in and create a personal workspace.

-   US-2.2: A user can create an organization tenant and invite members.

-   US-2.3: Tenant roles and workspace membership are enforced on every
    API operation.

-   US-2.4: Background jobs retain tenant, actor, and project scope.

-   US-2.5: Tenant isolation tests cover metadata, storage, search,
    query, cache, and AI memory.

# Epic 3 --- Research Projects

-   US-3.1: Create a research project with title, description, domain,
    questions, and tags.

-   US-3.2: Add hypotheses, variables, methodology notes, and
    milestones.

-   US-3.3: Attach datasets, analyses, reports, and documents to a
    project.

-   US-3.4: View project activity and analysis history.

-   US-3.5: Share project with controlled permissions.

# Epic 4 --- Data Upload and Ingestion

-   US-4.1: Upload files with resumable multipart support.

-   US-4.2: Validate type, size, checksum, and parseability.

-   US-4.3: Ingest CSV, Excel, JSON, and Parquet in MVP.

-   US-4.4: View ingestion progress, errors, and retry status.

-   US-4.5: Preserve original file immutably.

-   US-4.6: Create standardized Parquet representation when appropriate.

-   US-4.7: Generate ingestion manifest and provenance.

# Epic 5 --- Data Profiling and Catalog

-   US-5.1: Display rows, columns, inferred types, nulls, duplicates,
    and cardinality.

-   US-5.2: Profile numeric, categorical, temporal, and text columns.

-   US-5.3: Detect likely identifiers, dates, units, and semantic column
    meaning.

-   US-5.4: Suggest joins and relationships with confidence and
    evidence.

-   US-5.5: Researcher can accept, reject, or edit AI suggestions.

-   US-5.6: Search datasets by names, tags, descriptions, and semantic
    meaning.

# Epic 6 --- Lakehouse and Query

-   US-6.1: Store raw files in tenant-scoped RustFS paths/buckets.

-   US-6.2: Create Iceberg-managed tables and catalog entries.

-   US-6.3: Execute SQL through DataFusion with controlled table access.

-   US-6.4: Support query preview, pagination, cancellation, explain,
    and job status.

-   US-6.5: Apply tenant/project policies and resource quotas.

-   US-6.6: Persist query metadata, result artifacts, and execution
    metrics.

-   US-6.7: Support schema evolution and snapshot-based reproducibility.

# Epic 7 --- AI Research Copilot

-   US-7.1: Researcher asks a natural-language question in a project
    context.

-   US-7.2: Copilot discovers relevant datasets and fields.

-   US-7.3: Copilot presents an analysis plan and assumptions.

-   US-7.4: Copilot generates a SQL plan and explanation.

-   US-7.5: SQL passes policy validation before execution.

-   US-7.6: Copilot interprets actual query results and links evidence.

-   US-7.7: Copilot reports limitations, missingness, and uncertainty.

-   US-7.8: User can inspect tool runs and rerun the analysis.

# Epic 8 --- Statistics and Visualization

-   US-8.1: Descriptive statistics and distribution summaries.

-   US-8.2: Correlation with method selection and caveats.

-   US-8.3: Common hypothesis tests with assumption diagnostics.

-   US-8.4: Regression and model diagnostics.

-   US-8.5: Interactive charts with data source links.

-   US-8.6: Export figures and analysis tables.

-   US-8.7: Save analytical code and parameters.

# Epic 9 --- Reproducibility and Reports

-   US-9.1: Save a run with dataset snapshots, query, code, parameters,
    model, and output references.

-   US-9.2: Rerun against pinned data versions.

-   US-9.3: Rerun against newer data and compare results.

-   US-9.4: Generate report with methodology, results, figures, caveats,
    and evidence.

-   US-9.5: Export a reproducibility bundle.

# Epic 10 --- Governance and Institutional Readiness

-   US-10.1: Sensitivity labels and data steward review.

-   US-10.2: Audit events for access, query, export, sharing, and AI
    execution.

-   US-10.3: Retention, archive, deletion, and export workflows.

-   US-10.4: Institutional SSO and role mapping.

-   US-10.5: Dedicated deployment configuration.

-   US-10.6: Tenant-configurable AI model/provider policy.

# Example Acceptance Criteria

  -----------------------------------------------------------------------
  **Story**                           **Acceptance Criteria**
  ----------------------------------- -----------------------------------
  Upload dataset                      Upload is resumable; checksum is
                                      recorded; original is immutable;
                                      status visible; errors actionable;
                                      tenant authorization checked.

  Profile dataset                     Counts and metrics are calculated
                                      from actual data; profile is
                                      versioned; sensitive values are not
                                      exposed in logs.

  Ask research question               AI identifies permitted datasets;
                                      presents plan; generated SQL is
                                      policy-checked; execution is
                                      resource-bounded; result is
                                      evidence-linked.

  Reproduce analysis                  Run references exact dataset
                                      snapshots, SQL/code hash,
                                      parameters, engine version, and
                                      output artifact; rerun produces
                                      comparable metadata.

  Tenant isolation                    A user in tenant A cannot resolve,
                                      list, read, query, export, or
                                      retrieve AI context from tenant B.
  -----------------------------------------------------------------------

# Dependencies and Critical Path

> Foundation / CI / contracts\
> ↓\
> Identity + tenant model + policy\
> ↓\
> Object storage + upload + ingestion jobs\
> ↓\
> Catalog + profiling + data model\
> ↓\
> Iceberg + Parquet + DataFusion query path\
> ↓\
> Query UI + result artifacts\
> ↓\
> AI discovery + planning + SQL generation\
> ↓\
> Validation + evidence + statistics\
> ↓\
> Reproducibility + report generation\
> ↓\
> Pilot feedback + institutional controls

# Definition of Done

-   Acceptance criteria satisfied and reviewed.

-   Automated unit/integration tests cover happy paths and failure
    cases.

-   Tenant and authorization tests included for data-bearing features.

-   Telemetry and operational metrics added.

-   Errors are user-actionable and do not leak sensitive data.

-   Documentation and configuration examples updated.

-   Resource limits and failure recovery tested.

-   Feature is deployable through CI/CD and rollback strategy is
    documented.

# Recommended Team Shape

  -----------------------------------------------------------------------
  **Role**                            **Focus**
  ----------------------------------- -----------------------------------
  Product / Research domain lead      Research workflows, validation,
                                      pilots, product prioritization

  Frontend engineer                   React app, design system, query
                                      studio, data exploration UX

  Rust platform engineer              API, tenancy, control plane,
                                      job/workflow services

  Data engineer                       Ingestion, formats, Iceberg,
                                      catalog, quality, lineage

  AI engineer                         Orchestrator, tool/skill registry,
                                      evaluation, grounding

  Analytics / statistics specialist   Methodology, validation,
                                      statistical workflows

  DevOps / security                   Deployment, observability,
                                      security, CI/CD, infrastructure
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
