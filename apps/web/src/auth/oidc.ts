import { UserManager, WebStorageStateStore } from "oidc-client-ts";
import { CALLBACK_PATH, type OidcConfig } from "./config";

/** The slice of oidc-client-ts the app uses, so tests can supply a fake. */
export interface SessionManager {
  getUser(): Promise<{ access_token: string; expired?: boolean; profile?: { email?: string; name?: string } } | null>;
  signinRedirect(): Promise<void>;
  signinRedirectCallback(): Promise<{ access_token: string } | unknown>;
  signoutRedirect(): Promise<void>;
}

/** Authorization-code flow with PKCE (oidc-client-ts default). Tokens are kept
 *  in sessionStorage: cleared when the tab closes, never in localStorage. */
export function createSessionManager(cfg: OidcConfig): SessionManager {
  return new UserManager({
    authority: cfg.authority,
    client_id: cfg.clientId,
    redirect_uri: `${window.location.origin}${CALLBACK_PATH}`,
    post_logout_redirect_uri: window.location.origin,
    response_type: "code",
    scope: cfg.scope,
    automaticSilentRenew: true,
    userStore: new WebStorageStateStore({ store: window.sessionStorage }),
  });
}
