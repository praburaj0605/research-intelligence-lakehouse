import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useMemo, useState, type FormEvent } from "react";
import { createApiClient, type ApiClient } from "./api/client";
import { ApiContext } from "./api/context";
import { ProjectsPage } from "./features/projects/ProjectsPage";

const API_BASE = import.meta.env.VITE_API_BASE ?? "/api";
const TOKEN_KEY = "rdl.devToken";

function readToken(): string | null {
  try {
    return sessionStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

export function App({ api, queryClient }: { api?: ApiClient; queryClient?: QueryClient }) {
  const [token, setToken] = useState<string | null>(readToken);
  const client = useMemo(() => api ?? createApiClient(API_BASE, () => token), [api, token]);
  const qc = useMemo(() => queryClient ?? new QueryClient(), [queryClient]);

  if (!api && !token) return <DevSignIn onToken={setToken} />;
  return (
    <QueryClientProvider client={qc}>
      <ApiContext.Provider value={client}>
        <main>
          <ProjectsPage />
        </main>
      </ApiContext.Provider>
    </QueryClientProvider>
  );
}

// Development-only sign-in. Production uses the OIDC provider (backlog ID-004).
function DevSignIn({ onToken }: { onToken: (t: string) => void }) {
  const [value, setValue] = useState("");
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    try {
      sessionStorage.setItem(TOKEN_KEY, value.trim());
    } catch {
      /* storage unavailable: keep token in memory only */
    }
    onToken(value.trim());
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
