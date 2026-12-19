# Azure deployment variables — Research Intelligence Lakehouse (small size, EN-3.4)

variable "location" {
  description = "Azure region (location) to deploy into"
  type        = string
  default     = "eastus"
}

variable "vm_size" {
  description = "Azure VM size for the k3s node"
  type        = string
  default     = "Standard_B2ms" # 2 vCPU, 8 GiB — minimum to run the full stack
}

variable "disk_size_gb" {
  description = "OS disk size in GiB"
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

variable "project_name" {
  description = "Short project identifier used in resource names and tags"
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
