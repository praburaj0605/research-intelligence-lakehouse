import { useMutation, useQuery } from "@tanstack/react-query";
import { useParams } from "react-router";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import { Alert, Button, Loading, PageHeader } from "../../design-system/components";

/** A final report shared with the organisation (TD-067): read-only, in a sandbox that runs nothing. */
export function SharedReportPage() {
  const api = useApi();
  const { token = "" } = useParams();
  const html = useQuery({
    queryKey: ["shared-report", token],
    queryFn: async () => (await api.openSharedReport(token, "html")).text(),
    retry: false,
  });
  const pdf = useMutation({
    mutationFn: async () => {
      const url = URL.createObjectURL(await api.openSharedReport(token, "pdf"));
      const a = document.createElement("a");
      a.href = url;
      a.download = "report.pdf";
      a.click();
      URL.revokeObjectURL(url);
    },
  });
  return (
    <div className="stack">
      <PageHeader
        title="Shared report"
        description="A final report shared with your organisation. It is read-only and cannot change."
        actions={
          html.isSuccess && (
            <Button onClick={() => pdf.mutate()} disabled={pdf.isPending}>
              Download PDF
            </Button>
          )
        }
      />
      {html.isPending && <Loading label="Opening the report…" />}
      {html.isError && <Alert>{html.error instanceof ApiError ? html.error.message : "Could not open the report."}</Alert>}
      {pdf.isError && <Alert>Could not download the PDF. Try again.</Alert>}
      {html.isSuccess && (
        <iframe title="Shared report" sandbox="" srcDoc={html.data} style={{ width: "100%", minHeight: "40rem", border: "1px solid var(--color-border)" }} />
      )}
    </div>
  );
}
