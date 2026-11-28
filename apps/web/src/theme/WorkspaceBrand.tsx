import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { useApi } from "../api/context";
import { useTenant } from "../app/tenant-context";
import { useTheme } from "./theme-context";
import { DEFAULT_BRAND, DEFAULT_THEME, hasOwnTheme, isTheme, writeWorkspaceTheme } from "./themes";

/** Applies the current workspace's brand colour (TD-048) and default theme (EN-6.2), and caches
 *  them for the next first paint. A theme the person chose themselves wins over the default. */
export function WorkspaceBrand() {
  const api = useApi();
  const { tenantId } = useTenant();
  const { setPrefs } = useTheme();
  const q = useQuery({ queryKey: ["branding", tenantId], queryFn: () => api.getBranding(tenantId) });
  const brand = q.data ? (q.data.brand_color ?? DEFAULT_BRAND) : undefined;
  const workspaceTheme = q.data ? (isTheme(q.data.default_theme) ? q.data.default_theme : null) : undefined;
  useEffect(() => {
    if (brand) setPrefs({ brand });
  }, [brand, setPrefs]);
  useEffect(() => {
    if (workspaceTheme === undefined) return;
    writeWorkspaceTheme(workspaceTheme);
    if (!hasOwnTheme()) setPrefs({ theme: workspaceTheme ?? DEFAULT_THEME }, false);
  }, [workspaceTheme, setPrefs]);
  return null;
}
