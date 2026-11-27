import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import type { ActivityEvent } from "../../api/schemas";
import { Alert, Badge, Button, Card, Loading } from "../../design-system/components";

const KIND_LABEL: Record<ActivityEvent["kind"], string> = {
  upload: "Upload",
  query: "Query",
  analysis: "Analysis",
  copilot: "Copilot question",
  report: "Report",
  design: "Research design",
  export: "Export",
};

const STATUS_LABEL: Record<string, string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Finished",
  failed: "Failed",
  cancelled: "Cancelled",
  planning: "Planning",
  awaiting_approval: "Awaiting approval",
  executing: "Running",
  rejected: "Rejected",
  draft: "Draft",
  final: "Final",
  ready: "Ready",
  quarantined: "Checking",
  processing: "Processing",
};
const DESIGN_LABEL: Record<string, string> = {
  hypothesis: "Hypothesis",
  variable: "Variable",
  note: "Methodology note",
  milestone: "Milestone",
};
const statusTone = (s: string) =>
  ["succeeded", "final", "ready"].includes(s) ? "success" : ["failed", "rejected"].includes(s) ? "danger" : "neutral";

/** Where an event's record is shown. */
function target(projectId: string, e: ActivityEvent): string | null {
  switch (e.kind) {
    case "upload":
      return `/projects/${projectId}/files/${e.id}`;
    case "report":
      return `/projects/${projectId}/reports/${e.id}`;
    case "query":
      return `/projects/${projectId}/query`;
    case "analysis":
      return `/projects/${projectId}/analyze`;
    case "copilot":
      return `/projects/${projectId}/copilot`;
    default:
      return null;
  }
}

/** What was done in the project, newest first (US-3.4). */
export function ActivityCard({ projectId }: { projectId: string }) {
  const api = useApi();
  const { tenantId } = useTenant();
  // Each page is a cursor; the first is the newest events.
  const [cursors, setCursors] = useState<(string | undefined)[]>([undefined]);
  const key = (c: string | undefined) => ["project-activity", tenantId, projectId, c ?? null];
  // The first page is loaded here so that loading and failure replace the card, as on the other cards.
  const first = useQuery({ queryKey: key(undefined), queryFn: () => api.projectActivity(tenantId, projectId) });
  if (first.isPending) return <Loading label="Loading activity…" />;
  if (first.isError) return <Alert>Could not load the project's activity.</Alert>;
  if (first.data.events.length === 0)
    return (
      <Card title="Activity">
        <h2>Activity</h2>
        <p className="muted">Nothing has been done in this project yet.</p>
      </Card>
    );
  return (
    <Card title="Activity">
      <h2>Activity</h2>
      <div className="stack">
        <ul className="card-list" aria-label="Project activity">
          {cursors.map((c, i) => (
            <ActivityPageItems
              key={c ?? "first"}
              load={() => api.projectActivity(tenantId, projectId, c)}
              queryKey={key(c)}
              projectId={projectId}
              last={i === cursors.length - 1}
              onMore={(next) => setCursors((xs) => [...xs, next])}
            />
          ))}
        </ul>
      </div>
    </Card>
  );
}

function ActivityPageItems({
  load,
  queryKey,
  projectId,
  last,
  onMore,
}: {
  load: () => ReturnType<ReturnType<typeof useApi>["projectActivity"]>;
  queryKey: unknown[];
  projectId: string;
  last: boolean;
  onMore: (before: string) => void;
}) {
  const page = useQuery({ queryKey, queryFn: load });
  if (page.isPending) return <li><Loading label="Loading activity…" /></li>;
  if (page.isError) return <li><Alert>Could not load the project's activity.</Alert></li>;
  const { events, next_before } = page.data;
  return (
    <>
      {events.map((e) => {
        const to = target(projectId, e);
        return (
          <li key={`${e.kind}-${e.id}-${e.at}`}>
            <strong>{KIND_LABEL[e.kind]}</strong>: {to ? <Link to={to}>{e.title}</Link> : e.title}
            {e.kind === "design"
              ? e.status && <span className="meta"> ({DESIGN_LABEL[e.status] ?? e.status})</span>
              : e.status && (
                  <>
                    {" "}
                    <Badge tone={statusTone(e.status)}>{STATUS_LABEL[e.status] ?? e.status}</Badge>
                  </>
                )}
            <div className="meta">
              {e.actor ?? e.actor_id} · {new Date(e.at).toLocaleString()}
            </div>
          </li>
        );
      })}
      {last && next_before && (
        <li>
          <Button onClick={() => onMore(next_before)}>Show older activity</Button>
        </li>
      )}
    </>
  );
}
