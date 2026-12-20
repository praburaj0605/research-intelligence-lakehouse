import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Badge, Button, Card, EmptyState, Loading, PageHeader, SelectField, TextField } from "../../design-system/components";

const message = (e: unknown, fallback: string) => (e instanceof ApiError ? e.message : fallback);

/** Teams (AM-3): sets of members granted project access together. Admins only. */
export function TeamsPage() {
  const { me, tenantId } = useTenant();
  const tenant = me.tenants.find((t) => t.id === tenantId);
  return (
    <div className="stack">
      <PageHeader
        title="Teams"
        description="Group members so a project can be shared with them in one step. A team never gives more than a member's organisation role allows."
      />
      {tenant?.kind === "personal" ? (
        <EmptyState>Teams belong to organisations. Switch to an organisation to manage them.</EmptyState>
      ) : tenant?.role !== "tenant_admin" ? (
        <Alert>Only organisation admins can manage teams.</Alert>
      ) : (
        <Teams tenantId={tenantId} />
      )}
    </div>
  );
}

function Teams({ tenantId }: { tenantId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["teams", tenantId];
  const teams = useQuery({ queryKey: key, queryFn: () => api.listTeams(tenantId) });
  const [name, setName] = useState("");
  const create = useMutation({
    mutationFn: (n: string) => api.createTeam(tenantId, n),
    onSuccess: async () => {
      setName("");
      await qc.invalidateQueries({ queryKey: key });
    },
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.deleteTeam(tenantId, id),
    onSettled: () => qc.invalidateQueries({ queryKey: key }),
  });
  function onCreate(e: FormEvent) {
    e.preventDefault();
    if (name.trim()) create.mutate(name.trim());
  }
  if (teams.isPending) return <Loading label="Loading teams…" />;
  if (teams.isError) return <Alert>{message(teams.error, "Could not load teams. Try again.")}</Alert>;
  return (
    <>
      <Card title="New team">
        <form className="form" onSubmit={onCreate} aria-label="New team">
          <TextField label="Team name" value={name} onChange={(e) => setName(e.target.value)} />
          <Button type="submit" disabled={create.isPending}>Create team</Button>
          {create.isError && <Alert>{message(create.error, "Could not create the team.")}</Alert>}
        </form>
      </Card>
      {teams.data.length === 0 ? (
        <EmptyState>No teams yet.</EmptyState>
      ) : (
        teams.data.map((t) => (
          <TeamCard key={t.id} tenantId={tenantId} team={t} onDelete={() => remove.mutate(t.id)} />
        ))
      )}
      {remove.isError && <Alert>{message(remove.error, "Could not delete the team.")}</Alert>}
    </>
  );
}

function TeamCard({ tenantId, team, onDelete }: { tenantId: string; team: import("../../api/schemas").Team; onDelete: () => void }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["team-members", tenantId, team.id];
  const members = useQuery({ queryKey: key, queryFn: () => api.listTeamMembers(tenantId, team.id) });
  const org = useQuery({ queryKey: ["tenant-members", tenantId], queryFn: () => api.listTenantMembers(tenantId) });
  const [pick, setPick] = useState("");
  const refresh = async () => {
    await qc.invalidateQueries({ queryKey: key });
    await qc.invalidateQueries({ queryKey: ["teams", tenantId] });
  };
  const add = useMutation({ mutationFn: (u: string) => api.addTeamMember(tenantId, team.id, u), onSuccess: refresh });
  const drop = useMutation({ mutationFn: (u: string) => api.removeTeamMember(tenantId, team.id, u), onSuccess: refresh });
  const inTeam = new Set((members.data ?? []).map((m) => m.user_id));
  const candidates = (org.data?.members ?? []).filter((m) => !inTeam.has(m.user_id));
  const idp = team.source === "idp";
  return (
    <Card title={team.name}>
      <section aria-label={`Team ${team.name}`}>
        <p>
          <Badge>{idp ? `Identity provider: ${team.external_group ?? ""}` : "Local"}</Badge> {team.member_count} member
          {team.member_count === 1 ? "" : "s"}
        </p>
        <ul>
          {(members.data ?? []).map((m) => (
            <li key={m.user_id}>
              {m.email ?? m.display_name ?? m.user_id}{" "}
              {!idp && (
                <Button type="button" onClick={() => drop.mutate(m.user_id)} aria-label={`Remove ${m.email ?? m.user_id} from ${team.name}`}>
                  Remove
                </Button>
              )}
            </li>
          ))}
        </ul>
        {idp ? (
          <p>Membership follows the identity provider's group and changes at each sign-in.</p>
        ) : (
          <form
            className="form"
            aria-label={`Add to ${team.name}`}
            onSubmit={(e) => {
              e.preventDefault();
              if (pick) add.mutate(pick, { onSuccess: () => setPick("") });
            }}
          >
            <SelectField label={`Add a member to ${team.name}`} value={pick} onChange={(e) => setPick(e.target.value)}>
              <option value="">Choose a member…</option>
              {candidates.map((m) => (
                <option key={m.user_id} value={m.user_id}>{m.email ?? m.user_id}</option>
              ))}
            </SelectField>
            <Button type="submit" disabled={!pick}>Add member</Button>
          </form>
        )}
        {(add.isError || drop.isError) && <Alert>{message(add.error ?? drop.error, "Could not change the team.")}</Alert>}
        <Button type="button" onClick={onDelete}>Delete team</Button>
      </section>
    </Card>
  );
}
