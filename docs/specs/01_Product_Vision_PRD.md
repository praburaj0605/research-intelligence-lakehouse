**Research Intelligence Lakehouse**

Product Vision, Requirements & Researcher Experience

**PRODUCT • ARCHITECTURE • ENGINEERING • RESEARCH INTELLIGENCE**

# Executive Summary

The Research Intelligence Lakehouse is a secure, multi-tenant platform
that gives individual researchers, research groups, universities, and
research organizations a persistent, queryable environment for
structured, semi-structured, and unstructured research data. It combines
data ingestion, automated profiling, semantic modeling, analytical
compute, research-focused AI agents, reproducibility, and
evidence-grounded reporting.

  -----------------------------------------------------------------------
  **Product positioning\
  **A researcher-centric intelligence platform---not merely a file upload
  chatbot, BI dashboard, or storage lake.
  -----------------------------------------------------------------------

  -----------------------------------------------------------------------

# 1. Problem Statement

-   Research data is fragmented across spreadsheets, CSVs, documents,
    PDFs, databases, surveys, repositories, and local drives.

-   Data cleaning, schema understanding, merging, and preparation
    consume disproportionate researcher time.

-   Many analyses use small subsets or manually prepared datasets
    because researchers lack scalable analytical infrastructure.

-   Research tools often operate in isolated workflows: storage,
    statistics, visualization, literature review, and report writing.

-   Research findings are difficult to reproduce when data versions,
    transformations, methodology, and code are not preserved.

-   Researchers may lack data engineering, statistical programming, and
    database skills needed to unlock their data.

# 2. Product Vision

Make high-performance, secure, research-grade data infrastructure
accessible to researchers without requiring them to become data
engineers, database administrators, software developers, or AI
specialists.

# 3. Product Principles

-   Researcher-first: hide infrastructure complexity behind an intuitive
    research workflow.

-   Data remains the source of truth; AI plans and interprets, compute
    engines execute.

-   Evidence before conclusions: every numeric result must originate
    from actual execution.

-   Privacy by design: tenant boundaries are enforced by the platform,
    not by prompts.

-   Reproducibility by default: datasets, queries, code, parameters, and
    outputs are versioned.

-   Human confirmation for inferred schemas, relationships, methodology,
    and consequential decisions.

-   Open formats and portable architecture to avoid vendor lock-in.

-   Cloud, hybrid, and institutional on-premises deployment paths.

# 4. Target Personas

  -----------------------------------------------------------------------
  **Persona**             **Needs**               **Primary outcome**
  ----------------------- ----------------------- -----------------------
  Individual researcher   Easy upload, analysis,  Answer research
                          statistics, charts,     questions faster
                          reports                 

  Graduate student        Methodology guidance,   Conduct defensible
                          reproducible work,      research
                          learning support        

  Research group lead     Shared projects,        Coordinate research and
                          controlled datasets,    reuse data
                          collaboration           

  University              Security, governance,   Provide governed
  administrator / CIO     usage, deployment       research infrastructure
                          controls                

  Data steward            Catalog, metadata,      Manage research assets
                          quality, permissions,   responsibly
                          lineage                 

  Institutional research  Longitudinal data,      Institution-wide
  office                  metrics,                analytical capability
                          reproducibility         
  -----------------------------------------------------------------------

# 5. Core Product Modules

  -----------------------------------------------------------------------
  **Module**                          **Capability**
  ----------------------------------- -----------------------------------
  Research Workspace                  Projects, research questions,
                                      hypotheses, notes, analyses,
                                      reports, assets, and history.

  Data Ingestion                      CSV, XLSX, JSON, Parquet, database
                                      connectors, APIs, PDFs, DOCX, text,
                                      images, audio, and later video.

  Data Intelligence                   Schema detection, profiling,
                                      semantic column identification,
                                      relationship suggestions, quality
                                      scoring, and metadata.

  Research Lakehouse                  Raw, standardized, curated, and
                                      analytical zones with versioned
                                      table data.

  Research Query Studio               Natural language, SQL, visual
                                      exploration, saved queries, query
                                      plans, and result previews.

  AI Research Copilot                 Question planning, tool execution,
                                      statistical analysis, data
                                      interpretation, and follow-up
                                      recommendations.

  Statistical Workbench               Descriptive statistics, inference,
                                      regression, time series, experiment
                                      analysis, and reproducible code.

  Visualization Studio                Interactive charts, dashboards,
                                      comparison views, maps, and
                                      publication-quality figures.

  Research Evidence                   Evidence references, source
                                      datasets, SQL/code, methodology,
                                      assumptions, limitations, and
                                      provenance.

  Report Studio                       Research reports, methods,
                                      findings, executive summaries,
                                      tables, charts, exports, and
                                      citations.

  Research Memory                     Persistent project context,
                                      previous analyses, approved
                                      definitions, data relationships,
                                      and research decisions.

  Governance                          Permissions, sharing, audit,
                                      retention, export, consent
                                      metadata, and institutional
                                      policies.
  -----------------------------------------------------------------------

# 6. Researcher Journey

1.  Create a personal workspace or join an institutional workspace.

2.  Create a research project and describe the research domain and
    question.

3.  Upload datasets or connect permitted sources.

4.  The ingestion pipeline validates, profiles, and catalogs assets.

5.  AI presents a data inventory, quality findings, semantic
    suggestions, and possible relationships.

6.  Researcher approves or edits proposed data relationships and
    definitions.

7.  Researcher asks a natural-language question or opens SQL/visual
    analysis.

8.  AI generates an analysis plan; researcher can inspect or approve it.

9.  Secure compute executes the plan and returns verified results.

10. Statistical and evidence validation checks the result.

11. AI interprets the result, highlights limitations, and proposes next
    questions.

12. Researcher saves the analysis as a reproducible artifact and
    generates a report.

# 7. Functional Requirements

  -----------------------------------------------------------------------
  **Area**                            **Requirements**
  ----------------------------------- -----------------------------------
  Identity & workspace                Registration, login, MFA, workspace
                                      creation, invitations, roles,
                                      project membership.

  Upload                              Resumable multipart uploads, size
                                      limits, checksums, file validation,
                                      malware scanning, upload status.

  Profiling                           Row/column counts, data types,
                                      nulls, duplicates, cardinality,
                                      distributions, outliers, date
                                      ranges.

  Catalog                             Dataset metadata, schema history,
                                      tags, ownership, sensitivity
                                      labels, lineage, searchable
                                      descriptions.

  Modeling                            AI-suggested entity matching, join
                                      keys, relationships,
                                      normalized/analytical model
                                      suggestions.

  Query                               SQL execution,
                                      natural-language-to-SQL, query
                                      authorization, resource limits,
                                      explain plan, result pagination.

  Analytics                           Descriptive statistics,
                                      correlation, tests, regression,
                                      time series, grouping, sampling,
                                      and model evaluation.

  AI                                  Research planning, tool use,
                                      context retrieval, dataset
                                      selection, execution, verification,
                                      and interpretation.

  Visualization                       Charts, filters, drill-down,
                                      export, accessible color palettes,
                                      and chart recommendations.

  Reproducibility                     Versioned datasets, saved queries,
                                      code, environment, parameters,
                                      execution logs, output artifacts.

  Reporting                           Report templates, narrative,
                                      tables, charts, methodology,
                                      citations/evidence, export formats.

  Governance                          Tenant and project permissions,
                                      audit logs, retention, deletion,
                                      export, and sharing controls.
  -----------------------------------------------------------------------

# 8. Non-functional Requirements

  -----------------------------------------------------------------------
  **Category**                        **Target / Design Direction**
  ----------------------------------- -----------------------------------
  Security                            Least privilege; encryption in
                                      transit and at rest; strict tenant
                                      boundaries; auditable actions

  Performance                         Interactive metadata and previews;
                                      scalable analytical execution;
                                      asynchronous large jobs

  Scalability                         Horizontal scaling for ingestion,
                                      AI orchestration, and stateless API
                                      services; object storage scale-out

  Availability                        Graceful degradation; job retry;
                                      checkpointing; backup and recovery;
                                      defined SLOs per tier

  Reliability                         Idempotent ingestion, durable
                                      workflow state, checksummed assets,
                                      deterministic analytical artifacts

  Usability                           Progressive disclosure; no SQL
                                      requirement; inspectable advanced
                                      controls; accessible UI

  Portability                         Open data formats, S3 API,
                                      documented exports, configurable
                                      deployment

  Observability                       Distributed tracing, metrics, logs,
                                      job lineage, query telemetry,
                                      tenant-aware cost tracking

  Governance                          Data retention, consent/sensitivity
                                      labels, audit, reproducibility, and
                                      export controls
  -----------------------------------------------------------------------

# 9. MVP Scope

-   React web application with authentication and tenant workspaces.

-   Projects and research questions.

-   CSV, XLSX, JSON, and Parquet upload.

-   Asynchronous ingestion with profiling and quality checks.

-   Raw and curated storage on RustFS.

-   Parquet-backed analytical datasets with Iceberg table management.

-   Metadata catalog in PostgreSQL.

-   Rust API and ingestion services.

-   DataFusion SQL query service and Polars transformations.

-   AI data discovery and natural-language analysis planning.

-   SQL execution with policy enforcement.

-   Basic statistics and chart generation.

-   Evidence-linked analysis history and report export.

# 10. Out of Scope for Initial MVP

-   All possible connectors and source systems.

-   Full institutional SSO/SCIM and complex federation (design for
    later).

-   Full video/audio multimodal research processing.

-   Advanced distributed ML training.

-   Automatic publication submission.

-   Cross-tenant data sharing or pooled analytics without explicit
    consent.

-   Automatic AI changes to source datasets without user approval.

# 11. Success Metrics

  -----------------------------------------------------------------------
  **Metric**                          **Initial measurement**
  ----------------------------------- -----------------------------------
  Time-to-first-insight               Time from first upload to first
                                      useful verified analysis

  Upload-to-ready conversion          Percentage of uploads successfully
                                      profiled and queryable

  Analysis completion rate            Research questions that produce
                                      validated results

  Researcher activation               Users completing project + data
                                      upload + analysis

  Reproducibility                     Saved analyses successfully rerun
                                      against pinned versions

  Data quality adoption               Quality issues reviewed/resolved or
                                      acknowledged

  Trust                               User-rated confidence and evidence
                                      transparency

  Retention                           Researchers returning to projects
                                      and data

  Institutional adoption              Research groups, active seats,
                                      governed projects

  Unit economics                      Storage, compute, model, and
                                      ingestion cost per active
                                      researcher
  -----------------------------------------------------------------------

# 12. Product Differentiation

-   Persistent research workspace and research memory rather than
    ephemeral file chats.

-   Large-scale query execution instead of context-window-only analysis.

-   Research-methodology-aware AI agents.

-   Reproducible analysis artifacts.

-   Evidence and provenance attached to findings.

-   Structured, semi-structured, and unstructured data unified in one
    research environment.

-   Institutional privacy and deployment choices.

-   Proactive research opportunity discovery.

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
