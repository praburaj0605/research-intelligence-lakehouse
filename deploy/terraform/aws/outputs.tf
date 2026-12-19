# AWS deployment outputs

output "public_ip" {
  description = "Elastic IP of the VM"
  value       = aws_eip.vm.public_ip
}

output "sslip_domain" {
  description = "Auto-generated sslip.io HTTPS domain (no DNS registration required)"
  value       = "${replace(aws_eip.vm.public_ip, ".", "-")}.sslip.io"
}

output "s3_bucket" {
  description = "S3 bucket name for lake data"
  value       = aws_s3_bucket.data.bucket
}

output "ecr_repository" {
  description = "ECR repository URL for container images"
  value       = aws_ecr_repository.app.repository_url
}

output "codebuild_project" {
  description = "CodeBuild project name for image builds"
  value       = aws_codebuild_project.images.name
}

output "admin_secret_arn" {
  description = "Secrets Manager ARN holding the generated admin password (written at first boot)"
  value       = aws_secretsmanager_secret.admin.arn
}

output "lakekeeper_role_arn" {
  description = "IAM role ARN that Lakekeeper assumes to access S3"
  value       = aws_iam_role.lakekeeper.arn
}

output "kms_key_arn" {
  description = "KMS key ARN used for S3 and EBS encryption"
  value       = aws_kms_key.data.arn
}
