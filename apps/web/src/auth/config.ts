// Auth mode selection. OIDC when an authority and client id are configured at
// build time; otherwise the development token form (dev/test only, ID-004).
export interface OidcConfig {
  authority: string;
  clientId: string;
  scope: string;
}

export type AuthConfig = { mode: "oidc"; oidc: OidcConfig } | { mode: "dev" };

export function authConfigFrom(env: Record<string, string | undefined>): AuthConfig {
  const authority = env.VITE_OIDC_AUTHORITY?.trim();
  const clientId = env.VITE_OIDC_CLIENT_ID?.trim();
  if (authority && clientId) {
    return { mode: "oidc", oidc: { authority, clientId, scope: env.VITE_OIDC_SCOPE?.trim() || "openid profile email" } };
  }
  return { mode: "dev" };
}

export const CALLBACK_PATH = "/auth/callback";
