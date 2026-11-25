import { useEffect, useState, type FormEvent, type ReactNode } from "react";
import { CALLBACK_PATH } from "./config";
import type { SessionManager } from "./oidc";

export interface Session {
  token: string;
  signOut: () => void;
}

type State = { kind: "loading" } | { kind: "signed-out" } | { kind: "signed-in"; token: string } | { kind: "error"; message: string };

/** OIDC sign-in: handles the redirect callback, restores an existing session,
 *  or offers a sign-in button. */
export function OidcGate({ manager, children }: { manager: SessionManager; children: (s: Session) => ReactNode }) {
  const [state, setState] = useState<State>({ kind: "loading" });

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
      return <p role="status">Checking your session…</p>;
    case "signed-in":
      return <>{children({ token: state.token, signOut: () => void manager.signoutRedirect() })}</>;
    case "error":
    case "signed-out":
      return (
        <main>
          <h1>Research Intelligence Lakehouse</h1>
          {state.kind === "error" && <p role="alert">{state.message}</p>}
          <button type="button" onClick={() => void manager.signinRedirect()}>
            Sign in with your institution
          </button>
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
    <main>
      <h1>Research Intelligence Lakehouse</h1>
      <form onSubmit={onSubmit} aria-label="Developer sign-in">
        <label htmlFor="dev-token">Development token</label>
        <input id="dev-token" value={value} onChange={(e) => setValue(e.target.value)} required />
        <button type="submit">Sign in</button>
      </form>
      <p>
        Generate one with <code>cargo run -p rdl-api --bin dev-token -- your-name</code>.
      </p>
    </main>
  );
}
