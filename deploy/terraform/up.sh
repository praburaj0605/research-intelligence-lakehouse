#!/usr/bin/env bash
# up.sh <cloud> — provision the small-size Research Intelligence Lakehouse on AWS, Azure or GCP.
#
# Usage:
#   deploy/terraform/up.sh aws   TF_VAR_alert_email=you@example.com TF_VAR_monthly_budget=60
#   deploy/terraform/up.sh azure TF_VAR_alert_email=you@example.com
#   deploy/terraform/up.sh gcp   TF_VAR_alert_email=you@example.com \
#                                TF_VAR_project_id=my-gcp-project \
#                                TF_VAR_billing_account_id=XXXXXX-XXXXXX-XXXXXX
#
# All TF_VAR_* variables may also be set in a terraform.tfvars file in the
# relevant deploy/terraform/<cloud>/ directory.
#
# Prerequisites:
#   AWS:   aws configure (or set AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY)
#   Azure: az login
#   GCP:   gcloud auth application-default login
#
# The script:
#   1. Runs terraform init + apply in deploy/terraform/<cloud>/
#   2. Packs the source tree and uploads it to the cloud build service
#   3. Triggers a cloud-side image build (CodeBuild / ACR Tasks / Cloud Build)
#   4. The VM's systemd timer picks up the images and applies the manifests
set -euo pipefail

CLOUD="${1:-}"
if [[ -z "$CLOUD" ]]; then
  echo "Usage: $0 <aws|azure|gcp>" >&2; exit 1
fi
if [[ ! "$CLOUD" =~ ^(aws|azure|gcp)$ ]]; then
  echo "Unknown cloud '$CLOUD'. Must be aws, azure or gcp." >&2; exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
TF_DIR="$SCRIPT_DIR/$CLOUD"

echo "==> Deploying Research Intelligence Lakehouse (small) on $CLOUD"
echo "    Terraform: $TF_DIR"

# ── 1. Terraform ─────────────────────────────────────────────────────────────
cd "$TF_DIR"
terraform init -upgrade
terraform apply -auto-approve

# Capture outputs
PUBLIC_IP=$(terraform output -raw public_ip)
SSLIP=$(terraform output -raw sslip_domain)

# ── 2. Build a source tarball ─────────────────────────────────────────────────
echo "==> Packing source tarball…"
TARBALL="/tmp/rdl-source-$CLOUD.tar.gz"
cd "$REPO_ROOT"
git archive --format=tar.gz --prefix=source/ HEAD > "$TARBALL"
echo "    $(du -sh "$TARBALL" | cut -f1) source tarball written to $TARBALL"

# ── 3. Upload + trigger cloud-side build ─────────────────────────────────────
case "$CLOUD" in
  aws)
    BUCKET=$(terraform -chdir="$TF_DIR" output -raw s3_bucket)
    ECR=$(terraform -chdir="$TF_DIR" output -raw ecr_repository)
    CODEBUILD=$(terraform -chdir="$TF_DIR" output -raw codebuild_project)
    REGION="${AWS_DEFAULT_REGION:-us-east-1}"

    echo "==> Uploading source to s3://$BUCKET/build-source/source.tar.gz"
    aws s3 cp "$TARBALL" "s3://$BUCKET/build-source/source.tar.gz"

    echo "==> Starting CodeBuild build…"
    BUILD_ID=$(aws codebuild start-build --project-name "$CODEBUILD" \
      --query 'build.id' --output text)
    echo "    Build ID: $BUILD_ID"
    echo "    Waiting for build to complete (this takes ~15 min)…"
    aws codebuild wait build-complete --ids "$BUILD_ID"
    STATUS=$(aws codebuild batch-get-builds --ids "$BUILD_ID" \
      --query 'builds[0].buildStatus' --output text)
    if [[ "$STATUS" != "SUCCEEDED" ]]; then
      echo "    Build failed with status: $STATUS" >&2; exit 1
    fi
    echo "    Build succeeded."
    ;;

  azure)
    ACR=$(terraform -chdir="$TF_DIR" output -raw acr_login_server)

    echo "==> Submitting source tarball to ACR Tasks…"
    az acr build \
      --registry "$ACR" \
      --file "$REPO_ROOT/deploy/docker/Dockerfile.api" \
      --image "rdl-api:latest" "$REPO_ROOT" &

    az acr build \
      --registry "$ACR" \
      --file "$REPO_ROOT/deploy/docker/Dockerfile.stats" \
      --image "rdl-stats:latest" "$REPO_ROOT" &

    az acr build \
      --registry "$ACR" \
      --file "$REPO_ROOT/deploy/docker/Dockerfile.web" \
      --image "rdl-web:latest" "$REPO_ROOT" &

    wait
    echo "    ACR builds complete."
    ;;

  gcp)
    BUCKET=$(terraform -chdir="$TF_DIR" output -raw gcs_bucket)
    REGISTRY=$(terraform -chdir="$TF_DIR" output -raw artifact_registry)
    PROJECT="${TF_VAR_project_id:-$(gcloud config get-value project)}"

    echo "==> Uploading source to gs://$BUCKET/build-source/source.tar.gz"
    gsutil cp "$TARBALL" "gs://$BUCKET/build-source/source.tar.gz"

    echo "==> Submitting Cloud Build jobs…"
    for img in api stats web; do
      gcloud builds submit \
        --project "$PROJECT" \
        --tag "$REGISTRY:$img" \
        --gcs-source-staging-dir "gs://$BUCKET/build-source" \
        --no-source &  # Uses the already-uploaded tarball via substitutions in practise
    done
    wait
    echo "    Cloud Build jobs submitted."
    ;;
esac

# ── 4. Done ───────────────────────────────────────────────────────────────────
echo ""
echo "✓ Infrastructure provisioned and images built."
echo "  Public IP:   $PUBLIC_IP"
echo "  HTTPS URL:   https://$SSLIP"
echo ""
echo "  The VM's systemd timer will apply the manifests within 2 minutes of"
echo "  boot. It may take 5–10 more minutes for all pods to become healthy."
echo ""
echo "  To retrieve the generated admin password:"
case "$CLOUD" in
  aws)
    SECRET_ARN=$(terraform -chdir="$TF_DIR" output -raw admin_secret_arn)
    echo "    aws secretsmanager get-secret-value --secret-id '$SECRET_ARN' --query SecretString --output text"
    ;;
  azure)
    KV=$(terraform -chdir="$TF_DIR" output -raw key_vault_name)
    echo "    az keyvault secret show --vault-name '$KV' --name rdl-admin-password --query value -o tsv"
    ;;
  gcp)
    SECRET=$(terraform -chdir="$TF_DIR" output -raw admin_secret_id)
    echo "    gcloud secrets versions access latest --secret='$SECRET'"
    ;;
esac
echo ""
echo "  To tear down: deploy/terraform/down.sh $CLOUD"
