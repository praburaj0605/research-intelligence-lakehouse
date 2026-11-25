**Security, Multi-Tenancy & Data Governance**

Privacy-First Research Infrastructure

**PRODUCT • ARCHITECTURE • ENGINEERING • RESEARCH INTELLIGENCE**

# 1. Security Objectives

-   Prevent unauthorized access to another tenant\'s data, metadata,
    files, embeddings, query results, and AI memory.

-   Protect confidential, personal, human-subject, and unpublished
    research data.

-   Provide institutional controls, auditability, retention, export, and
    deletion.

-   Minimize data exposure to external AI providers and third-party
    services.

-   Make security enforceable at the API, metadata, query, storage, and
    compute layers.

# 2. Tenant Isolation Model

  -----------------------------------------------------------------------
  **Layer**                           **Isolation Requirement**
  ----------------------------------- -----------------------------------
  Identity                            Every request resolves to an
                                      authenticated actor and authorized
                                      tenant membership.

  API                                 Tenant scope is mandatory and
                                      validated; never trust
                                      client-supplied tenant IDs alone.

  Metadata                            Tenant ownership enforced in
                                      queries, keys, indexes, and service
                                      access policies.

  Object storage                      Tenant prefixes/buckets plus scoped
                                      credentials or policy; object
                                      access mediated.

  Catalog                             Namespaces and catalog access
                                      scoped to tenant/workspace; no
                                      global unfiltered listing.

  Query engine                        Dataset authorization before
                                      planning; tenant filter/policy
                                      enforcement; secure credentials.

  AI context                          Retrieval only from authorized
                                      workspace/project/dataset scopes.

  Vector/search                       Tenant and project filters enforced
                                      server-side and tested against
                                      bypass attempts.

  Compute                             Job identity, sandbox, ephemeral
                                      credentials, resource quotas, no
                                      tenant-crossing mounts.

  Cache                               Tenant-aware cache keys; avoid
                                      shared result cache leakage.

  Audit                               Tenant context recorded; sensitive
                                      data not unnecessarily logged.
  -----------------------------------------------------------------------

# 3. Isolation Tiers

  --------------------------------------------------------------------------
  **Tier**                **Recommended Controls**   **Target**
  ----------------------- -------------------------- -----------------------
  Shared SaaS             Logical tenant isolation,  Individuals / small
                          scoped object paths,       research groups
                          row-level tenant           
                          ownership, quotas, shared  
                          compute with job isolation 

  Enhanced                Dedicated encryption keys, Sensitive projects /
                          stronger workload          departments
                          isolation, optional        
                          dedicated catalog/storage  
                          namespaces, private model  
                          routing                    

  Dedicated institution   Dedicated environment or   Universities / labs /
                          cluster, private           healthcare
                          networking,                
                          tenant-specific            
                          storage/catalog/compute,   
                          institutional IAM          

  On-premises             Customer-controlled        Restricted / regulated
                          infrastructure, local      research
                          model option, local        
                          storage, disconnected      
                          operations where feasible  
  --------------------------------------------------------------------------

# 4. Authentication and Authorization

-   OIDC/OAuth2-based authentication; avoid implementing identity
    protocols from scratch.

-   MFA support and session lifecycle controls.

-   RBAC baseline: platform admin, tenant admin, workspace owner,
    project owner, researcher, collaborator, data steward, auditor,
    read-only.

-   ABAC extension: sensitivity, consent, purpose, institution policy,
    project membership, data residency.

-   Dataset-level and project-level permissions.

-   Service identities and short-lived credentials for workers.

-   Authorization decisions should be centralized or expressed through a
    consistent policy layer.

-   Default deny for data access.

# 5. Encryption and Key Management

-   TLS for all external and internal service communications where
    practical.

-   Encryption at rest for object storage, databases, backups, and
    artifacts.

-   Tenant-specific key strategy for institutional/dedicated tiers;
    evaluate envelope encryption.

-   Secrets managed by a secret manager or deployment secret mechanism.

-   Key rotation, revocation, and documented recovery procedures.

-   Do not log API keys, access tokens, raw sensitive values, or full
    uploaded content.

# 6. Data Sensitivity and Research Governance

  -----------------------------------------------------------------------
  **Label**               **Example**             **Policy Direction**
  ----------------------- ----------------------- -----------------------
  Public                  Publicly released       Normal access;
                          datasets                attribution and license
                                                  metadata

  Internal                Institutional           Workspace membership
                          operational research    controls

  Confidential            Unpublished research,   Restricted sharing;
                          proprietary data        controlled exports

  Sensitive               Personal, student,      Purpose controls,
                          health, human-subject   minimization, enhanced
                          data                    audit, approved AI
                                                  routing

  Restricted              High-risk or regulated  Dedicated environment,
                          data                    no external model
                                                  transmission without
                                                  explicit approval
  -----------------------------------------------------------------------

# 7. AI Privacy Controls

-   Model-provider configuration is tenant-aware.

-   Sensitive columns can be masked, pseudonymized, or excluded from AI
    context.

-   Prompt and response logging must be configurable and data-minimized.

-   Uploaded content is untrusted and cannot alter agent system
    instructions.

-   External web research must never expose private research data in
    search queries.

-   Model requests should include only the minimum necessary evidence
    and context.

-   Tenant admins can define approved models, providers, retention
    rules, and regional constraints.

-   Clearly disclose when an external model is used and what data
    categories may be sent.

# 8. Secure Query and Compute

-   SQL parser and AST policy checks before execution.

-   Read-only query mode by default; write operations require explicit
    capability.

-   Allow-list supported operations for AI-generated queries.

-   Mandatory query time, memory, concurrency, and result-size limits.

-   Cancellation support and progress reporting.

-   Prevent arbitrary file paths, external network access, and
    credential access.

-   Compute workers run in isolated containers or sandboxed execution
    environments.

-   Resource quotas per tenant, project, and job.

-   Use scoped object-storage access and short-lived credentials.

-   Validate and sanitize exports and generated artifacts.

# 9. Audit Events

-   Authentication, session, MFA, and membership changes.

-   Dataset upload, download, delete, share, and permission change.

-   Data access, query execution, export, and report generation.

-   AI agent/tool execution and sensitive context access.

-   Model/provider configuration changes.

-   Retention/deletion and administrative actions.

-   Audit records should be tamper-resistant, access-restricted, and
    retention-controlled.

# 10. Retention, Deletion, and Portability

-   Dataset retention policy per tenant and project.

-   Delete workflow covering raw files, derived tables, indexes,
    embeddings, caches, reports, and backups according to policy.

-   Support export of raw data, open-format tables, metadata, analyses,
    and reproducibility bundles.

-   Document backup retention and deletion lag.

-   Provide project-level archive and restore where feasible.

-   Preserve legal/consent metadata and restrictions.

# 11. Threat Model

  -----------------------------------------------------------------------
  **Threat**                          **Control**
  ----------------------------------- -----------------------------------
  Cross-tenant access                 Tenant-scoped auth, storage
                                      policies, query policy, isolation
                                      tests

  Prompt injection in papers/files    Treat documents as data; tool
                                      permissions remain outside prompt

  SQL injection / unsafe AI SQL       Parameterized operations, AST
                                      validation, read-only default,
                                      resource limits

  Malicious uploads                   File type validation, scanning,
                                      sandboxed parsers, size limits

  Credential exfiltration             No secrets in model context;
                                      short-lived credentials; restricted
                                      workers

  Data leakage through reports        Report permissions, output
                                      scanning, tenant ownership, sharing
                                      approvals

  Model provider exposure             Data minimization, approved
                                      provider list, regional routing,
                                      private model option

  Cache leakage                       Tenant-scoped cache keys and
                                      authorization checks on cache
                                      retrieval

  Insider misuse                      Least privilege, audit, separation
                                      of duties, administrative access
                                      review
  -----------------------------------------------------------------------

# 12. Security Acceptance Gates

-   Automated tests prove tenant A cannot access tenant B metadata,
    object paths, query results, embeddings, or memory.

-   Authorization tests cover direct object IDs, guessed identifiers,
    pagination, export, and background jobs.

-   Threat model review completed before public beta.

-   Penetration test before institutional production rollout.

-   Backup and restore tested.

-   Incident response and data breach procedures documented.

-   AI tool-abuse and prompt-injection test suite maintained.

-   Sensitive-data handling and provider policies reviewed for each
    deployment tier.
