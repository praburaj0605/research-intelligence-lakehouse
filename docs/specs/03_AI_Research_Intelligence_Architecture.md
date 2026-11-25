**AI Research Intelligence Architecture**

Agents • Skills • Evidence • Tool Execution • Research Memory

**PRODUCT • ARCHITECTURE • ENGINEERING • RESEARCH INTELLIGENCE**

# 1. AI System Philosophy

The AI layer is a planning, orchestration, interpretation, and
communication layer. It does not replace the database, query engine,
statistical libraries, document extraction pipeline, or evidence system.
AI proposes and coordinates; deterministic tools execute; validators
check; the researcher approves.

> Researcher question\
> │\
> ▼\
> Research Orchestrator\
> │\
> ├── Intent & research-question classifier\
> ├── Workspace context resolver\
> ├── Dataset / document discovery\
> ├── Research plan generator\
> ├── Skill selector\
> ├── Tool authorization\
> ├── Execution coordinator\
> ├── Evidence collector\
> ├── Verification layer\
> └── Answer / report composer

# 2. Agent Roles

  -----------------------------------------------------------------------
  **Agent**                           **Responsibility**
  ----------------------------------- -----------------------------------
  Research Orchestrator               Breaks requests into tasks, chooses
                                      agents/skills, tracks state,
                                      manages approvals, handles
                                      failures.

  Data Discovery Agent                Finds relevant assets, interprets
                                      schemas, profiles data, identifies
                                      possible joins and semantic
                                      matches.

  Data Quality Agent                  Detects missingness, duplicates,
                                      invalid values, distribution
                                      shifts, suspicious anomalies, and
                                      quality risks.

  Research Methodology Agent          Frames hypotheses, variables, study
                                      design, statistical assumptions,
                                      limitations, and methodology
                                      options.

  Query Planning Agent                Creates candidate SQL/dataframe
                                      plans and explains them; never
                                      bypasses query policy.

  Statistical Analysis Agent          Executes supported statistical
                                      workflows using deterministic
                                      libraries and validates
                                      assumptions.

  Data Science Agent                  ML, clustering, classification,
                                      forecasting, anomaly detection,
                                      model evaluation, feature
                                      preparation.

  Deep Research Agent                 External literature research,
                                      source discovery, evidence
                                      synthesis, citations, and
                                      research-gap exploration.

  Document Intelligence Agent         Extracts document text, structure,
                                      tables, entities, metadata, and
                                      searchable segments.

  Visualization Agent                 Selects chart types and generates
                                      chart specifications from validated
                                      results.

  Report Agent                        Creates structured reports with
                                      evidence, methodology, results,
                                      caveats, and reproducibility
                                      information.

  Decision Intelligence Agent         Scenario comparison, implications,
                                      risk analysis, recommendations, and
                                      uncertainty-aware decision support.

  Research Critic / Verifier          Checks unsupported claims,
                                      numerical consistency, methodology
                                      mismatch, citations, and
                                      overstatement.
  -----------------------------------------------------------------------

# 3. Skill Architecture

Skills are versioned, typed capabilities with explicit inputs, outputs,
permissions, dependencies, resource limits, and validation rules. A
skill may use deterministic code, an LLM, or a combination. Skills
should be independently testable and discoverable through a registry.

  -----------------------------------------------------------------------
  **Skill Group**                     **Examples**
  ----------------------------------- -----------------------------------
  Dataset discovery                   Find datasets by semantic
                                      description; filter by project,
                                      sensitivity, date, size, schema

  Profiling                           Column profile, missingness,
                                      cardinality, uniqueness,
                                      distribution, outlier detection

  Data preparation                    Type coercion, normalization,
                                      deduplication, joins, aggregations,
                                      sampling

  Statistics                          Descriptive statistics, t-test,
                                      chi-square, ANOVA, regression,
                                      correlation, confidence intervals

  Experiment analysis                 Pre/post, control-treatment,
                                      randomization checks,
                                      difference-in-differences

  Time series                         Trend, seasonality, forecasting,
                                      change-point, temporal joins

  Machine learning                    Train/test split, cross-validation,
                                      feature selection, classification,
                                      clustering, evaluation

  Literature                          Search, source ranking, citation
                                      extraction, evidence synthesis, gap
                                      analysis

  Visualization                       Chart recommendation, chart spec,
                                      accessible styling, export

  Reporting                           Methods, findings, tables,
                                      executive summary, limitations,
                                      bibliography

  Reproducibility                     Bundle query, data versions, code,
                                      parameters, model versions,
                                      execution metadata
  -----------------------------------------------------------------------

# 4. Agent Execution Contract

> SkillRequest {\
> tenant_id\
> workspace_id\
> project_id\
> actor_id\
> skill_id\
> skill_version\
> input_schema\
> input_payload\
> allowed_dataset_ids\
> allowed_document_ids\
> resource_budget\
> approval_state\
> idempotency_key\
> }\
> \
> SkillResult {\
> run_id\
> status\
> output_schema\
> output_payload\
> evidence_refs\[\]\
> artifacts\[\]\
> warnings\[\]\
> metrics\
> execution_trace\
> }

# 5. Research Question Workflow

1.  Classify request: descriptive, inferential, predictive, causal,
    exploratory, literature, or decision-oriented.

2.  Resolve active project, user permissions, and research context.

3.  Discover relevant datasets, documents, data definitions, and prior
    analyses.

4.  Assess data sufficiency and identify missing inputs.

5.  Generate a transparent analysis plan with methodology and
    assumptions.

6.  Ask for researcher confirmation if the plan changes data, uses
    sensitive variables, or performs consequential operations.

7.  Generate SQL/code or a typed analytical plan.

8.  Validate plan against allow-listed operations, dataset permissions,
    resource budgets, and policy.

9.  Execute deterministic tools.

10. Validate outputs: schema, counts, statistical assumptions, numerical
    checks, and consistency.

11. Collect evidence and lineage.

12. Generate interpretation separating result, inference, hypothesis,
    and limitation.

13. Offer next analyses and save reproducibility bundle.

# 6. Evidence Model

  -----------------------------------------------------------------------
  **Evidence Type**                   **Required Metadata**
  ----------------------------------- -----------------------------------
  Computed result                     Query/run ID, dataset/table
                                      versions, SQL/code hash,
                                      parameters, execution timestamp,
                                      output hash

  Statistical result                  Method, assumptions checked, sample
                                      size, effect size, statistic,
                                      p-value if applicable, confidence
                                      interval

  Literature evidence                 Source URL/DOI, title, author/date,
                                      quoted or paraphrased claim,
                                      citation location, retrieval
                                      timestamp

  AI interpretation                   Claim text, supporting evidence
                                      IDs, uncertainty, limitations,
                                      reviewer state

  Hypothesis                          Status (unverified), rationale,
                                      proposed test, supporting and
                                      contradicting evidence
  -----------------------------------------------------------------------

# 7. AI Safety and Guardrails

-   AI must not access tenant data directly; all access occurs through
    authorized tools.

-   Tool calls require tenant, workspace, project, and dataset scope.

-   SQL is parsed and policy-checked before execution.

-   No unrestricted shell, filesystem, network, or code execution from
    AI-generated instructions.

-   Statistical compute runs in isolated workers with CPU, memory,
    wall-time, and network limits.

-   Sensitive data is minimized in model context; use column-level
    masking and purpose-based access where possible.

-   Provider routing must honor tenant data residency and
    no-training/no-retention requirements where contracted.

-   Prompt injection from uploaded documents is treated as untrusted
    content, not system instructions.

-   AI-generated conclusions must cite executed evidence or external
    sources.

-   Model output is checked for numerical claims against the evidence
    payload.

-   Human approval gates for destructive transformations, sharing,
    external publication, or sensitive analysis.

# 8. Research Memory

-   Project context: question, objectives, hypotheses, variables, scope,
    and researcher decisions.

-   Dataset context: definitions, schema, approved relationships,
    quality history, sensitivity labels.

-   Analysis memory: prior runs, methodology, parameter choices,
    findings, and unresolved issues.

-   Researcher preferences: report format, statistical approach
    preferences, visualization conventions.

-   Memory items are provenance-tagged and editable/deletable according
    to governance policy.

-   Memory must never become a cross-tenant retrieval surface.

# 9. Model Routing

  -----------------------------------------------------------------------
  **Task**                            **Routing Principle**
  ----------------------------------- -----------------------------------
  Classification / extraction         Prefer small, low-cost models or
                                      deterministic parsers where quality
                                      is sufficient

  Research planning                   Use reasoning-capable model with
                                      project context and strict
                                      structured output

  SQL generation                      Model with schema grounding;
                                      validate syntax and access policy

  Statistics                          Deterministic statistical
                                      libraries; LLM only for planning
                                      and interpretation

  Literature synthesis                Research-capable model with
                                      web/source retrieval and citations

  Report writing                      Model chosen for quality, with
                                      evidence bundle and report schema

  Sensitive institutional data        Tenant-configured model endpoint,
                                      private deployment, or approved
                                      provider
  -----------------------------------------------------------------------

# 10. Evaluation Framework

  -----------------------------------------------------------------------
  **Evaluation**                      **Measures**
  ----------------------------------- -----------------------------------
  Question routing                    Correct task category, required
                                      agent/skill selection

  Dataset retrieval                   Recall/precision of relevant
                                      datasets and fields

  SQL generation                      Execution correctness, policy
                                      compliance, semantic correctness

  Statistical validity                Method suitability, assumptions,
                                      numerical agreement with reference

  Evidence grounding                  Claims supported by result/source
                                      evidence

  Report quality                      Completeness, reproducibility,
                                      caveats, readability

  Security                            Cross-tenant leakage tests, prompt
                                      injection, tool abuse, unauthorized
                                      query attempts

  Cost                                Tokens, compute, storage, query
                                      cost per completed research task
  -----------------------------------------------------------------------

# 11. Example Research Skill Definition

> skill: correlation_analysis\
> version: 1\
> inputs:\
> dataset_id: required\
> variable_x: required\
> variable_y: required\
> method: \[pearson, spearman, kendall\]\
> missing_policy: \[pairwise, listwise, explicit\]\
> permissions:\
> read_dataset: true\
> write_dataset: false\
> external_network: false\
> limits:\
> max_rows: tenant_policy\
> max_runtime_seconds: 120\
> outputs:\
> sample_size\
> coefficient\
> confidence_interval\
> p_value\
> diagnostics\
> evidence_refs\
> validation:\
> - variable_types_compatible\
> - missingness_reported\
> - assumptions_or_method_limitations_documented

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
