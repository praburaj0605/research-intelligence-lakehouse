#!/bin/sh
# Writes the runtime configuration and the server block, then starts nginx.
#   RDL_API_UPSTREAM      host:port of the API (default api:8080); /api/* is proxied there
#   RDL_OIDC_AUTHORITY    OIDC issuer URL (empty = development sign-in, refused by a production API)
#   RDL_OIDC_CLIENT_ID    public client id
#   RDL_OIDC_SCOPE        optional scopes
#   RDL_OIDC_IDP_DOMAINS  optional `uni.edu=uni-saml,other.org=entra`: email domain → the
#                         broker's identity provider alias (EN-5.2, TD-055)
#   RDL_MAX_UPLOAD_BYTES  largest request body proxied to the API (default 100m per part)
set -eu
mkdir -p /tmp/rdl
upstream="${RDL_API_UPSTREAM:-api:8080}"
case "$upstream" in *[!A-Za-z0-9.:_-]*) echo "invalid RDL_API_UPSTREAM" >&2; exit 1;; esac
body="${RDL_MAX_UPLOAD_BYTES:-100m}"
case "$body" in *[!0-9kmgKMG]*) echo "invalid RDL_MAX_UPLOAD_BYTES" >&2; exit 1;; esac

# JSON string escaping for the values (backslash and double quote; no control characters allowed).
json() { printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }
for v in "${RDL_OIDC_AUTHORITY:-}" "${RDL_OIDC_CLIENT_ID:-}" "${RDL_OIDC_SCOPE:-}"; do
  case "$v" in *[[:cntrl:]]*) echo "control characters in OIDC settings" >&2; exit 1;; esac
done
case "${RDL_OIDC_IDP_DOMAINS:-}" in *[!A-Za-z0-9.,=_\ -]*) echo "invalid RDL_OIDC_IDP_DOMAINS (domain=alias,...)" >&2; exit 1;; esac
cat > /tmp/rdl/config.js <<JS
window.__RDL_CONFIG__ = {
  "VITE_API_BASE": "/api",
  "VITE_OIDC_AUTHORITY": "$(json "${RDL_OIDC_AUTHORITY:-}")",
  "VITE_OIDC_CLIENT_ID": "$(json "${RDL_OIDC_CLIENT_ID:-}")",
  "VITE_OIDC_SCOPE": "$(json "${RDL_OIDC_SCOPE:-}")",
  "VITE_OIDC_IDP_DOMAINS": "$(json "${RDL_OIDC_IDP_DOMAINS:-}")"
};
JS

# The browser talks to this origin and, for sign-in, to the identity provider.
idp=""
if [ -n "${RDL_OIDC_AUTHORITY:-}" ]; then
  # https anywhere; plain http only for an identity provider on this machine (local development).
  idp=$(printf '%s' "$RDL_OIDC_AUTHORITY" | sed -n -e 's#^\(https://[A-Za-z0-9.:-]*\).*#\1#p' \
    -e 's#^\(http://\(localhost\|127\.0\.0\.1\)\(:[0-9]\{1,5\}\)\{0,1\}\)\(/.*\)\{0,1\}$#\1#p')
  [ -n "$idp" ] || { echo "RDL_OIDC_AUTHORITY must be an https URL (or http://localhost for local development)" >&2; exit 1; }
fi
csp="default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' $idp; frame-src 'self' $idp; frame-ancestors 'none'; base-uri 'none'; form-action 'self' $idp; object-src 'none'"

cat > /tmp/rdl/server.conf <<CONF
server {
    listen 8080;
    root /usr/share/nginx/html;
    add_header Content-Security-Policy "$csp" always;
    add_header X-Content-Type-Options nosniff always;
    add_header Referrer-Policy no-referrer always;
    add_header Permissions-Policy "camera=(), microphone=(), geolocation=()" always;
    add_header Cross-Origin-Opener-Policy same-origin always;

    location = /healthz { access_log off; return 200 "ok\n"; }
    location = /config.js { alias /tmp/rdl/config.js; add_header Cache-Control "no-store" always; add_header Content-Security-Policy "$csp" always; add_header X-Content-Type-Options nosniff always; }
    location /assets/ { add_header Cache-Control "public, max-age=31536000, immutable" always; add_header X-Content-Type-Options nosniff always; try_files \$uri =404; }
    location /api/ {
        client_max_body_size $body;
        proxy_pass http://$upstream/;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Request-Id \$request_id;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_read_timeout 300s;
        proxy_buffering off;
    }
    location / { try_files \$uri /index.html; add_header Cache-Control "no-cache" always; add_header Content-Security-Policy "$csp" always; add_header X-Content-Type-Options nosniff always; }
}
CONF
exec nginx -g 'daemon off;'
