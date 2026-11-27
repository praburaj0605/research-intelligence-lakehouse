import { Button } from "../design-system/components";
import { Icon } from "../design-system/Icon";
import { useTheme } from "./theme-context";
import { THEMES, isTheme } from "./themes";

/** Quick switch in the shell: theme and light/dark. Full options are on the Settings page. */
export function ThemeSwitch() {
  const { prefs, setPrefs, resolvedMode } = useTheme();
  const dark = resolvedMode === "dark";
  return (
    <>
      <label htmlFor="theme-switch" className="visually-hidden">
        Theme
      </label>
      <select
        id="theme-switch"
        className="select"
        value={prefs.theme}
        onChange={(e) => isTheme(e.target.value) && setPrefs({ theme: e.target.value })}
      >
        {THEMES.map((t) => (
          <option key={t.id} value={t.id}>
            {t.name}
          </option>
        ))}
      </select>
      <Button
        className="btn-icon"
        aria-pressed={dark}
        aria-label="Dark mode"
        title={dark ? "Switch to light mode" : "Switch to dark mode"}
        onClick={() => setPrefs({ mode: dark ? "light" : "dark" })}
      >
        <Icon name={dark ? "moon" : "sun"} />
      </Button>
    </>
  );
}
