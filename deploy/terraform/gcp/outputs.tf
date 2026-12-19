# GCP deployment outputs

output "public_ip" {
  description = "Static external IP of the VM"
  value       = google_compute_address.vm.address
}

output "sslip_domain" {
  description = "Auto-generated sslip.io HTTPS domain (no DNS registration required)"
  value       = "${replace(google_compute_address.vm.address, ".", "-")}.sslip.io"
}

output "gcs_bucket" {
  description = "GCS bucket name for lake data"
  value       = google_storage_bucket.data.name
}

output "artifact_registry" {
  description = "Artifact Registry path for container images"
  value       = "${var.region}-docker.pkg.dev/${var.project_id}/${local.name}"
}

output "admin_secret_id" {
  description = "Secret Manager secret ID for the generated admin password"
  value       = google_secret_manager_secret.admin.secret_id
}

output "vm_service_account" {
  description = "VM service account email"
  value       = google_service_account.vm.email
}
