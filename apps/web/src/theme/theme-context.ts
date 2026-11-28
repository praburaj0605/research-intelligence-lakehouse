import { createContext, useContext } from "react";
import type { Prefs } from "./themes";

export interface ThemeContextValue {
  prefs: Prefs;
  /** `persist: false` applies without remembering it as this person's choice. */
  setPrefs: (patch: Partial<Prefs>, persist?: boolean) => void;
  /** The mode actually shown (system resolved). */
  resolvedMode: "light" | "dark";
}

export const ThemeContext = createContext<ThemeContextValue | null>(null);

export function useTheme(): ThemeContextValue {
  const v = useContext(ThemeContext);
  if (!v) throw new Error("useTheme outside ThemeProvider");
  return v;
}
