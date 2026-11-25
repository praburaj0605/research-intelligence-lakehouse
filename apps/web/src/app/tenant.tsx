// Current tenant selection. Defaults to the personal tenant; remembered per
// browser tab. The server re-checks membership on every request, so this is
// a UI preference, never an authorization decision.
import { useState, type ReactNode } from "react";
import { TenantContext } from "./tenant-context";
import type { Me } from "../api/schemas";

const KEY = "rdl.tenant";




export function TenantProvider({ me, children }: { me: Me; children: ReactNode }) {
  const [tenantId, setState] = useState(() => {
    let saved: string | null = null;
    try {
      saved = sessionStorage.getItem(KEY);
    } catch {
      /* ignore */
    }
    return saved && me.tenants.some((t) => t.id === saved) ? saved : me.personal_tenant_id;
  });
  const setTenantId = (id: string) => {
    try {
      sessionStorage.setItem(KEY, id);
    } catch {
      /* ignore */
    }
    setState(id);
  };
  return <TenantContext.Provider value={{ me, tenantId, setTenantId }}>{children}</TenantContext.Provider>;
}

