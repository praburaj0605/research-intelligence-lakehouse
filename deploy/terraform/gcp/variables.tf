# GCP deployment variables — Research Intelligence Lakehouse (small size, EN-3.4)

variable "project_id" {
  description = "GCP project ID to deploy into"
  type        = string
}

variable "region" {
  description = "GCP region"
  type        = string
  default     = "us-central1"
}

variable "zone" {
  description = "GCP zone"
  type        = string
  default     = "us-central1-a"
}

variable "machine_type" {
  description = "Compute Engine machine type for the k3s node"
  type        = string
  default     = "e2-standard-2" # 2 vCPU, 8 GB — minimum to run the full stack
}

variable "disk_size_gb" {
  description = "Boot disk size in GiB"
  type        = number
  default     = 50
}

variable "monthly_budget" {
  description = "Monthly spend limit in USD; a 100% alert is sent to alert_email"
  type        = number
  default     = 60
}

variable "alert_email" {
  description = "Email address to receive budget alerts"
  type        = string
}

variable "billing_account_id" {
  description = "GCP billing account ID (format: XXXXXX-XXXXXX-XXXXXX) for budget alerts"
  type        = string
}

variable "project_name" {
  description = "Short project identifier used in resource names"
  type        = string
  default     = "rdl"
}

variable "environment" {
  description = "Deployment environment tag"
  type        = string
  default     = "small"
}

variable "ssh_public_key" {
  description = "SSH public key to install on the VM (optional; leave empty to skip)"
  type        = string
  default     = ""
  sensitive   = true
}
