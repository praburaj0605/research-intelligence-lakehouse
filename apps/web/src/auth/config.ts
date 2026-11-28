// Auth mode selection. OIDC when an authority and client id are configured at
// build time; otherwise the development token form (dev/test only, ID-004).
export interface OidcConfig {
  authority: string;
  clientId: string;
  scope: string;
  /** EN-5.2: email domain → the broker's identity provider alias (`kc_idp_hint`). */
  idpDomains: Record<string, string>;
}

const NAME = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+$/;
const ALIAS = /^[A-Za-z0-9._-]{1,64}$/;

/** `uni.edu=uni-saml,other.org=entra` → { "uni.edu": "uni-saml", … }; malformed entries are ignored. */
export function parseIdpDomains(raw: string | undefined): Record<string, string> {
  const out: Record<string, string> = {};
  for (const entry of (raw ?? "").split(",")) {
    const [domain, alias] = entry.split("=").map((s) => s.trim());
    const d = domain?.toLowerCase();
    if (d && alias && NAME.test(d) && ALIAS.test(alias)) out[d] = alias;
  }
  return out;
}

/** The provider for an email: its domain, or the nearest parent domain listed (`cs.uni.edu` → `uni.edu`). */
export function idpFor(email: string, domains: Record<string, string>): string | undefined {
  const at = email.lastIndexOf("@");
  if (at < 1) return undefined;
  const labels = email.slice(at + 1).trim().toLowerCase().split(".");
  for (let i = 0; i < labels.length - 1; i++) {
    const alias = domains[labels.slice(i).join(".")];
    if (alias) return alias;
  }
  return undefined;
}

export type AuthConfig = { mode: "oidc"; oidc: OidcConfig } | { mode: "dev" };

export function authConfigFrom(env: Record<string, string | undefined>): AuthConfig {
  const authority = env.VITE_OIDC_AUTHORITY?.trim();
  const clientId = env.VITE_OIDC_CLIENT_ID?.trim();
  if (authority && clientId) {
    return {
      mode: "oidc",
      oidc: { authority, clientId, scope: env.VITE_OIDC_SCOPE?.trim() || "openid profile email", idpDomains: parseIdpDomains(env.VITE_OIDC_IDP_DOMAINS) },
    };
  }
  return { mode: "dev" };
}

export const CALLBACK_PATH = "/auth/callback";
