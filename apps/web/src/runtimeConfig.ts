/** Settings the web container provides at start-up (US-1.2): one image, every environment. */
declare global {
  interface Window {
    __RDL_CONFIG__?: Record<string, string | undefined>;
  }
}

/** Build-time Vite variables, overridden by the runtime configuration. */
export function runtimeEnv(): Record<string, string | undefined> {
  const runtime = typeof window === "undefined" ? {} : (window.__RDL_CONFIG__ ?? {});
  const clean = Object.fromEntries(Object.entries(runtime).filter(([, v]) => v !== undefined && v !== ""));
  return { ...(import.meta.env as Record<string, string | undefined>), ...clean };
}
