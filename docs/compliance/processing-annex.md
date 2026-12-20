# Technical annex for the data-processing record

DRAFT, technical facts only, taken from the code. A lawyer or privacy officer turns this into the data-processing record, the subprocessor list, the retention schedule and the privacy notice (gap C1). Nothing here is legal advice. Check every line against the real deployment before use.

## 1. Personal data held

| Data | Whose | Where | Source |
|---|---|---|---|
| Subject id, email (only if the sign-in provider verified it), display name | Every user | `users` table | Sign-in token |
| Role, ownership, join date, optional access end date | Every member | `memberships` | Invitations, SSO mapping, SCIM |
| Project, team and workspace-owner memberships | Members | `project_members`, `team_members`, `workspace_owners` | Owners and admins |
| Query text (SQL), time, status | People who run queries | `query_runs` | The person |
| Audit events: who did what, when, to which resource | Every user | `audit_events` (hash-chained, append-only) | The system |
| Security events (probes, denials) | Users and outsiders | security events table | The system |
| Research data: uploaded files, tables, reports, notes | Research participants or whoever the files describe | Object store and lake catalogue | Uploaded by members |
| Connector credentials | Organisations | Encrypted in the database | Admins |
| IP address and user agent | Callers | Application logs, not stored in tables | Requests |

Research data may contain personal data of study participants. The organisation is the controller for that data; the platform operator is the processor. Sensitivity labels and download rules exist per table.

## 2. Where data goes (candidate subprocessors, depending on configuration)

| Service | Used for | What it receives | Switch |
|---|---|---|---|
| Cloud provider (AWS, Azure or GCP) | Compute, database, object store | Everything stored | Terraform in `deploy/terraform/` |
| Identity provider (OIDC) | Sign-in | Nothing from the platform; the platform reads tokens | `auth.*` |
| AI model provider (Anthropic, an OpenAI-compatible endpoint, Bedrock, Azure OpenAI or Vertex) | Copilot | Question text and the table schemas and sample rows the policy allows; never sent when the organisation's AI policy is off | `ai.*`, per-organisation AI policy |
| Embedding provider | Search by meaning | Dataset descriptions and column names | `embeddings` settings |
| Email sender (SMTP) | Invitations and notices | Recipient email and message text | `email.*` |
| OpenTelemetry collector and logging stack | Metrics and traces | Route templates and status codes, no tenant or user ids in metrics | `RDL_OTEL_ENABLED` |
| Customer databases | Connector imports | Read-only queries chosen by the organisation | per connection |

Which of these a customer actually has depends on their deployment. The subprocessor list must be built from the real configuration.

## 3. Retention (what the code does today)

| Data | Behaviour |
|---|---|
| Project archive and deletion | An owner archives a project (read-only); an archived project is erased by the worker once the organisation's retention period has passed, or when an owner requests deletion (`retention.rs`) |
| Organisation deletion | Requested by an owner, grace period, then erased by the worker; audit events are kept (`tenant_erasure.rs`) |
| Query runs and results | Kept until the project or organisation is removed; result files follow the retention setting |
| Audit and security events | Kept indefinitely today; no archive or expiry (gap C4) |
| Member removed | Membership and project and team links removed at once; their audit events remain |
| Application logs and metrics | Set by the deployment, not by the code |

Open decision for the privacy officer: how long audit events about a person are kept after they leave, and whether the actor id is replaced by a pseudonym after that period (the hash chain would need a documented procedure for this).

## 4. Rights of individuals

| Right | Today |
|---|---|
| Access, portability | `GET /v1/me/export` and the "Your data" card in Settings (own profile, memberships, queries, activity) |
| Erasure | Through an organisation owner (offboarding); no self-service request yet (gap C2) |
| Rectification | Name and email come from the sign-in provider |
| Restriction, objection | Not built; handled manually by the operator |

## 5. Security measures (summary)

See `docs/compliance/control-map.md` and `docs/security/threat-model.md`.

## 6. International transfers

Depends on the regions chosen in Terraform and on the AI provider's region. Region is a deployment setting; the code does not move data between regions.
