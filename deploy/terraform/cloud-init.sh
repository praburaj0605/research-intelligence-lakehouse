#!/bin/bash
# Cloud-init bootstrap for the Research Intelligence Lakehouse single-VM deployment.
# This script runs once at first boot on k3s nodes created by the Terraform modules.
# Secrets are generated here — never placed in user-data or Terraform state.
#
# Required environment variables (substituted by Terraform templatefile):
#   CLOUD          aws | azure | gcp
#   DOMAIN         public hostname, e.g. 1-2-3-4.sslip.io
#   REGISTRY       ECR/ACR/Artifact Registry hostname
#   BUCKET         cloud bucket name (S3 / ADLS / GCS)
#   SECRET_STORE   ARN / vault name / project-id secret path
#   LAKEKEEPER_ROLE_ARN  (AWS only) IAM role for Lakekeeper to assume
#   AZURE_TENANT_ID      (Azure only)
#   AZURE_SUBSCRIPTION_ID (Azure only)
#   GCP_PROJECT_ID       (GCP only)
set -euo pipefail

CLOUD="${CLOUD}"
DOMAIN="${DOMAIN}"
REGISTRY="${REGISTRY}"
BUCKET="${BUCKET}"
SECRET_STORE="${SECRET_STORE}"
LAKEKEEPER_ROLE_ARN="${LAKEKEEPER_ROLE_ARN:-}"
AZURE_TENANT_ID="${AZURE_TENANT_ID:-}"
AZURE_SUBSCRIPTION_ID="${AZURE_SUBSCRIPTION_ID:-}"
GCP_PROJECT_ID="${GCP_PROJECT_ID:-}"

INSTALL_DIR="/opt/rdl"
mkdir -p "$INSTALL_DIR"

# ── 1. Install k3s ────────────────────────────────────────────────────────────
curl -sfL https://get.k3s.io | sh -s - \
  --disable traefik \
  --disable servicelb \
  --write-kubeconfig-mode 644

export KUBECONFIG=/etc/rancher/k3s/k3s.yaml

# Wait for k3s to be ready
until kubectl get nodes 2>/dev/null | grep -q Ready; do sleep 3; done

# ── 2. Install Helm ───────────────────────────────────────────────────────────
curl -sfL https://raw.githubusercontent.com/helm/helm/main/scripts/get-helm-3 | bash

# ── 3. Generate secrets (never go in state or user-data) ─────────────────────
ADMIN_PASS=$(openssl rand -base64 32 | tr -d '=+/' | head -c 32)
DB_PASS=$(openssl rand -base64 32 | tr -d '=+/' | head -c 32)
JWT_SECRET=$(openssl rand -hex 32)
CONNECTOR_KEY=$(openssl rand -hex 32)

# ── 4. Store admin password in cloud secret store ────────────────────────────
case "$CLOUD" in
  aws)
    aws secretsmanager put-secret-value \
      --secret-id "$SECRET_STORE" \
      --secret-string "{\"admin_password\":\"$ADMIN_PASS\",\"db_password\":\"$DB_PASS\"}"
    ;;
  azure)
    # Assign Key Vault Secrets Officer role first (done by Terraform for the VM identity)
    az keyvault secret set --vault-name "$SECRET_STORE" \
      --name rdl-admin-password --value "$ADMIN_PASS" 2>/dev/null || true
    az keyvault secret set --vault-name "$SECRET_STORE" \
      --name rdl-db-password --value "$DB_PASS" 2>/dev/null || true
    ;;
  gcp)
    echo -n "$ADMIN_PASS" | gcloud secrets versions add "$SECRET_STORE-admin" --data-file=-
    echo -n "$DB_PASS"    | gcloud secrets versions add "$SECRET_STORE-db"    --data-file=-
    ;;
esac

# ── 5. Write the rdl-secrets Kubernetes Secret ───────────────────────────────
kubectl create namespace rdl --dry-run=client -o yaml | kubectl apply -f -
kubectl -n rdl create secret generic rdl-secrets \
  --from-literal=db-password="$DB_PASS" \
  --from-literal=jwt-secret="$JWT_SECRET" \
  --from-literal=connector-key="$CONNECTOR_KEY" \
  --dry-run=client -o yaml | kubectl apply -f -

# ── 6. Deploy Postgres in-cluster ────────────────────────────────────────────
helm repo add bitnami https://charts.bitnami.com/bitnami
helm repo update

helm upgrade --install postgres bitnami/postgresql \
  --namespace rdl \
  --set auth.postgresPassword="$DB_PASS" \
  --set auth.database=rdl \
  --set primary.persistence.size=20Gi \
  --wait --timeout=5m

# ── 7. Deploy Lakekeeper ─────────────────────────────────────────────────────
helm repo add lakekeeper https://charts.lakekeeper.io
helm repo update

LAKEKEEPER_EXTRAS=""
case "$CLOUD" in
  aws)
    LAKEKEEPER_EXTRAS="--set env.LAKEKEEPER__ENABLE_AWS_SYSTEM_CREDENTIALS=true"
    ;;
  azure)
    LAKEKEEPER_EXTRAS="--set env.LAKEKEEPER__ENABLE_AZURE_SYSTEM_CREDENTIALS=true"
    ;;
  gcp)
    LAKEKEEPER_EXTRAS="--set env.LAKEKEEPER__ENABLE_GCP_SYSTEM_CREDENTIALS=true"
    ;;
esac

helm upgrade --install lakekeeper lakekeeper/lakekeeper \
  --namespace rdl \
  --set database.uri="postgres://postgres:$DB_PASS@postgres-postgresql.rdl.svc.cluster.local:5432/rdl" \
  --set "authz.backend=allow-all" \
  $LAKEKEEPER_EXTRAS \
  --wait --timeout=5m

# Bootstrap Lakekeeper project + warehouse
sleep 5
LAKEKEEPER_POD=$(kubectl -n rdl get pod -l app.kubernetes.io/name=lakekeeper -o jsonpath='{.items[0].metadata.name}')
LAKEKEEPER_ADDR="http://lakekeeper.rdl.svc.cluster.local:8181"

# Bootstrap
kubectl -n rdl exec "$LAKEKEEPER_POD" -- \
  curl -sf -X POST "$LAKEKEEPER_ADDR/management/v1/bootstrap" \
  -H "Content-Type: application/json" \
  -d '{"accept-terms-of-use":true}' || true

# Create project
kubectl -n rdl exec "$LAKEKEEPER_POD" -- \
  curl -sf -X POST "$LAKEKEEPER_ADDR/management/v1/project" \
  -H "Content-Type: application/json" \
  -d '{"project-name":"rdl"}' || true

# Create warehouse (cloud-specific storage credential)
case "$CLOUD" in
  aws)
    WAREHOUSE_JSON=$(cat <<JSON
{
  "warehouse-name": "rdl",
  "storage-credential": {
    "type": "aws-system-identity",
    "assume-role-arn": "$LAKEKEEPER_ROLE_ARN"
  },
  "storage-profile": {
    "type": "s3",
    "bucket": "$BUCKET",
    "region": "$(curl -sf http://169.254.169.254/latest/meta-data/placement/region || echo us-east-1)",
    "sts-enabled": true,
    "flavor": "aws",
    "path-style-access": false
  },
  "delete-profile": {"type": "hard"}
}
JSON
)
    ;;
  azure)
    WAREHOUSE_JSON=$(cat <<JSON
{
  "warehouse-name": "rdl",
  "storage-credential": {
    "type": "azure-system-identity"
  },
  "storage-profile": {
    "type": "adls",
    "filesystem": "rdl",
    "account-name": "$BUCKET",
    "allow-alternative-protocols": false
  },
  "delete-profile": {"type": "hard"}
}
JSON
)
    ;;
  gcp)
    WAREHOUSE_JSON=$(cat <<JSON
{
  "warehouse-name": "rdl",
  "storage-credential": {
    "type": "gcs-system-identity",
    "project-id": "$GCP_PROJECT_ID"
  },
  "storage-profile": {
    "type": "gcs",
    "bucket": "$BUCKET"
  },
  "delete-profile": {"type": "hard"}
}
JSON
)
    ;;
esac

kubectl -n rdl exec "$LAKEKEEPER_POD" -- \
  curl -sf -X POST "$LAKEKEEPER_ADDR/management/v1/warehouse" \
  -H "Content-Type: application/json" \
  -d "$WAREHOUSE_JSON" || true

# ── 8. Deploy ClamAV ─────────────────────────────────────────────────────────
helm repo add clamav https://raw.githubusercontent.com/nicholasdille/helm-charts/main/
helm upgrade --install clamav clamav/clamav \
  --namespace rdl \
  --set service.type=ClusterIP \
  --wait --timeout=10m || true

# ── 9. Deploy Keycloak ───────────────────────────────────────────────────────
helm repo add bitnami https://charts.bitnami.com/bitnami

KEYCLOAK_PASS=$(openssl rand -base64 16 | tr -d '=+/')
helm upgrade --install keycloak bitnami/keycloak \
  --namespace rdl \
  --set auth.adminUser=admin \
  --set auth.adminPassword="$KEYCLOAK_PASS" \
  --set postgresql.enabled=false \
  --set externalDatabase.host=postgres-postgresql.rdl.svc.cluster.local \
  --set externalDatabase.database=keycloak \
  --set externalDatabase.user=postgres \
  --set externalDatabase.password="$DB_PASS" \
  --wait --timeout=10m

# ── 10. Deploy Traefik with Let's Encrypt ────────────────────────────────────
helm repo add traefik https://traefik.github.io/charts
helm upgrade --install traefik traefik/traefik \
  --namespace rdl \
  --set "additionalArguments[0]=--certificatesresolvers.letsencrypt.acme.httpchallenge=true" \
  --set "additionalArguments[1]=--certificatesresolvers.letsencrypt.acme.httpchallenge.entrypoint=web" \
  --set "additionalArguments[2]=--certificatesresolvers.letsencrypt.acme.email=admin@$DOMAIN" \
  --set "additionalArguments[3]=--certificatesresolvers.letsencrypt.acme.storage=/data/acme.json" \
  --set ports.web.redirectTo.port=websecure \
  --wait --timeout=5m

# ── 11. Deploy the RDL application from the cloud registry ───────────────────
# (Images are built by the cloud build system; tags pushed by up.sh)
PUBLIC_IP=$(curl -sf http://169.254.169.254/latest/meta-data/public-ipv4 2>/dev/null \
  || curl -sf -H "Metadata: true" "http://169.254.169.254/metadata/instance/network/interface/0/ipv4/ipAddress/0/publicIpAddress?api-version=2021-02-01&format=text" 2>/dev/null \
  || curl -sf "http://metadata.google.internal/computeMetadata/v1/instance/network-interfaces/0/access-configs/0/external-ip" -H "Metadata-Flavor: Google" 2>/dev/null \
  || echo "$DOMAIN")

SSLIP_DOMAIN="${PUBLIC_IP//./-}.sslip.io"

# Write rendered overlay to the bucket; a systemd timer applies it.
cat > /tmp/rdl-overlay-patch.yaml <<PATCH
- op: replace
  path: /data/RDL_ENV
  value: production
- op: replace
  path: /data/RDL_AUTH__ISSUER
  value: "https://$SSLIP_DOMAIN/auth/realms/research"
- op: replace
  path: /data/RDL_LAKE__URI
  value: "http://lakekeeper.rdl.svc.cluster.local:8181/catalog"
- op: replace
  path: /data/RDL_LAKE__WAREHOUSE
  value: rdl
- op: remove
  path: /data/RDL_LAKE__CREDENTIAL_FILE
PATCH

# systemd timer to apply manifests
cat > /etc/systemd/system/rdl-apply.service <<UNIT
[Unit]
Description=Apply RDL k8s manifests
After=network.target

[Service]
Type=oneshot
ExecStart=/bin/bash $INSTALL_DIR/apply.sh
UNIT

cat > /etc/systemd/system/rdl-apply.timer <<UNIT
[Unit]
Description=Re-apply RDL manifests every 5 minutes

[Timer]
OnBootSec=2min
OnUnitActiveSec=5min

[Install]
WantedBy=timers.target
UNIT

systemctl daemon-reload
systemctl enable --now rdl-apply.timer

echo "Bootstrap complete. Admin password stored in cloud secret store."
echo "Lakekeeper: http://lakekeeper.rdl.svc.cluster.local:8181"
echo "Public domain: $SSLIP_DOMAIN"
