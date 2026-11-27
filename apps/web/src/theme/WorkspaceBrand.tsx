import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { useApi } from "../api/context";
import { useTenant } from "../app/tenant-context";
import { useTheme } from "./theme-context";
import { DEFAULT_BRAND } from "./themes";

/** Applies the current workspace's brand colour (TD-048) and caches it for the next first paint. */
export function WorkspaceBrand() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { setPrefs } = useTheme();
  const q = useQuery({ queryKey: ["branding", tenantId], queryFn: () => api.getBranding(tenantId) });
  const brand = q.data ? (q.data.brand_color ?? DEFAULT_BRAND) : undefined;
  useEffect(() => {
    if (brand) setPrefs({ brand });
  }, [brand, setPrefs]);
  return null;
}
