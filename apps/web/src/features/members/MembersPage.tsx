import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Link } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { TENANT_ROLE_LABEL, TENANT_ROLES } from "../../api/roles";
import type { TenantMembers, TenantRole } from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import {
  Alert,
  Badge,
  Button,
  Card,
  EmptyState,
  Loading,
  PageHeader,
  SelectField,
  TextField,
} from "../../design-system/components";

const message = (e: unknown, fallback: string) =>
  e instanceof ApiError ? e.message : fallback;
const day = (iso: string) =>
  new Date(iso).toLocaleDateString(undefined, {
    day: "numeric",
    month: "short",
    year: "numeric",
  });

/** Organisation members and invitations (TD-050). Admins only; everyone else sees why. */
export function MembersPage() {
  const { me, tenantId } = useTenant();
  const tenant = me.tenants.find((t) => t.id === tenantId);
  const title =
    tenant?.kind === "organization" ? `Members of ${tenant.name}` : "Members";
  return (
    <div className="stack">
      <PageHeader
        title={title}
        description="Who belongs to this organisation, their roles, and pending invitations."
      />
      {tenant?.kind === "personal" ? (
        <EmptyState>
          Your personal workspace is just for you. To work with other people,{" "}
          <Link to="/organisations/new">create an organisation</Link>.
        </EmptyState>
      ) : tenant?.role !== "tenant_admin" ? (
        <Alert>
          Only organisation admins can manage members. Your role:{" "}
          {TENANT_ROLE_LABEL[tenant?.role as TenantRole] ?? tenant?.role}.
        </Alert>
      ) : (
        <Members tenantId={tenantId} selfId={me.user_id} />
      )}
    </div>
  );
}

function Members({ tenantId, selfId }: { tenantId: string; selfId: string }) {
  const api = useApi();
  const qc = useQueryClient();
  const key = ["tenant-members", tenantId];
  const q = useQuery({
    queryKey: key,
    queryFn: () => api.listTenantMembers(tenantId),
  });
  const refresh = async (touchesSelf = false) => {
    await qc.invalidateQueries({ queryKey: key });
    if (touchesSelf) await qc.invalidateQueries({ queryKey: ["me"] });
  };
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<TenantRole>("researcher");
  const [confirming, setConfirming] = useState<string | null>(null);
  const [guest, setGuest] = useState(false);
  const [until, setUntil] = useState("");
  const features = useQuery({
    queryKey: ["features"],
    queryFn: () => api.getFeatures(),
    staleTime: 5 * 60_000,
  });
  const invite = useMutation({
    mutationFn: (v: { email: string; role: TenantRole }) =>
      guest ? api.inviteGuest(tenantId, v.email, v.role, new Date(`${until}T23:59:59Z`).toISOString()) : api.inviteMember(tenantId, v.email, v.role),
    onSuccess: async () => {
      setEmail("");
      setGuest(false);
      setUntil("");
      await refresh();
    },
  });
  const change = useMutation({
    mutationFn: (v: { userId: string; role: TenantRole }) =>
      api.setTenantMemberRole(tenantId, v.userId, v.role),
    onSettled: (_d, _e, v) => refresh(v.userId === selfId),
  });
  const remove = useMutation({
    mutationFn: (userId: string) => api.removeTenantMember(tenantId, userId),
    onSuccess: (_d, userId) => {
      setConfirming(null);
      return refresh(userId === selfId);
    },
  });
  const withdraw = useMutation({
    mutationFn: (e: string) => api.revokeInvitation(tenantId, e),
    onSettled: () => refresh(),
  });
  const error = [change.error, remove.error, withdraw.error].find(Boolean);

  function onInvite(e: FormEvent) {
    e.preventDefault();
    if (email.trim() && (!guest || until)) invite.mutate({ email: email.trim(), role });
  }

  if (q.isPending) return <Loading label="Loading members…" />;
  if (q.isError)
    return (
      <Alert>{message(q.error, "Could not load members. Try again.")}</Alert>
    );
  const data: TenantMembers = q.data;
  return (
    <>
      <Card title="Invite someone">
        <form className="form" onSubmit={onInvite} aria-label="Invite someone">
          <h2>Invite someone</h2>
          <TextField
            label="Email address"
            type="email"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
            required
          />
          <SelectField
            label="Role"
            value={role}
            onChange={(e) => setRole(e.target.value as TenantRole)}
          >
            {TENANT_ROLES.map((r) => (
              <option key={r} value={r}>
                {TENANT_ROLE_LABEL[r]}
              </option>
            ))}
          </SelectField>
          <label>
            <input type="checkbox" checked={guest} onChange={(e) => setGuest(e.target.checked)} /> Guest (an outside collaborator whose access ends)
          </label>
          {guest && (
            <TextField label="Guest access ends on" type="date" value={until} onChange={(e) => setUntil(e.target.value)} required />
          )}
          <p className="field-hint">
            They join the next time they sign in with this email address, once
            their identity provider has verified it. Invitations expire after 14
            days.
          </p>
          <div>
            <Button
              type="submit"
              variant="primary"
              disabled={invite.isPending || !email.trim()}
            >
              Send invitation
            </Button>
          </div>
          {invite.isSuccess && (
            <p role="status" className="meta">
              {features.data?.invitation_emails
                ? "Invitation recorded. They will get an email asking them to sign in."
                : "Invitation recorded. Let them know to sign in with that email address."}
            </p>
          )}
          {invite.isError && (
            <Alert>
              {message(
                invite.error,
                "Could not send the invitation. Try again.",
              )}
            </Alert>
          )}
        </form>
      </Card>

      <Card title="Members">
        <h2>Members</h2>
        <div className="table-wrap">
          <table className="table">
            <caption className="visually-hidden">Members</caption>
            <thead>
              <tr>
                <th scope="col">Member</th>
                <th scope="col">Role</th>
                <th scope="col">Joined</th>
                <th scope="col">Remove</th>
              </tr>
            </thead>
            <tbody>
              {data.members.map((m) => {
                const who = m.display_name ?? m.email ?? m.user_id;
                const you = m.user_id === selfId;
                return (
                  <tr key={m.user_id}>
                    <th scope="row">
                      {who}
                      {you && " (you)"}
                      {m.email && m.display_name && (
                        <div className="meta">{m.email}</div>
                      )}
                      <div>
                        {m.is_owner && <Badge>Owner</Badge>} {m.is_guest && <Badge>Guest</Badge>}{" "}
                        {m.source === "support" && <Badge tone="danger">Support (read-only)</Badge>}{" "}
                        {m.valid_until && <span className="meta">Access ends {day(m.valid_until)}</span>}
                      </div>
                      {m.source === "sso" && (
                        <div>
                          <Badge>From SSO</Badge>{" "}
                          <span className="meta">
                            Sign-in may set this role again.
                          </span>
                        </div>
                      )}
                    </th>
                    <td>
                      <SelectField
                        label={`Role for ${who}`}
                        value={m.role}
                        disabled={change.isPending}
                        onChange={(e) =>
                          change.mutate({
                            userId: m.user_id,
                            role: e.target.value as TenantRole,
                          })
                        }
                      >
                        {TENANT_ROLES.map((r) => (
                          <option key={r} value={r}>
                            {TENANT_ROLE_LABEL[r]}
                          </option>
                        ))}
                      </SelectField>
                    </td>
                    <td>
                      {day(m.joined_at)}
                      <MemberAccess tenantId={tenantId} member={m} who={who} others={data.members.filter((o) => o.user_id !== m.user_id)} onChanged={() => refresh(m.user_id === selfId)} />
                    </td>
                    <td>
                      {confirming === m.user_id ? (
                        <span className="brand-row">
                          <Button
                            variant="primary"
                            onClick={() => remove.mutate(m.user_id)}
                            disabled={remove.isPending}
                          >
                            Confirm: remove {who}
                          </Button>
                          <Button onClick={() => setConfirming(null)}>
                            Keep
                          </Button>
                        </span>
                      ) : (
                        <Button onClick={() => setConfirming(m.user_id)}>
                          Remove {who}
                        </Button>
                      )}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
        {error && (
          <Alert>
            {message(error, "Could not change that member. Try again.")}
          </Alert>
        )}
      </Card>

      <Card title="Pending invitations">
        <h2>Pending invitations</h2>
        {data.invitations.length === 0 ? (
          <p className="meta">No pending invitations.</p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <caption className="visually-hidden">Pending invitations</caption>
              <thead>
                <tr>
                  <th scope="col">Email</th>
                  <th scope="col">Role</th>
                  <th scope="col">Expires</th>
                  <th scope="col">Withdraw</th>
                </tr>
              </thead>
              <tbody>
                {data.invitations.map((i) => (
                  <tr key={i.email}>
                    <th scope="row">{i.email}</th>
                    <td>{TENANT_ROLE_LABEL[i.role]}</td>
                    <td>{day(i.expires_at)}</td>
                    <td>
                      <Button
                        onClick={() => withdraw.mutate(i.email)}
                        disabled={withdraw.isPending}
                      >
                        Withdraw invitation for {i.email}
                      </Button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Card>
    </>
  );
}

type Member = TenantMembers["members"][number];

/** Owner, end date and offboarding for one member (AM-2.4, AM-5.4). */
function MemberAccess({ tenantId, member, who, others, onChanged }: { tenantId: string; member: Member; who: string; others: Member[]; onChanged: () => void }) {
  const api = useApi();
  const [end, setEnd] = useState("");
  const [successor, setSuccessor] = useState("");
  const [offboarding, setOffboarding] = useState(false);
  const owner = useMutation({ mutationFn: (v: boolean) => api.setMemberOwner(tenantId, member.user_id, v), onSuccess: onChanged });
  const expiry = useMutation({
    mutationFn: (v: string | null) => api.setMemberExpiry(tenantId, member.user_id, v ? new Date(`${v}T23:59:59Z`).toISOString() : null),
    onSuccess: () => {
      setEnd("");
      onChanged();
    },
  });
  const off = useMutation({
    mutationFn: () => api.offboardMember(tenantId, member.user_id, successor || null),
    onSuccess: () => {
      setOffboarding(false);
      onChanged();
    },
  });
  const err = [owner.error, expiry.error, off.error].find(Boolean);
  return (
    <div className="stack">
      {member.role === "tenant_admin" && (
        <Button type="button" onClick={() => owner.mutate(!member.is_owner)} disabled={owner.isPending}>
          {member.is_owner ? `Remove owner from ${who}` : `Make ${who} an owner`}
        </Button>
      )}
      <form
        className="form"
        aria-label={`End date for ${who}`}
        onSubmit={(e: FormEvent) => {
          e.preventDefault();
          if (end) expiry.mutate(end);
        }}
      >
        <TextField label={`Access ends for ${who}`} type="date" value={end} onChange={(e) => setEnd(e.target.value)} />
        <Button type="submit" disabled={!end || expiry.isPending}>Set end date</Button>
        {member.valid_until && <Button type="button" onClick={() => expiry.mutate(null)}>Clear end date</Button>}
      </form>
      {offboarding ? (
        <span>
          <SelectField label={`Who takes over ${who}'s projects`} value={successor} onChange={(e) => setSuccessor(e.target.value)}>
            <option value="">Nobody (they own none)</option>
            {others.map((o) => (
              <option key={o.user_id} value={o.user_id}>{o.email ?? o.user_id}</option>
            ))}
          </SelectField>
          <Button type="button" variant="primary" onClick={() => off.mutate()} disabled={off.isPending}>Confirm: offboard {who}</Button>{" "}
          <Button type="button" onClick={() => setOffboarding(false)}>Cancel</Button>
        </span>
      ) : (
        <Button type="button" onClick={() => setOffboarding(true)}>Offboard {who}</Button>
      )}
      {err && <Alert>{message(err, "Could not change that member. Try again.")}</Alert>}
    </div>
  );
}
