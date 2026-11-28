import { CALLBACK_PATH, type OidcConfig } from "./config";

/** The slice of oidc-client-ts the app uses, so tests can supply a fake. */
export interface SessionManager {
  getUser(): Promise<{ access_token: string; expired?: boolean; profile?: { email?: string; name?: string } } | null>;
  /** `idpHint` picks the broker's identity provider (Keycloak `kc_idp_hint`); `loginHint` prefills the username. */
  signinRedirect(hints?: { idpHint?: string; loginHint?: string }): Promise<void>;
  signinRedirectCallback(): Promise<{ access_token: string } | unknown>;
  signoutRedirect(): Promise<void>;
}

/** Authorization-code flow with PKCE (oidc-client-ts default). Tokens are kept
 *  in sessionStorage: cleared when the tab closes, never in localStorage.
 *  The library is loaded on first use, so it is not in the main bundle and
 *  never loads at all in dev-token mode (KI-014). */
export function createSessionManager(cfg: OidcConfig): SessionManager {
  let real: Promise<import("oidc-client-ts").UserManager> | null = null;
  const load = () =>
    (real ??= import("oidc-client-ts").then(
      ({ UserManager, WebStorageStateStore }) =>
        new UserManager({
          authority: cfg.authority,
          client_id: cfg.clientId,
          redirect_uri: `${window.location.origin}${CALLBACK_PATH}`,
          post_logout_redirect_uri: window.location.origin,
          response_type: "code",
          scope: cfg.scope,
          automaticSilentRenew: true,
          userStore: new WebStorageStateStore({ store: window.sessionStorage }),
        }),
    ));
  return {
    getUser: async () => (await load()).getUser(),
    signinRedirect: async (hints) =>
      (await load()).signinRedirect({
        login_hint: hints?.loginHint,
        extraQueryParams: hints?.idpHint ? { kc_idp_hint: hints.idpHint } : undefined,
      }),
    signinRedirectCallback: async () => (await load()).signinRedirectCallback(),
    signoutRedirect: async () => (await load()).signoutRedirect(),
  };
}
