# Azure deployment outputs

output "public_ip" {
  description = "Public IP address of the VM"
  value       = azurerm_public_ip.vm.ip_address
}

output "sslip_domain" {
  description = "Auto-generated sslip.io HTTPS domain (no DNS registration required)"
  value       = "${replace(azurerm_public_ip.vm.ip_address, ".", "-")}.sslip.io"
}

output "storage_account_name" {
  description = "Azure Storage account name (ADLS Gen2)"
  value       = azurerm_storage_account.data.name
}

output "acr_login_server" {
  description = "ACR login server for container images"
  value       = azurerm_container_registry.this.login_server
}

output "key_vault_name" {
  description = "Key Vault name holding generated admin credentials"
  value       = azurerm_key_vault.this.name
}

output "vm_identity_client_id" {
  description = "Client ID of the VM's user-assigned managed identity"
  value       = azurerm_user_assigned_identity.vm.client_id
}

output "resource_group_name" {
  description = "Azure Resource Group containing all resources"
  value       = azurerm_resource_group.this.name
}
