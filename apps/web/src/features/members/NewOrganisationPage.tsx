import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useNavigate } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button, Card, PageHeader, TextField } from "../../design-system/components";

/** Create an organisation (TD-050): a shared workspace whose creator is its admin. */
export function NewOrganisationPage() {
  const api = useApi();
  const qc = useQueryClient();
  const navigate = useNavigate();
  const { setTenantId } = useTenant();
  const [name, setName] = useState("");
  const create = useMutation({
    mutationFn: (n: string) => api.createTenant(n),
    onSuccess: async (t) => {
      await qc.invalidateQueries({ queryKey: ["me"] });
      setTenantId(t.id);
      navigate("/members");
    },
  });
  function onSubmit(e: FormEvent) {
    e.preventDefault();
    if (name.trim()) create.mutate(name.trim());
  }
  return (
    <div className="stack">
      <PageHeader title="New organisation" description="A shared workspace for a lab, department or institution. You become its admin and can invite people." />
      <Card title="New organisation">
        <form className="form" onSubmit={onSubmit} aria-label="New organisation">
          <TextField label="Organisation name" value={name} onChange={(e) => setName(e.target.value)} maxLength={200} required />
          <div>
            <Button type="submit" variant="primary" disabled={create.isPending || !name.trim()}>
              Create organisation
            </Button>
          </div>
          {create.isError && <Alert>{create.error instanceof ApiError ? create.error.message : "Could not create the organisation. Try again."}</Alert>}
        </form>
      </Card>
    </div>
  );
}
