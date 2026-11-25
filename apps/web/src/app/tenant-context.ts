import { createContext, useContext } from "react";
import type { Me } from "../api/schemas";

export interface TenantCtx {
  me: Me;
  tenantId: string;
  setTenantId: (id: string) => void;
}

export const TenantContext = createContext<TenantCtx | null>(null);

export function useTenant(): TenantCtx {
  const c = useContext(TenantContext);
  if (!c) throw new Error("TenantProvider missing");
  return c;
}
