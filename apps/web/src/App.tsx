import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useMemo } from "react";
import { createApiClient, type ApiClient } from "./api/client";
import { ApiContext } from "./api/context";
import { DevGate, OidcGate, type Session } from "./auth/AuthGate";
import { authConfigFrom } from "./auth/config";
import { createSessionManager, type SessionManager } from "./auth/oidc";
import { AppRouter } from "./app/router";
import { runtimeEnv } from "./runtimeConfig";
import { ThemeProvider } from "./theme/ThemeProvider";

const API_BASE = runtimeEnv().VITE_API_BASE ?? "/api";

function Shell({ api, queryClient, onSignOut }: { api: ApiClient; queryClient: QueryClient; onSignOut?: () => void }) {
  return (
    <QueryClientProvider client={queryClient}>
      <ApiContext.Provider value={api}>
        <AppRouter onSignOut={onSignOut} />
      </ApiContext.Provider>
    </QueryClientProvider>
  );
}

function Authed({ session, queryClient }: { session: Session; queryClient: QueryClient }) {
  const api = useMemo(() => createApiClient(API_BASE, () => session.token), [session.token]);
  return <Shell api={api} queryClient={queryClient} onSignOut={session.signOut} />;
}

export function App({
  api,
  queryClient,
  sessionManager,
}: {
  api?: ApiClient;
  queryClient?: QueryClient;
  sessionManager?: SessionManager;
}) {
  const qc = useMemo(() => queryClient ?? new QueryClient(), [queryClient]);
  const config = useMemo(() => authConfigFrom(runtimeEnv()), []);
  const manager = useMemo(
    () => sessionManager ?? (config.mode === "oidc" ? createSessionManager(config.oidc) : null),
    [sessionManager, config],
  );

  return (
    <ThemeProvider>
      {api ? (
        <Shell api={api} queryClient={qc} />
      ) : manager ? (
        <OidcGate manager={manager} idpDomains={config.mode === "oidc" ? config.oidc.idpDomains : undefined}>
          {(s) => <Authed session={s} queryClient={qc} />}
        </OidcGate>
      ) : (
        <DevGate>{(s) => <Authed session={s} queryClient={qc} />}</DevGate>
      )}
    </ThemeProvider>
  );
}
