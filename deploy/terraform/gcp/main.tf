terraform {
  required_version = ">= 1.6"
  required_providers {
    google = {
      source  = "hashicorp/google"
      version = "~> 5.0"
    }
    google-beta = {
      source  = "hashicorp/google-beta"
      version = "~> 5.0"
    }
  }
}

provider "google" {
  project = var.project_id
  region  = var.region
}

provider "google-beta" {
  project = var.project_id
  region  = var.region
}

locals {
  name   = "${var.project_name}-${var.environment}"
  labels = {
    project     = var.project_name
    environment = var.environment
    managed_by  = "terraform"
  }
}

# ── Enable required APIs ──────────────────────────────────────────────────────

resource "google_project_service" "apis" {
  for_each = toset([
    "compute.googleapis.com",
    "storage.googleapis.com",
    "secretmanager.googleapis.com",
    "artifactregistry.googleapis.com",
    "cloudbuild.googleapis.com",
    "cloudkms.googleapis.com",
    "billingbudgets.googleapis.com",
    "iam.googleapis.com",
  ])
  service            = each.key
  disable_on_destroy = false
}

# ── Networking ────────────────────────────────────────────────────────────────

resource "google_compute_network" "this" {
  name                    = "${local.name}-vpc"
  auto_create_subnetworks = false
  depends_on              = [google_project_service.apis]
}

resource "google_compute_subnetwork" "public" {
  name          = "${local.name}-subnet"
  region        = var.region
  network       = google_compute_network.this.id
  ip_cidr_range = "10.0.1.0/24"
}

resource "google_compute_firewall" "allow_https" {
  name    = "${local.name}-allow-https"
  network = google_compute_network.this.name
  allow {
    protocol = "tcp"
    ports    = ["80", "443"]
  }
  source_ranges = ["0.0.0.0/0"]
  target_tags   = ["rdl-vm"]
}

resource "google_compute_firewall" "allow_ssh" {
  count   = var.ssh_public_key != "" ? 1 : 0
  name    = "${local.name}-allow-ssh"
  network = google_compute_network.this.name
  allow {
    protocol = "tcp"
    ports    = ["22"]
  }
  source_ranges = ["0.0.0.0/0"]
  target_tags   = ["rdl-vm"]
}

# ── KMS key ring and key ──────────────────────────────────────────────────────

resource "google_kms_key_ring" "this" {
  name       = "${local.name}-keyring"
  location   = var.region
  depends_on = [google_project_service.apis]
}

resource "google_kms_crypto_key" "data" {
  name            = "${local.name}-data-key"
  key_ring        = google_kms_key_ring.this.id
  rotation_period = "7776000s" # 90 days
  purpose         = "ENCRYPT_DECRYPT"
}

# ── GCS bucket ────────────────────────────────────────────────────────────────

resource "google_storage_bucket" "data" {
  name          = "${local.name}-data-${var.project_id}"
  location      = var.region
  force_destroy = false
  labels        = local.labels

  versioning { enabled = true }

  uniform_bucket_level_access = true

  encryption {
    default_kms_key_name = google_kms_crypto_key.data.id
  }

  depends_on = [google_project_service.apis]
}

# ── Artifact Registry ─────────────────────────────────────────────────────────

resource "google_artifact_registry_repository" "this" {
  location      = var.region
  repository_id = local.name
  format        = "DOCKER"
  labels        = local.labels
  depends_on    = [google_project_service.apis]
}

# ── VM service account ────────────────────────────────────────────────────────

resource "google_service_account" "vm" {
  account_id   = "${local.name}-vm"
  display_name = "${local.name} VM service account"
}

resource "google_storage_bucket_iam_member" "vm_storage" {
  bucket = google_storage_bucket.data.name
  role   = "roles/storage.objectAdmin"
  member = "serviceAccount:${google_service_account.vm.email}"
}

resource "google_artifact_registry_repository_iam_member" "vm_registry" {
  repository = google_artifact_registry_repository.this.name
  location   = var.region
  role       = "roles/artifactregistry.writer"
  member     = "serviceAccount:${google_service_account.vm.email}"
}

resource "google_project_iam_member" "vm_secretmanager" {
  project = var.project_id
  role    = "roles/secretmanager.admin"
  member  = "serviceAccount:${google_service_account.vm.email}"
}

resource "google_project_iam_member" "vm_cloudbuild" {
  project = var.project_id
  role    = "roles/cloudbuild.builds.editor"
  member  = "serviceAccount:${google_service_account.vm.email}"
}

# ── Secret Manager ────────────────────────────────────────────────────────────

resource "google_secret_manager_secret" "admin" {
  secret_id = "${local.name}-admin"
  labels    = local.labels
  replication {
    auto {}
  }
  depends_on = [google_project_service.apis]
}

resource "google_secret_manager_secret" "db" {
  secret_id = "${local.name}-db"
  labels    = local.labels
  replication {
    auto {}
  }
  depends_on = [google_project_service.apis]
}

# ── VM instance ───────────────────────────────────────────────────────────────

resource "google_compute_address" "vm" {
  name   = "${local.name}-ip"
  region = var.region
}

resource "google_compute_instance" "vm" {
  name         = "${local.name}-vm"
  machine_type = var.machine_type
  zone         = var.zone
  tags         = ["rdl-vm"]
  labels       = local.labels

  boot_disk {
    initialize_params {
      image = "ubuntu-os-cloud/ubuntu-2404-lts-amd64"
      size  = var.disk_size_gb
      type  = "pd-ssd"
    }
  }

  network_interface {
    subnetwork = google_compute_subnetwork.public.id
    access_config {
      nat_ip = google_compute_address.vm.address
    }
  }

  service_account {
    email  = google_service_account.vm.email
    scopes = ["cloud-platform"]
  }

  metadata = merge(
    var.ssh_public_key != "" ? { "ssh-keys" = "ubuntu:${var.ssh_public_key}" } : {},
    {
      user-data = templatefile("${path.module}/../cloud-init.sh", {
        CLOUD                 = "gcp"
        DOMAIN                = ""
        REGISTRY              = "${var.region}-docker.pkg.dev/${var.project_id}/${local.name}"
        BUCKET                = google_storage_bucket.data.name
        SECRET_STORE          = local.name
        LAKEKEEPER_ROLE_ARN   = ""
        AZURE_TENANT_ID       = ""
        AZURE_SUBSCRIPTION_ID = ""
        GCP_PROJECT_ID        = var.project_id
      })
    }
  )

  # Allow pods to reach the GCP metadata service (hop limit not applicable; GCP uses header auth)
  metadata_startup_script = null

  shielded_instance_config {
    enable_secure_boot          = true
    enable_vtpm                 = true
    enable_integrity_monitoring = true
  }

  lifecycle { ignore_changes = [metadata["user-data"]] }
}

# ── Budget alert ──────────────────────────────────────────────────────────────

resource "google_billing_budget" "monthly" {
  provider        = google-beta
  billing_account = var.billing_account_id
  display_name    = "${local.name}-monthly"

  budget_filter {
    projects = ["projects/${var.project_id}"]
  }

  amount {
    specified_amount {
      currency_code = "USD"
      units         = tostring(var.monthly_budget)
    }
  }

  threshold_rules {
    threshold_percent = 0.8
    spend_basis       = "FORECASTED_SPEND"
  }

  threshold_rules {
    threshold_percent = 1.0
    spend_basis       = "CURRENT_SPEND"
  }

  all_updates_rule {
    monitored_resource_types       = []
    pubsub_topic                   = null
    schema_version                 = "1.0"
    disable_default_iam_recipients = false
  }

  depends_on = [google_project_service.apis]
}
