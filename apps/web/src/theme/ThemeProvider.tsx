import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { ThemeContext } from "./theme-context";
import { applyPrefs, readPrefs, resolveMode, systemPrefersDark, writePrefs, type Prefs } from "./themes";

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [prefs, setState] = useState<Prefs>(readPrefs);
  const [systemDark, setSystemDark] = useState(systemPrefersDark);

  // Follow the operating system while the mode is "system".
  useEffect(() => {
    if (typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const on = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", on);
    return () => mq.removeEventListener("change", on);
  }, []);

  useEffect(() => applyPrefs(document.documentElement, prefs, systemDark), [prefs, systemDark]);

  const setPrefs = useCallback((patch: Partial<Prefs>, persist = true) => {
    setState((p) => {
      const next = { ...p, ...patch };
      if (persist) writePrefs(next, Object.keys(patch) as (keyof Prefs)[]);
      return next;
    });
  }, []);

  const value = useMemo(() => ({ prefs, setPrefs, resolvedMode: resolveMode(prefs.mode, systemDark) }), [prefs, setPrefs, systemDark]);
  return <ThemeContext.Provider value={value}>{children}</ThemeContext.Provider>;
}
