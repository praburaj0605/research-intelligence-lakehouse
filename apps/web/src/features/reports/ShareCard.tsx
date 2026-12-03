import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { CreatedShare, ReportShare } from "../../api/schemas";
import { Alert, Badge, Button, Card, Loading, SelectField } from "../../design-system/components";

const AUDIENCE_LABEL: Record<ReportShare["audience"], string> = {
  organisation: "Organisation members",
  link: "Anyone with the link",
};
const DAYS = [7, 30, 90, 365];
const date = (s: string) => new Date(s).toLocaleDateString();

/** Sharing a final report beyond its project (TD-067). */
export function ShareCard({ reportId }: { reportId: string }) {
  const api = useApi();
  const { me, tenantId } = useTenant();
  const qc = useQueryClient();
  const key = ["report-shares", tenantId, reportId];
  const shares = useQuery({ queryKey: key, queryFn: () => api.listReportShares(tenantId, reportId) });
  const features = useQuery({ queryKey: ["features"], queryFn: () => api.getFeatures(), staleTime: 5 * 60_000 });
  const role = me.tenants.find((t) => t.id === tenantId)?.role;
  const canLink = features.data?.public_report_links === true && (role === "tenant_admin" || role === "data_steward");
  const [audience, setAudience] = useState<ReportShare["audience"]>("organisation");
  const [days, setDays] = useState(30);
  const [made, setMade] = useState<CreatedShare | null>(null);
  const create = useMutation({
    mutationFn: () => api.createReportShare(tenantId, reportId, { audience: canLink ? audience : "organisation", expires_in_days: days }),
    onSuccess: (s) => {
      setMade(s);
      void qc.invalidateQueries({ queryKey: key });
    },
  });
  const revoke = useMutation({
    mutationFn: (id: string) => api.revokeReportShare(tenantId, reportId, id),
    onSuccess: () => qc.invalidateQueries({ queryKey: key }),
  });
  const error = [create.error, revoke.error].find(Boolean);
  /** In the app for members (they sign in); the API's public page otherwise. */
  const linkFor = (s: CreatedShare) =>
    s.audience === "link" ? api.publicReportUrl(s.token) : `${window.location.origin}/shared/reports/${s.token}`;

  function onCreate(e: FormEvent) {
    e.preventDefault();
    setMade(null);
    create.mutate();
  }

  if (shares.isPending) return <Loading label="Loading links…" />;
  if (shares.isError) return <Alert>Could not load this report's links.</Alert>;
  const live = shares.data.filter((s) => !s.revoked_at && new Date(s.expires_at) > new Date());
  return (
    <Card title="Share">
      <div className="stack">
        <p>Share the final report with people outside this project. They see this frozen version only, never the project or its data.</p>
        {live.length > 0 && (
          <div className="table-wrap">
            <table className="table">
              <caption className="visually-hidden">Links to this report</caption>
              <thead>
                <tr>
                  <th scope="col">Who can open it</th>
                  <th scope="col">Expires</th>
                  <th scope="col">Views</th>
                  <th scope="col">Change</th>
                </tr>
              </thead>
              <tbody>
                {live.map((s) => (
                  <tr key={s.id}>
                    <td>
                      <Badge tone={s.audience === "link" ? "danger" : "neutral"}>{AUDIENCE_LABEL[s.audience]}</Badge>
                    </td>
                    <td>{date(s.expires_at)}</td>
                    <td>{s.view_count}</td>
                    <td>
                      <Button onClick={() => revoke.mutate(s.id)} disabled={revoke.isPending}>
                        Revoke link from {date(s.created_at)}
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        <form className="form" onSubmit={onCreate} aria-label="Create a link to this report">
          {canLink && (
            <SelectField label="Who can open it" value={audience} onChange={(e) => setAudience(e.target.value as ReportShare["audience"])}>
              <option value="organisation">{AUDIENCE_LABEL.organisation}</option>
              <option value="link">{AUDIENCE_LABEL.link}</option>
            </SelectField>
          )}
          <SelectField label="Expires after" value={String(days)} onChange={(e) => setDays(Number(e.target.value))}>
            {DAYS.map((d) => (
              <option key={d} value={d}>
                {d} days
              </option>
            ))}
          </SelectField>
          <p className="field-hint">
            {canLink && audience === "link"
              ? "Anyone with the link can read the report without signing in. Reports that read sensitive or restricted tables cannot be shared this way."
              : "Members of this organisation open the link after signing in. Every view is recorded in the audit log."}
          </p>
          <div>
            <Button type="submit" variant="primary" disabled={create.isPending}>
              Create link
            </Button>
          </div>
        </form>
        {made && (
          <Alert kind="info">
            Copy this link now; it is not shown again. <code>{linkFor(made)}</code>
          </Alert>
        )}
        {error && <Alert>{error instanceof ApiError ? error.message : "Could not change the links. Try again."}</Alert>}
      </div>
    </Card>
  );
}
