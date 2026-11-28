import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { Alert, Button, Loading, TextField } from "../design-system/components";
import { CALLBACK_PATH, idpFor } from "./config";
import type { SessionManager } from "./oidc";

export interface Session {
  token: string;
  signOut: () => void;
}

type State = { kind: "loading" } | { kind: "signed-out" } | { kind: "signed-in"; token: string } | { kind: "error"; message: string };

/** OIDC sign-in: handles the redirect callback, restores an existing session,
 *  or offers a sign-in button. */
export function OidcGate({
  manager,
  idpDomains = {},
  children,
}: {
  manager: SessionManager;
  /** EN-5.2: when set, people enter their email and go to their organisation's sign-in. */
  idpDomains?: Record<string, string>;
  children: (s: Session) => ReactNode;
}) {
  const [state, setState] = useState<State>({ kind: "loading" });
  const [email, setEmail] = useState("");
  const routed = Object.keys(idpDomains).length > 0;
  function continueWithEmail(e: FormEvent) {
    e.preventDefault();
    const loginHint = email.trim();
    void manager.signinRedirect({ idpHint: idpFor(loginHint, idpDomains), loginHint });
  }

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        if (window.location.pathname === CALLBACK_PATH) {
          await manager.signinRedirectCallback();
          window.history.replaceState(null, "", "/");
        }
        const user = await manager.getUser();
        if (cancelled) return;
        setState(user && !user.expired ? { kind: "signed-in", token: user.access_token } : { kind: "signed-out" });
      } catch {
        if (!cancelled) setState({ kind: "error", message: "Sign-in did not complete. Try again." });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [manager]);

  switch (state.kind) {
    case "loading":
      return (
        <main className="signin">
          <Loading label="Checking your session…" />
        </main>
      );
    case "signed-in":
      return <>{children({ token: state.token, signOut: () => void manager.signoutRedirect() })}</>;
    case "error":
    case "signed-out":
      return (
        <main className="signin">
          <div className="card stack">
            <h1>Research Intelligence Lakehouse</h1>
            <p className="muted">Sign in with your institution account to continue.</p>
            {state.kind === "error" && <Alert>{state.message}</Alert>}
            {routed ? (
              <>
                <form className="form" onSubmit={continueWithEmail} aria-label="Sign in">
                  <TextField
                    label="Institution email"
                    type="email"
                    autoComplete="username"
                    value={email}
                    onChange={(e) => setEmail(e.target.value)}
                    required
                    hint="We send you to your organisation's sign-in page."
                  />
                  <Button type="submit" variant="primary">
                    Continue
                  </Button>
                </form>
                <Button onClick={() => void manager.signinRedirect()}>Sign in another way</Button>
              </>
            ) : (
              <Button variant="primary" onClick={() => void manager.signinRedirect()}>
                Sign in with your institution
              </Button>
            )}
          </div>
        </main>
      );
  }
}

const TOKEN_KEY = "rdl.devToken";

function readDevToken(): string | null {
  try {
    return sessionStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

/** Development-only sign-in with a token from the `dev-token` tool. */
export function DevGate({ children }: { children: (s: Session) => ReactNode }) {
  const [token, setToken] = useState<string | null>(readDevToken);
  const [value, setValue] = useState("");
  const signOut = () => {
    try {
      sessionStorage.removeItem(TOKEN_KEY);
    } catch {
      /* ignore */
    }
    setToken(null);
  };
  if (token) return <>{children({ token, signOut })}</>;
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    const t = value.trim();
    try {
      sessionStorage.setItem(TOKEN_KEY, t);
    } catch {
      /* storage unavailable: keep token in memory only */
    }
    setToken(t);
  }
  return (
    <main className="signin">
      <div className="card stack">
        <h1>Research Intelligence Lakehouse</h1>
        <Alert kind="info">Development sign-in. Production deployments use your institution&apos;s identity provider.</Alert>
        <form className="form" onSubmit={onSubmit} aria-label="Developer sign-in">
          <TextField
            label="Development token"
            hint="Generate one with: cargo run -p rdl-api --bin dev-token -- your-name"
            value={value}
            onChange={(e) => setValue(e.target.value)}
            required
            autoComplete="off"
          />
          <div>
            <Button type="submit" variant="primary">
              Sign in
            </Button>
          </div>
        </form>
      </div>
    </main>
  );
}
