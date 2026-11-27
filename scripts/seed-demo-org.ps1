# Creates the "Demo University" organisation on the LOCAL stack (TD-050):
#   alice = Admin, bob = Researcher (joins on his first sign-in), mallory = Read only (invited;
#   his test account has an unverified email, so he cannot join until it is verified).
# Signs in as alice through the local Keycloak with the test realm's password, then calls the API.
# Usage (PowerShell, from the repository root, with the local stack running):
#   powershell -ExecutionPolicy Bypass -File scripts/seed-demo-org.ps1
param([string]$Name = "Demo University")
$ErrorActionPreference = 'Stop'

function Get-Token([string]$user, [string]$password) {
  $jar = Join-Path $env:TEMP "rdl-seed-$user.txt"
  $bytes = New-Object byte[] 32; (New-Object System.Security.Cryptography.RNGCryptoServiceProvider).GetBytes($bytes)
  $verifier = [Convert]::ToBase64String($bytes).TrimEnd('=').Replace('+','-').Replace('/','_')
  $sha = [System.Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::ASCII.GetBytes($verifier))
  $challenge = [Convert]::ToBase64String($sha).TrimEnd('=').Replace('+','-').Replace('/','_')
  $redirect = 'http://localhost:8081/auth/callback'
  $auth = "http://localhost:8180/realms/rdl/protocol/openid-connect/auth?client_id=rdl-web&response_type=code&scope=openid%20email%20profile&redirect_uri=$([uri]::EscapeDataString($redirect))&code_challenge=$challenge&code_challenge_method=S256&state=seed"
  $page = curl.exe -s -c $jar -b $jar $auth | Out-String
  $action = [regex]::Match($page, 'action="([^"]+)"').Groups[1].Value.Replace('&amp;','&')
  if (-not $action) { throw "Keycloak login page not found; is the stack running?" }
  $hdr = curl.exe -s -i -c $jar -b $jar --data-urlencode "username=$user" --data-urlencode "password=$password" --data-urlencode 'credentialId=' $action | Out-String
  $code = [regex]::Match($hdr, '(?im)^Location:\s*\S*[?&]code=([^&\s]+)').Groups[1].Value
  if (-not $code) { throw "Sign-in as $user failed" }
  $tok = curl.exe -s -d grant_type=authorization_code -d client_id=rdl-web -d "code=$code" --data-urlencode "redirect_uri=$redirect" -d "code_verifier=$verifier" http://localhost:8180/realms/rdl/protocol/openid-connect/token | ConvertFrom-Json
  if (-not $tok.access_token) { throw "Token exchange for $user failed" }
  return $tok.access_token
}

function Call([string]$token, [string]$method, [string]$path, $body) {
  $cargs = @('-s', '-X', $method, '-H', "Authorization: Bearer $token", '-H', 'content-type: application/json', '-w', "`n%{http_code}")
  if ($null -ne $body) { $file = Join-Path $env:TEMP 'rdl-seed-body.json'; ($body | ConvertTo-Json -Compress) | Set-Content -Encoding ascii $file; $cargs += @('--data-binary', "@$file") }
  $out = (curl.exe @cargs "http://localhost:8081/api$path") -join "`n"
  $code = [int]($out.Substring($out.LastIndexOf("`n") + 1))
  $text = $out.Substring(0, [Math]::Max(0, $out.LastIndexOf("`n")))
  if ($code -ge 400) { throw "$method $path -> $code $text" }
  if ($text) { return $text | ConvertFrom-Json }
}

$alice = Get-Token 'alice' 'alice-test-password'
$me = Call $alice GET '/v1/me' $null
$org = $me.tenants | Where-Object { $_.kind -eq 'organization' -and $_.name -eq $Name } | Select-Object -First 1
if ($org) { "Organisation '$Name' already exists; reusing it." } else { $org = Call $alice POST '/v1/tenants' @{ name = $Name }; "Created '$Name'." }
Call $alice POST "/v1/tenants/$($org.id)/members" @{ email = 'bob@uni.example'; role = 'researcher' } | Out-Null
Call $alice POST "/v1/tenants/$($org.id)/members" @{ email = 'mallory@uni.example'; role = 'read_only' } | Out-Null
"Invited bob (Researcher) and mallory (Read only)."
$bob = Get-Token 'bob' 'bob-test-password'
Call $bob GET '/v1/me' $null | Out-Null   # signing in accepts bob's invitation
$list = Call $alice GET "/v1/tenants/$($org.id)/members" $null
"Members:";   $list.members     | ForEach-Object { "  $($_.email)  $($_.role)" }
"Pending:";   $list.invitations | ForEach-Object { "  $($_.email)  $($_.role)  (needs a verified email to join)" }
