import { useQuery } from "@tanstack/react-query";
import { Link, NavLink, Outlet } from "react-router";
import { useApi } from "../api/context";
import { ApiError } from "../api/client";
import { Alert, Button, Loading } from "../design-system/components";
import { Icon, type IconName } from "../design-system/Icon";
import { ThemeSwitch } from "../theme/ThemeSwitch";
import { WorkspaceBrand } from "../theme/WorkspaceBrand";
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
      <WorkspaceBrand />
      <div className="shell">
        <Header onSignOut={onSignOut} />
        <main className="shell-main">
          <Outlet />
        </main>
      </div>
    </TenantProvider>
  );
}

const NAV: [string, string, IconName][] = [
  ["/projects", "Projects", "projects"],
  ["/search", "Find datasets", "search"],
  ["/members", "Members", "members"],
  ["/teams", "Teams", "members"],
  ["/access", "Access", "settings"],
  ["/audit", "Audit log", "audit"],
  ["/settings", "Settings", "settings"],
];

function Header({ onSignOut }: { onSignOut?: () => void }) {
  const { me, tenantId, setTenantId } = useTenant();
  const api = useApi();
  const platform = useQuery({ queryKey: ["platform-me"], queryFn: () => api.platformMe(), staleTime: 5 * 60_000, retry: false });
  const nav: [string, string, IconName][] = platform.data?.role ? [...NAV, ["/platform", "Platform", "settings"]] : NAV;
  return (
    <header className="shell-header">
      <span className="shell-brand" title="Research Lakehouse">
        <span className="brand-mark" aria-hidden="true">
          RL
        </span>
        <span className="shell-brand-name">Research Lakehouse</span>
      </span>
      <nav className="shell-nav" aria-label="Main">
        {nav.map(([to, label, icon]) => (
          <NavLink key={to} to={to} title={label}>
            <Icon name={icon} />
            <span className="nav-label">{label}</span>
          </NavLink>
        ))}
      </nav>
      <div className="shell-actions">
        {me.tenants.length > 1 && (
          <>
            <label htmlFor="tenant-switch" className="visually-hidden">
              Organisation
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
        <Link to="/organisations/new" className="btn btn-secondary btn-icon" aria-label="New organisation" title="New organisation">
          <Icon name="plus" />
        </Link>
        <ThemeSwitch />
        {onSignOut && <Button onClick={onSignOut}>Sign out</Button>}
      </div>
    </header>
  );
}
