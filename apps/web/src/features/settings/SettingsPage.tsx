import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { AiPolicy, Branding, SsoMapping, SsoRole, TenantQuotas } from "../../api/schemas";
import { Alert, Button, Card, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";
import { AppearanceCard } from "../../theme/AppearanceCard";
import { ConnectionsCard } from "../connectors/ConnectionsCard";
import { ScimCard } from "./ScimCard";
import { AgentsCard } from "../connectors/AgentsCard";
import { DEFAULT_BRAND, THEMES } from "../../theme/themes";
import { TENANT_ROLE_LABEL, TENANT_ROLES } from "../../api/roles";

const ROLE_LABEL = TENANT_ROLE_LABEL;
const ROLES = TENANT_ROLES;
const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);
const optNumber = (v: string) => (v.trim() === "" ? null : Number(v));

function Check({ label, checked, onChange }: { label: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="field">
      <span>
        <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} /> {label}
      </span>
    </label>
  );
}

function Saved({ when }: { when: boolean }) {
  return when ? (
    <p className="meta" role="status">
      Saved.
    </p>
  ) : null;
}

function BrandSection({ initial }: { initial: Branding }) {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const id = useId();
  const [color, setColor] = useState(initial.brand_color ?? DEFAULT_BRAND);
  const [theme, setTheme] = useState(initial.default_theme ?? "");
  const save = useMutation({
    mutationFn: (b: Branding) => api.setBranding(tenantId, b),
    onSuccess: (b) => {
      qc.setQueryData(["branding", tenantId], b);
      setColor(b.brand_color ?? DEFAULT_BRAND);
      setTheme(b.default_theme ?? "");
    },
  });
  const workspaceTheme = (t: string) => (t ? (t as NonNullable<Branding["default_theme"]>) : null);
  return (
    <Card title="Brand">
      <form className="form" aria-label="Workspace brand" onSubmit={(e: FormEvent) => (e.preventDefault(), save.mutate({ brand_color: color, default_theme: workspaceTheme(theme) }))}>
        <div className="field">
          <label htmlFor={id}>Brand colour</label>
          <input id={id} type="color" className="brand-input" value={color} onChange={(e) => setColor(e.target.value.toLowerCase())} />
          <p className="field-hint">Buttons, links and highlights use it in every theme, for everyone in this workspace. Text on it turns black or white to stay readable.</p>
        </div>
        <SelectField label="Default theme" value={theme} onChange={(e) => setTheme(e.target.value)}>
          <option value="">Product default (Ledger)</option>
          {THEMES.map((t) => (
            <option key={t.id} value={t.id}>
              {t.name}
            </option>
          ))}
        </SelectField>
        <p className="field-hint">For everyone who has not picked a theme themselves under Appearance.</p>
        <div className="brand-row">
          <Button type="submit" variant="primary" disabled={save.isPending}>
            Save brand
          </Button>
          <Button onClick={() => save.mutate({ brand_color: null, default_theme: workspaceTheme(theme) })} disabled={save.isPending || color === DEFAULT_BRAND}>
            Use the default colour
          </Button>
        </div>
        <Saved when={save.isSuccess} />
        {save.isError && <Alert>{message(save.error, "Could not save. Try again.")}</Alert>}
      </form>
    </Card>
  );
}

function AiSection({ initial }: { initial: AiPolicy }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const [p, setP] = useState(initial);
  const [limit, setLimit] = useState(initial.runs_per_day?.toString() ?? "");
  const save = useMutation({ mutationFn: () => api.setAiPolicy(tenantId, { ...p, runs_per_day: optNumber(limit) }) });
  const providers = useQuery({ queryKey: ["ai-providers"], queryFn: () => api.listAiProviders() });
  const test = useMutation({ mutationFn: () => api.testAiProvider(tenantId, p.provider ?? null) });
  const chosen = providers.data?.find((o) => o.name === (p.provider ?? null));
  return (
    <Card title="AI copilot">
      <form className="form" aria-label="AI copilot settings" onSubmit={(e: FormEvent) => (e.preventDefault(), save.mutate())}>
        <Check label="Researchers can use the AI copilot" checked={p.enabled} onChange={(v) => setP({ ...p, enabled: v })} />
        <Check label="The model may see example values (never for sensitive tables)" checked={p.allow_sample_values} onChange={(v) => setP({ ...p, allow_sample_values: v })} />
        {providers.data && providers.data.length > 1 && (
          <SelectField label="Model provider" value={p.provider ?? ""} onChange={(e) => setP({ ...p, provider: e.target.value || null })}>
            {providers.data.map((o) => (
              <option key={o.name ?? ""} value={o.name ?? ""}>
                {o.name === null ? `Deployment default (${o.label})` : `${o.name} (${o.label})`}
              </option>
            ))}
          </SelectField>
        )}
        {chosen && (
          <div className="stack">
            <div>
              <Button onClick={() => test.mutate()} disabled={test.isPending}>
                Test {chosen.label}
              </Button>
            </div>
            {test.isPending && <Loading label="Asking the model…" />}
            {test.data && (
              <p role="status">
                {test.data.ok
                  ? `It answered in ${(test.data.latency_ms / 1000).toFixed(1)} s (${test.data.model ?? test.data.label}).`
                  : `It did not answer: ${test.data.error}`}
              </p>
            )}
            {test.isError && <Alert>{message(test.error, "Could not run the test.")}</Alert>}
          </div>
        )}
        <TextField label="Questions per day (blank = no limit)" type="number" min={1} value={limit} onChange={(e) => setLimit(e.target.value)} />
        <div>
          <Button type="submit" variant="primary" disabled={save.isPending}>
            Save AI settings
          </Button>
        </div>
        <Saved when={save.isSuccess} />
        {save.isError && <Alert>{message(save.error, "Could not save. Try again.")}</Alert>}
      </form>
      <AiUsageTable />
    </Card>
  );
}

const count = (n: number) => n.toLocaleString("en");

/** EN-4.4: what the copilot used in the last 30 days. */
function AiUsageTable() {
  const api = useApi();
  const { tenantId } = useTenant();
  const usage = useQuery({ queryKey: ["ai-usage", tenantId], queryFn: () => api.aiUsage(tenantId, 30) });
  return (
    <section aria-label="AI use in the last 30 days" className="stack">
      <h3>Use in the last 30 days</h3>
      {usage.isPending ? (
        <Loading label="Loading use…" />
      ) : usage.isError ? (
        <Alert>{message(usage.error, "Could not load use.")}</Alert>
      ) : usage.data.length === 0 ? (
        <p className="meta">No questions asked yet.</p>
      ) : (
        <div className="table-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">Provider</th>
                <th scope="col">Model</th>
                <th scope="col">Questions</th>
                <th scope="col">Failed</th>
                <th scope="col">Model calls</th>
                <th scope="col">Tokens in / out</th>
                <th scope="col">Average reply</th>
              </tr>
            </thead>
            <tbody>
              {usage.data.map((u) => (
                <tr key={`${u.provider ?? ""}|${u.model ?? ""}`}>
                  <td>{u.provider ?? "Deployment default"}</td>
                  <td>{u.model ?? "—"}</td>
                  <td>{count(u.runs)}</td>
                  <td>{count(u.failed_runs)}</td>
                  <td>{count(u.calls)}</td>
                  <td>
                    {count(u.input_tokens)} / {count(u.output_tokens)}
                  </td>
                  <td>{u.calls ? `${(u.avg_latency_ms / 1000).toFixed(1)} s` : "—"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}

function DataSection({ initial }: { initial: TenantQuotas }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const [allow, setAllow] = useState(initial.allow_export);
  const [days, setDays] = useState(initial.archive_retention_days?.toString() ?? "");
  const save = useMutation({ mutationFn: () => api.setQuotas(tenantId, { ...initial, allow_export: allow, archive_retention_days: optNumber(days) }) });
  return (
    <Card title="Downloads and retention">
      <form className="form" aria-label="Downloads and retention" onSubmit={(e: FormEvent) => (e.preventDefault(), save.mutate())}>
        <Check label="Allow downloading data and results (sensitive and restricted tables are never downloadable)" checked={allow} onChange={setAllow} />
        <TextField
          label="Delete archived projects after (days; blank = keep)"
          type="number"
          min={1}
          max={36500}
          value={days}
          onChange={(e) => setDays(e.target.value)}
        />
        <p className="field-hint">Deletion erases a project&apos;s files, tables, analyses and reports. The audit trail is kept.</p>
        <div>
          <Button type="submit" variant="primary" disabled={save.isPending}>
            Save data settings
          </Button>
        </div>
        <Saved when={save.isSuccess} />
        {save.isError && <Alert>{message(save.error, "Could not save. Try again.")}</Alert>}
      </form>
    </Card>
  );
}

function SsoSection({ initial }: { initial: SsoMapping }) {
  const api = useApi();
  const { tenantId } = useTenant();
  const [m, setM] = useState(initial);
  const [domains, setDomains] = useState(initial.email_domains.join(", "));
  const save = useMutation({
    mutationFn: () =>
      api.setSso(tenantId, {
        ...m,
        group_roles: m.group_roles.filter((g) => g.group.trim()),
        email_domains: domains.split(",").map((d) => d.trim()).filter(Boolean),
      }),
  });
  const setRow = (i: number, patch: Partial<SsoMapping["group_roles"][number]>) =>
    setM({ ...m, group_roles: m.group_roles.map((g, j) => (j === i ? { ...g, ...patch } : g)) });
  return (
    <Card title="Single sign-on role mapping">
      <form className="form" aria-label="Single sign-on role mapping" onSubmit={(e: FormEvent) => (e.preventDefault(), save.mutate())}>
        <p className="field-hint">
          When people sign in through your institution, their groups decide their role here. Applied at each sign-in; people added by hand or by invitation are
          not changed.
        </p>
        <Check label="Use this mapping" checked={m.enabled} onChange={(v) => setM({ ...m, enabled: v })} />
        <TextField label="Group claim" value={m.group_claim} onChange={(e) => setM({ ...m, group_claim: e.target.value })} required />
        <p className="field-hint">The token claim listing the person&apos;s groups, e.g. groups or realm_access.roles.</p>
        <ol className="card-list" aria-label="Group mappings">
          {m.group_roles.map((g, i) => (
            <li key={i} className="form">
              <TextField label={`Group ${i + 1}`} value={g.group} onChange={(e) => setRow(i, { group: e.target.value })} />
              <SelectField label={`Role for group ${i + 1}`} value={g.role} onChange={(e) => setRow(i, { role: e.target.value as SsoRole })}>
                {ROLES.map((r) => (
                  <option key={r} value={r}>
                    {ROLE_LABEL[r]}
                  </option>
                ))}
              </SelectField>
              <div>
                <Button onClick={() => setM({ ...m, group_roles: m.group_roles.filter((_, j) => j !== i) })}>Remove group {i + 1}</Button>
              </div>
            </li>
          ))}
        </ol>
        <div>
          <Button onClick={() => setM({ ...m, group_roles: [...m.group_roles, { group: "", role: "researcher" }] })}>Add a group</Button>
        </div>
        <TextField label="Email domains (comma-separated)" value={domains} onChange={(e) => setDomains(e.target.value)} />
        <SelectField
          label="Role for these domains"
          value={m.domain_role ?? ""}
          onChange={(e) => setM({ ...m, domain_role: (e.target.value || null) as SsoRole | null })}
        >
          <option value="">None</option>
          {ROLES.filter((r) => r !== "tenant_admin").map((r) => (
            <option key={r} value={r}>
              {ROLE_LABEL[r]}
            </option>
          ))}
        </SelectField>
        <Check label="Remove people who no longer match (only those this mapping added)" checked={m.deprovision} onChange={(v) => setM({ ...m, deprovision: v })} />
        <div>
          <Button type="submit" variant="primary" disabled={save.isPending}>
            Save sign-on mapping
          </Button>
        </div>
        <Saved when={save.isSuccess} />
        {save.isError && <Alert>{message(save.error, "Could not save. Try again.")}</Alert>}
      </form>
    </Card>
  );
}

/** Workspace settings for tenant admins (US-10.3, US-10.4, M4 policy). */
/** C2: a person can download everything the platform holds about them. */
function MyDataCard() {
  const api = useApi();
  const download = useMutation({
    mutationFn: async () => {
      const data = await api.exportMyData();
      const url = URL.createObjectURL(new Blob([JSON.stringify(data, null, 2)], { type: "application/json" }));
      const a = document.createElement("a");
      a.href = url;
      a.download = "my-data.json";
      a.click();
      URL.revokeObjectURL(url);
    },
  });
  return (
    <Card title="Your data">
      <p className="meta">
        Download a file with your profile, the organisations and projects you belong to, your own queries and your activity record. Research data
        belongs to your organisation and is not included. To have your account removed, ask an owner of your organisation.
      </p>
      <Button type="button" onClick={() => download.mutate()} disabled={download.isPending}>
        Download my data
      </Button>
      {download.isSuccess && <p role="status">Your data was downloaded as my-data.json.</p>}
      {download.isError && <Alert>{message(download.error, "Could not download your data.")}</Alert>}
    </Card>
  );
}

export function SettingsPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const ai = useQuery({ queryKey: ["ai-policy", tenantId], queryFn: () => api.getAiPolicy(tenantId) });
  const quotas = useQuery({ queryKey: ["quotas", tenantId], queryFn: () => api.getQuotas(tenantId) });
  const sso = useQuery({ queryKey: ["sso", tenantId], queryFn: () => api.getSso(tenantId), retry: false });
  const branding = useQuery({ queryKey: ["branding", tenantId], queryFn: () => api.getBranding(tenantId) });
  const forbidden = sso.error instanceof ApiError && sso.error.status === 403;
  return (
    <div className="stack">
      <PageHeader title="Workspace settings" description="Your appearance, and the policies for everyone in this workspace." />
      <AppearanceCard />
      <MyDataCard />
      <h2 className="section-title">Workspace policies</h2>
      <p className="meta">Apply to everyone in this workspace. Changes are recorded in the audit log.</p>
      {forbidden && <Alert>Only workspace admins can view and change these settings.</Alert>}
      {!forbidden && (ai.isPending || quotas.isPending || sso.isPending || branding.isPending) && <Loading label="Loading settings…" />}
      {!forbidden && (ai.isError || quotas.isError || branding.isError || (sso.isError && !forbidden)) && <Alert>Could not load the settings.</Alert>}
      {!forbidden && ai.data && quotas.data && sso.data && branding.data && (
        <>
          <BrandSection initial={branding.data} />
          <ConnectionsCard />
          <AgentsCard />
          <AiSection initial={ai.data} />
          <DataSection initial={quotas.data} />
          <ScimCard />
          <SsoSection initial={sso.data} />
        </>
      )}
    </div>
  );
}
