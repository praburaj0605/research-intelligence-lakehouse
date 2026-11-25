import { useInfiniteQuery } from "@tanstack/react-query";
import { useApi } from "../../api/context";
import { ApiError } from "../../api/client";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, Button, EmptyState, Loading, PageHeader } from "../../design-system/components";

export function AuditPage() {
  const api = useApi();
  const { tenantId } = useTenant();
  const q = useInfiniteQuery({
    queryKey: ["audit", tenantId],
    queryFn: ({ pageParam }) => api.listAudit(tenantId, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next_before,
    retry: false,
  });
  const events = q.data?.pages.flatMap((p) => p.events) ?? [];
  return (
    <div className="stack">
      <PageHeader title="Audit log" description="Changes and denied actions in this tenant, newest first." />
      {q.isPending && <Loading label="Loading audit events…" />}
      {q.isError && (
        <Alert>
          {q.error instanceof ApiError && q.error.status === 403
            ? "Only tenant admins and auditors can view the audit log."
            : "Could not load the audit log. Try again."}
        </Alert>
      )}
      {q.isSuccess && events.length === 0 && <EmptyState>No audit events yet.</EmptyState>}
      {events.length > 0 && (
        <div className="table-wrap">
          <table className="table">
            <caption className="visually-hidden">Audit events</caption>
            <thead>
              <tr>
                <th scope="col">Time</th>
                <th scope="col">Action</th>
                <th scope="col">Outcome</th>
                <th scope="col">Resource</th>
                <th scope="col">Actor</th>
              </tr>
            </thead>
            <tbody>
              {events.map((e) => (
                <tr key={e.id}>
                  <td>{new Date(e.occurred_at).toLocaleString()}</td>
                  <td>
                    <code>{e.action}</code>
                  </td>
                  <td>
                    <Badge tone={e.outcome === "success" ? "success" : "danger"}>{e.outcome}</Badge>
                  </td>
                  <td>{e.resource_type}</td>
                  <td>
                    <code title={e.actor_id ?? undefined}>{e.actor_id?.slice(0, 8) ?? "—"}</code>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {q.hasNextPage && (
        <div>
          <Button onClick={() => void q.fetchNextPage()} disabled={q.isFetchingNextPage}>
            Load older events
          </Button>
        </div>
      )}
    </div>
  );
}
