import { useId } from "react";
import { Button, Card, SelectField } from "../design-system/components";
import { useTheme } from "./theme-context";
import { DEFAULT_BRAND, THEMES, isBrand, isMode } from "./themes";

/** Personal appearance (TD-047): applies immediately, on this browser only. */
export function AppearanceCard() {
  const { prefs, setPrefs } = useTheme();
  const brandId = useId();
  return (
    <Card title="Appearance">
      <div className="stack">
        <h2>Appearance</h2>
        <p className="field-hint">Changes apply immediately and are kept on this browser.</p>
        <fieldset className="theme-picker">
          <legend>Theme</legend>
          {THEMES.map((t) => (
            <label key={t.id} className="theme-option">
              <input type="radio" name="theme" value={t.id} checked={prefs.theme === t.id} onChange={() => setPrefs({ theme: t.id })} />
              <span>{t.name}</span>
              <span className="meta">{t.description}</span>
            </label>
          ))}
        </fieldset>
        <div className="brand-row">
          <SelectField label="Light or dark" value={prefs.mode} onChange={(e) => isMode(e.target.value) && setPrefs({ mode: e.target.value })}>
            <option value="system">Match my device</option>
            <option value="light">Light</option>
            <option value="dark">Dark</option>
          </SelectField>
          <div className="field">
            <label htmlFor={brandId}>Brand colour</label>
            <input id={brandId} type="color" value={prefs.brand} onChange={(e) => isBrand(e.target.value) && setPrefs({ brand: e.target.value.toLowerCase() })} />
          </div>
          <Button onClick={() => setPrefs({ brand: DEFAULT_BRAND })} disabled={prefs.brand === DEFAULT_BRAND}>
            Reset brand colour
          </Button>
        </div>
      </div>
    </Card>
  );
}
