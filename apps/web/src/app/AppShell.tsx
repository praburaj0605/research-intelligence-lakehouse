import { useQuery } from "@tanstack/react-query";
import { NavLink, Outlet } from "react-router";
import { useApi } from "../api/context";
import { ApiError } from "../api/client";
import { Alert, Button, Loading } from "../design-system/components";
import { TenantProvider } from "./tenant";
import { useTenant } from "./tenant-context";

export function AppShell({ onSignOut }: { onSignOut?: () => void }) {
  const api = useApi();
  const me = useQuery({ queryKey: ["me"], queryFn: () => api.me() });
  if (me.isPending) return <Loading label="Loading your workspace…" />;
  if (me.isError) {
    return (
      <main className="shell-main">
        <Alert>{me.error instanceof ApiError ? me.error.message : "Could not reach the API. Check your connection and reload."}</Alert>
      </main>
    );
  }
  return (
    <TenantProvider me={me.data}>
      <Header onSignOut={onSignOut} />
      <main className="shell-main">
        <Outlet />
      </main>
    </TenantProvider>
  );
}

function Header({ onSignOut }: { onSignOut?: () => void }) {
  const { me, tenantId, setTenantId } = useTenant();
  return (
    <header className="shell-header">
      <span className="shell-brand">Research Lakehouse</span>
      <nav className="shell-nav" aria-label="Main">
        <NavLink to="/projects">Projects</NavLink>
        <NavLink to="/search">Find datasets</NavLink>
        <NavLink to="/audit">Audit log</NavLink>
        <NavLink to="/settings">Settings</NavLink>
      </nav>
      <div className="shell-actions">
        {me.tenants.length > 1 && (
          <>
            <label htmlFor="tenant-switch" className="visually-hidden">
              Tenant
            </label>
            <select id="tenant-switch" className="select" value={tenantId} onChange={(e) => setTenantId(e.target.value)}>
              {me.tenants.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                </option>
              ))}
            </select>
          </>
        )}
        {onSignOut && <Button onClick={onSignOut}>Sign out</Button>}
      </div>
    </header>
  );
}
