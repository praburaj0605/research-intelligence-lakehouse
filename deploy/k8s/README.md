# Kubernetes deployment and rollback runbook

The platform runs on Kubernetes from these Kustomize manifests (TD-034). The
local Docker Compose stack in `deploy/dev` is for development only.

| Path | What it is |
|---|---|
| `base/` | Every component: API, general worker, statistics worker, web, migration Job, Services, Ingress, NetworkPolicies, PodDisruptionBudgets |
| `overlays/staging/` | Production-shaped staging (`RDL_ENV=staging`), one replica of each component, images tagged `main` |
| `overlays/production/` | Shared multi-tenant production, pinned release tags, API autoscaling |
| `overlays/dedicated/` | One institution: its own namespace, identity provider, bucket, catalog warehouse and egress range. Copy this overlay for each institution |

## What must exist before the first deployment

The manifests do not create these:

- **PostgreSQL 16 or later.** Create three login roles:
  - an owner role for migrations;
  - `rdl_api` for the API;
  - `rdl_worker` for the workers.

  None of these roles may have `BYPASSRLS`. Migrations create the
  `rdl_policy` role themselves.
- **Object storage**: an S3-compatible bucket (AWS S3, RustFS, ...), an Azure
  Blob Storage / ADLS Gen2 container, or a Google Cloud Storage bucket, with
  versioning and server-side encryption. A dedicated deployment needs its own
  bucket and its own key. Set the backend in the ConfigMap (TD-053):

  | Backend | Settings | Credentials |
  |---|---|---|
  | `s3` | `RDL_STORAGE__S3_ENDPOINT`, `…__S3_REGION`, `…__S3_BUCKET` | `s3-access-key` and `s3-secret-key`, or neither to use the pod's identity (EKS IRSA: annotate the `rdl` service account with the role ARN) |
  | `azure` | `RDL_STORAGE__AZURE_ACCOUNT`, `…__AZURE_CONTAINER` | `RDL_STORAGE__AZURE_ACCESS_KEY_FILE`, or unset to use Azure Workload Identity / managed identity (label the pods `azure.workload.identity/use: "true"` and annotate the service account with the client id) |
  | `gcs` | `RDL_STORAGE__GCS_BUCKET` | `RDL_STORAGE__GCS_SERVICE_ACCOUNT_KEY_FILE` (key JSON), or unset to use GKE Workload Identity (annotate the service account with the Google service account) |

  Remove the `RDL_STORAGE__S3_*_FILE` lines from the ConfigMap when you do not
  use static S3 keys. The lake's tables live wherever the Lakekeeper warehouse
  points; set `RDL_LAKE__TABLE_ROOT` to its root (`s3://…`, `abfss://…` or
  `gs://…`) so the lake reads with the matching storage.
- **The Lakekeeper REST catalog**, with a warehouse that points at the bucket.
- **ClamAV** (`clamd`), reachable as `clamav:3310`, or at the address you
  set in `RDL_SCANNER__CLAMD_ADDR`.
- **Linux 6.7 or later on the nodes that run the statistics worker.** The
  engine runs in a Landlock sandbox (TD-040). On older kernels only its
  file access is restricted, and without Landlock statistics runs are
  refused. A successful run records `landlock-abi…` in its engine details.
- **An OIDC identity provider.** Register two clients:
  - `rdl-web`, a public client using PKCE;
  - `rdl-api`, the audience.
- **The ingress-nginx controller**, running in the `ingress-nginx` namespace.
  The web NetworkPolicy allows ingress from that namespace only.
- **A TLS certificate**, stored in the Secret `rdl-tls`.
- **The Secret `rdl-secrets`.** Create it with External Secrets, Vault or
  `kubectl create secret`. It needs these keys:

  | Key | Content |
  |---|---|
  | `database-url-api` | `postgres://rdl_api:…@host/rdl?sslmode=verify-full` |
  | `database-url-worker` | the worker's URL |
  | `database-url-migrate` | the owner's URL |
  | `s3-access-key` | object-storage access key |
  | `s3-secret-key` | object-storage secret key |
  | `lakekeeper-credential` | catalog OAuth2 `client_id:client_secret` |
  | `ai-api-key` | optional; only when a copilot provider is configured |
  | `smtp-url` | optional; invitation emails (US-2.2, TD-066): `smtps://user:password@smtp.example.org:465` or `smtp://user:password@smtp.example.org:587?tls=required`. Set `RDL_EMAIL__SMTP_URL_FILE`, `RDL_EMAIL__FROM` (e.g. `Research Lakehouse <noreply@example.org>`) and `RDL_EMAIL__PUBLIC_URL` (the sign-in address) in the ConfigMap. Works with Amazon SES, SendGrid, Azure Communication Services, Microsoft 365 or a university relay. Allow the SMTP port (465 or 587) in `rdl-backend-egress` for the worker |
  | — | report sharing (TD-067): final reports can always be shared with members of the organisation. To allow links that need no sign-in, set `RDL_REPORTS__PUBLIC_LINKS: "true"` in the ConfigMap; only admins and data stewards can make them, and never for reports that read sensitive or restricted tables |
  | `connector-key` | optional; 32 random bytes, base64 (`openssl rand -base64 32`), sealing database-connection passwords. To turn connectors on, set `RDL_CONNECTORS__ENABLED: "true"` and uncomment `RDL_CONNECTORS__SECRET_KEY_FILE` in the ConfigMap. Losing or changing this key makes stored connection passwords unreadable; admins then re-enter them. The backend NetworkPolicy allows ports 5432 and 443 only: add the ports of the databases or catalogs you import from (3306 MySQL, 1433 SQL Server, ...) to `rdl-backend-egress`. |

**Cloud key management (EN-3.5, TD-059).** The connector key can be stored
wrapped by the cloud's key service instead of in the clear; the API and the
worker unwrap it once at start-up with their pod identity and keep it only in
memory. Put one of these in `connector-key`:

| Service | Value | The pod's identity needs |
|---|---|---|
| AWS KMS | `kms:aws:<key ARN>:<base64 ciphertext>` (from `aws kms encrypt --plaintext fileb://key.bin`) | `kms:Decrypt` on that key (EKS IRSA) |
| Google Cloud KMS | `kms:gcp:projects/<p>/locations/<l>/keyRings/<r>/cryptoKeys/<k>:<base64 ciphertext>` | `roles/cloudkms.cryptoKeyDecrypter` (GKE Workload Identity) |
| Azure Key Vault | `kms:azure:https://<vault>.vault.azure.net/keys/<name>/<version>:<base64url ciphertext>` (wrapped with RSA-OAEP-256) | *unwrapKey* on the key (Azure Workload Identity) |

Every other secret already comes from a mounted file. To keep those in the
cloud's secret manager too, mount them with the Secrets Store CSI driver or
External Secrets (AWS Secrets Manager, Azure Key Vault, Google Secret
Manager); nothing in the platform changes.

Secrets are mounted as files and read through the `RDL_*_FILE` convention, so
they never appear in the pod's environment. The production configuration
checks refuse to start the API if any of these settings is wrong:

- authentication is not OIDC;
- an HS256 secret is set;
- object storage is accessed over plain HTTP;
- the lake catalog is not the REST catalog;
- the malware scanner is not `clamd`.

## Check the manifests before you apply them

Run these checks from the repository root. CI runs the same check in the
`manifests` job.

```sh
kustomize build deploy/k8s/overlays/production | kubeconform -strict -summary -kubernetes-version 1.31.0 -
kubectl diff -k deploy/k8s/overlays/production
```

## Release

1. Tag the commit, for example `git tag v0.2.0 && git push origin v0.2.0`.
   The `release` workflow then publishes these images to GHCR:
   - `ghcr.io/praburaj0605/research-intelligence-lakehouse/api`;
   - `ghcr.io/praburaj0605/research-intelligence-lakehouse/stats`;
   - `ghcr.io/praburaj0605/research-intelligence-lakehouse/web`.

   On every push to main the workflow also publishes the `main` tag, which staging runs. Each image comes with an SBOM and a signed build-provenance attestation.
2. Check the image's supply-chain records. The SBOM and the build provenance
   are pushed with every image:
   `docker buildx imagetools inspect ghcr.io/…/api:v0.2.0 --format '{{ json .Provenance }}'`.
   GitHub also stores a signed attestation, which you check with
   `gh attestation verify oci://ghcr.io/…/api:v0.2.0 --repo praburaj0605/research-intelligence-lakehouse`,
   but only once the repository is public or moved to an organization.
3. Change `newTag` for each image in the overlay you are promoting. Start with
   staging, then production. Open a pull request: the reviewed change is the
   deployment record.

## Deploy

1. **Run the migrations first.** The rolling update of the API pods does not
   apply migrations (`RDL_RUN_MIGRATIONS=false`).

   ```sh
   kubectl -n rdl delete job rdl-migrate --ignore-not-found
   kubectl apply -k deploy/k8s/overlays/production --selector app.kubernetes.io/name=rdl-migrate
   kubectl -n rdl wait --for=condition=complete job/rdl-migrate --timeout=10m
   ```

   Migrations are additive and backward compatible with the previous release.
   The release that is still running keeps working while the new pods start.
2. **Apply the rest.**

   ```sh
   kubectl apply -k deploy/k8s/overlays/production
   kubectl -n rdl rollout status deploy/rdl-api deploy/rdl-web deploy/rdl-worker deploy/rdl-stats-worker --timeout=10m
   ```

   The API and the web use `maxUnavailable: 0`, so the old pods keep serving
   until the new pods pass `/readyz`.

   The workers stop gracefully:
   - the general worker has 120 seconds to finish its current job;
   - the statistics worker has 330 seconds, which is longer than the
     longest statistics run.

   If a worker stops in the middle of a job, its lease expires and another
   worker takes the job.
3. **Check the deployment.**
   - Open `https://<host>/`.
   - Sign in.
   - Open a project.
   - Confirm that `GET /api/v1/features` shows the capabilities you expect.

## Debugging the distroless images (TD-046)
The API, worker and statistics images contain only their binaries and libraries: no shell, no package manager, no curl. `kubectl exec … -- sh` therefore fails by design. To inspect a running pod, attach an ephemeral debug container that shares its process namespace:

```sh
kubectl debug -it pod/<api-pod> --image=busybox:1.38-musl --target=api -- sh
# the app's filesystem is visible under /proc/1/root
```

Logs (`kubectl logs`), the `/healthz` and `/readyz` endpoints and OpenTelemetry traces remain the first tools.

## Roll back

- **The application only.** Revert the overlay's image tags, then apply again:

  ```sh
  git revert <promotion commit>
  kubectl apply -k deploy/k8s/overlays/production
  ```

  For an emergency rollback, you can run `kubectl -n rdl rollout undo
  deploy/<name>` for each deployment. After an emergency rollback, revert the
  tags in git so the next apply does not undo the rollback.
- **The database.** Migrations are not reversed. Because every migration is
  additive, the previous release runs on the newer schema. If a migration
  itself damages data, restore the database to a point in time from before
  the migration, following the backup and restore drill in
  PRODUCTION_READINESS.md. Then deploy the previous release.
- **Lake tables and objects.** The object-storage versioning and Iceberg
  snapshots keep earlier states. A rollback of the application does not
  change them.

## Dedicated institutional deployment (US-10.5)

1. Copy `overlays/dedicated` to `overlays/<institution>`.
2. Replace the example values:
   - the namespace;
   - the issuer;
   - the S3 endpoint and bucket;
   - the catalog URI and warehouse;
   - the host name;
   - the egress range (CIDR).
3. Create the institution's own database, bucket and encryption key, catalog
   warehouse and `rdl-secrets`. Do not share any of these with another
   deployment.
4. Keep `RDL_AI__PROVIDER=disabled` until the institution approves an AI
   provider. To offer an in-house model next to the default, add a named
   provider (TD-038), for example:

   ```
   RDL_AI_PROVIDERS__INHOUSE__PROVIDER=openai_compatible
   RDL_AI_PROVIDERS__INHOUSE__BASE_URL=https://llm.example-university.edu/v1
   RDL_AI_PROVIDERS__INHOUSE__MODEL=llama-4-70b
   RDL_AI_PROVIDERS__INHOUSE__API_KEY_FILE=/run/secrets/rdl/inhouse-llm-key
   ```

   Cloud model services (TD-054) are configured the same way:

   ```
   # AWS Bedrock (Converse API): Claude, Llama, Mistral, Titan, ...
   RDL_AI__PROVIDER=bedrock
   RDL_AI__REGION=eu-central-1
   RDL_AI__MODEL=eu.anthropic.claude-sonnet-4-5-20250929-v1:0
   # either a Bedrock API key, or nothing: the pod's IAM role (EKS IRSA)
   # RDL_AI__API_KEY_FILE=/run/secrets/rdl/ai-api-key

   # Azure OpenAI: a deployment in your Azure resource
   RDL_AI__PROVIDER=azure_openai
   RDL_AI__ENDPOINT=https://my-resource.openai.azure.com
   RDL_AI__DEPLOYMENT=research-gpt
   # either an API key, or nothing: Entra ID through Azure Workload Identity
   # (the pod needs the Cognitive Services OpenAI User role)
   # RDL_AI__API_KEY_FILE=/run/secrets/rdl/ai-api-key
   ```

   Search by meaning (TD-068) needs an embedding model from the same
   provider. Without one, dataset search matches words only. Anthropic offers
   no embeddings, so with Anthropic as the provider search also matches words only:

   ```
   RDL_AI__EMBEDDING_MODEL=text-embedding-3-small        # openai_compatible (OpenAI, vLLM, Ollama: nomic-embed-text)
   RDL_AI__EMBEDDING_MODEL=amazon.titan-embed-text-v2:0  # bedrock (or cohere.embed-multilingual-v3)
   RDL_AI__EMBEDDING_MODEL=text-embedding-005            # vertex (or gemini-embedding-001)
   RDL_AI__EMBEDDING_DEPLOYMENT=research-embed           # azure_openai: a text-embedding-3 deployment
   ```

   A workspace admin then chooses it on the settings page. Allow the
   model's address in the backend egress NetworkPolicy. The copilot is then hidden in the web application, because
   `GET /v1/features` reports it as off.
5. Release and deploy as described above, using the institution's overlay.

## Erasure and backups (KI-029)

Before go-live, run `deploy/drills/storage-drill.sh` against the
institution's object store (TD-070). It checks versioning and lifecycle
rules, tenant-scoped credentials and a backup/restore with checksums. It
creates and removes its own buckets.

When a project is erased, the platform removes the project's rows, stored
objects and lake tables (TD-032). Copies outside the platform remain until
their own retention ends:

- **Object-storage versioning.** Set a lifecycle rule that expires
  noncurrent versions, for example after 30 days. Until then, the earlier
  versions of erased objects can be recovered.
- **The catalog.** For tenants with an erasure obligation, set the Lakekeeper
  warehouse to hard delete. A soft-deleted table keeps its files until the
  warehouse's own expiry.
- **Database backups.** Point-in-time recovery keeps erased rows until the
  backup retention ends. Write the retention period, for example 35 days, in
  the institution's data-processing agreement. A restore made from an earlier
  backup must run the erasure again for every project whose deletion is
  recorded in the audit log (`project.delete`).
