# AWS deployment variables — Research Intelligence Lakehouse (small size, EN-3.4)

variable "aws_region" {
  description = "AWS region to deploy into"
  type        = string
  default     = "us-east-1"
}

variable "instance_type" {
  description = "EC2 instance type for the k3s node"
  type        = string
  default     = "t3.large" # 2 vCPU, 8 GB — minimum to run the full stack
}

variable "disk_size_gb" {
  description = "Root EBS volume size in GiB"
  type        = number
  default     = 50
}

variable "monthly_budget" {
  description = "Monthly spend limit in USD; a 100% alert is sent to alert_email"
  type        = number
  default     = 60 # t3.large (~$60/mo) + S3/KMS/ECR within free-tier credits
}

variable "alert_email" {
  description = "Email address to receive budget alerts"
  type        = string
}

variable "project_name" {
  description = "Short project identifier used in resource names"
  type        = string
  default     = "rdl"
}

variable "environment" {
  description = "Deployment environment tag (small | staging | production)"
  type        = string
  default     = "small"
}

variable "ssh_public_key" {
  description = "SSH public key to install on the VM (optional; leave empty to skip)"
  type        = string
  default     = ""
  sensitive   = true
}
