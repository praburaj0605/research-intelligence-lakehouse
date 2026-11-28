import { QueryClient } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

function open(api: ReturnType<typeof fakeApi>, path: string) {
  window.history.replaceState(null, "", path);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
}

async function addConnection(host: string) {
  const form = await screen.findByRole("form", { name: "Add a connection" });
  await userEvent.type(within(form).getByLabelText("Name"), `Registry ${host}`);
  await userEvent.selectOptions(within(form).getByLabelText("Source type"), "mysql");
  expect(within(form).getByLabelText("Port")).toHaveValue(3306);
  await userEvent.type(within(form).getByLabelText("Host"), host);
  await userEvent.type(within(form).getByLabelText("Database name"), "registry");
  await userEvent.type(within(form).getByLabelText("Username"), "reader");
  await userEvent.type(within(form).getByLabelText("Password"), "s3cret");
  await userEvent.click(within(form).getByRole("button", { name: "Add connection" }));
}

describe("Database connections (admins)", () => {
  it("adds, tests, edits without revealing the password, and removes after confirming", async () => {
    const api = fakeApi();
    open(api, "/settings");
    await addConnection("db.uni.example");
    expect(await screen.findByText("Registry db.uni.example")).toBeInTheDocument();
    expect(screen.getByText(/reader@db\.uni\.example:3306\/registry/)).toBeInTheDocument();
    expect(document.body.textContent).not.toContain("s3cret");
    expect(api.connections[0]).toMatchObject({ kind: "mysql", tls: "verify_full", password: "s3cret" });

    await userEvent.click(screen.getByRole("button", { name: "Test Registry db.uni.example" }));
    expect(await screen.findByText("Connected. 2 tables or views can be read.")).toBeInTheDocument();
    expect(await screen.findByText("Last test passed")).toBeInTheDocument();

    // Editing keeps the password unless a new one is typed.
    await userEvent.click(screen.getByRole("button", { name: "Edit Registry db.uni.example" }));
    const edit = screen.getByRole("form", { name: "Edit connection" });
    expect(within(edit).getByLabelText("Password")).toHaveValue("");
    await userEvent.clear(within(edit).getByLabelText("Database name"));
    await userEvent.type(within(edit).getByLabelText("Database name"), "registry2");
    await userEvent.click(within(edit).getByRole("button", { name: "Save connection" }));
    await waitFor(() => expect(api.connections[0]).toMatchObject({ database_name: "registry2", password: "s3cret" }));

    await userEvent.click(await screen.findByRole("button", { name: "Remove Registry db.uni.example" }));
    expect(api.connections).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Confirm: remove Registry db.uni.example and stop its imports" }));
    expect(await screen.findByText("No connections yet.")).toBeInTheDocument();
  });

  it("shows why a private address is refused", async () => {
    open(fakeApi(), "/settings");
    await addConnection("10.0.0.5");
    await userEvent.click(await screen.findByRole("button", { name: "Test Registry 10.0.0.5" }));
    expect(await screen.findByText(/Could not connect: 10\.0\.0\.5 resolves to a private or reserved address/)).toBeInTheDocument();
    expect(await screen.findByText("Last test failed")).toBeInTheDocument();
  });
});

describe("Iceberg catalog connections (EN-2.1)", () => {
  it("asks for the catalog's path, warehouse and credentials instead of a database login", async () => {
    const api = fakeApi();
    open(api, "/settings");
    const form = await screen.findByRole("form", { name: "Add a connection" });
    expect(within(form).queryByLabelText("URL path")).not.toBeInTheDocument();
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "iceberg_rest");
    expect(within(form).getByLabelText("Port")).toHaveValue(443);
    await userEvent.type(within(form).getByLabelText("Name"), "Partner lake");
    await userEvent.type(within(form).getByLabelText("Host"), "acme.snowflakecomputing.com");
    await userEvent.type(within(form).getByLabelText("URL path"), "/polaris/api/catalog");
    await userEvent.type(within(form).getByLabelText("Warehouse"), "research");
    expect(within(form).getByLabelText("Client ID")).not.toBeRequired();
    await userEvent.type(within(form).getByLabelText("Client ID"), "abc");
    await userEvent.type(within(form).getByLabelText("OAuth scope"), "PRINCIPAL_ROLE:ALL");
    await userEvent.type(within(form).getByLabelText("Client secret or token"), "s3cret");
    await userEvent.click(within(form).getByRole("button", { name: "Add connection" }));
    expect(await screen.findByText(/acme\.snowflakecomputing\.com:443\/polaris\/api\/catalog · warehouse research/)).toBeInTheDocument();
    expect(api.connections[0]).toMatchObject({ kind: "iceberg_rest", path: "/polaris/api/catalog", oauth_scope: "PRINCIPAL_ROLE:ALL", username: "abc" });

    // Editing keeps the catalog fields; switching to a database clears them.
    await userEvent.click(screen.getByRole("button", { name: "Edit Partner lake" }));
    const edit = screen.getByRole("form", { name: "Edit connection" });
    expect(within(edit).getByLabelText("URL path")).toHaveValue("/polaris/api/catalog");
    await userEvent.selectOptions(within(edit).getByLabelText("Source type"), "postgres");
    expect(within(edit).queryByLabelText("OAuth scope")).not.toBeInTheDocument();
    expect(within(edit).getByLabelText("Username")).toBeRequired();
    await userEvent.clear(within(edit).getByLabelText("Port"));
    await userEvent.type(within(edit).getByLabelText("Port"), "5432");
    await userEvent.click(within(edit).getByRole("button", { name: "Save connection" }));
    await waitFor(() => expect(api.connections[0]).toMatchObject({ kind: "postgres", path: "", oauth_scope: "", password: "s3cret" }));
  });
});

describe("Snowflake (EN-2.3)", () => {
  it("asks for the account, warehouse and a key or token, always over TLS", async () => {
    const api = fakeApi();
    open(api, "/settings");
    const form = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "snowflake");
    expect(within(form).queryByLabelText("Encryption")).not.toBeInTheDocument();
    await userEvent.type(within(form).getByLabelText("Name"), "Warehouse");
    await userEvent.type(within(form).getByLabelText("Account host"), "uni-research.snowflakecomputing.com");
    await userEvent.type(within(form).getByLabelText("Database"), "RESEARCH");
    await userEvent.type(within(form).getByLabelText("User"), "LOADER");
    await userEvent.type(within(form).getByLabelText("Warehouse"), "WH_XS");
    await userEvent.type(within(form).getByLabelText("Private key (PEM) or access token"), "pat-1");
    await userEvent.click(within(form).getByRole("button", { name: "Add connection" }));
    await waitFor(() => expect(api.connections[0]).toMatchObject({ kind: "snowflake", port: 443, tls: "verify_full", warehouse: "WH_XS", role_name: "" }));

    // Switching to another kind drops the Snowflake fields.
    const next = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(next).getByLabelText("Source type"), "postgres");
    expect(within(next).queryByLabelText("Warehouse")).not.toBeInTheDocument();
  });
});

describe("Databricks and BigQuery (EN-2.4)", () => {
  it("asks Databricks for a SQL warehouse and BigQuery only for a project and key", async () => {
    const api = fakeApi();
    open(api, "/settings");
    const form = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "databricks");
    expect(within(form).queryByLabelText("Role")).not.toBeInTheDocument();
    expect(within(form).queryByLabelText("Encryption")).not.toBeInTheDocument();
    await userEvent.type(within(form).getByLabelText("Name"), "Lakehouse");
    await userEvent.type(within(form).getByLabelText("Workspace host"), "adb-1.azuredatabricks.net");
    await userEvent.type(within(form).getByLabelText("Catalog"), "main");
    await userEvent.type(within(form).getByLabelText("SQL warehouse ID"), "abc123");
    await userEvent.type(within(form).getByLabelText("Access token or client secret"), "dapi-1");
    await userEvent.click(within(form).getByRole("button", { name: "Add connection" }));
    await waitFor(() => expect(api.connections[0]).toMatchObject({ kind: "databricks", port: 443, warehouse: "abc123", role_name: "", username: "" }));
    expect(await screen.findByText("adb-1.azuredatabricks.net · main")).toBeInTheDocument();

    const next = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(next).getByLabelText("Source type"), "bigquery");
    expect(within(next).queryByLabelText("Host")).not.toBeInTheDocument();
    expect(within(next).queryByLabelText("SQL warehouse ID")).not.toBeInTheDocument();
    await userEvent.type(within(next).getByLabelText("Name"), "Warehouse BQ");
    await userEvent.type(within(next).getByLabelText("Project ID"), "uni-research");
    await userEvent.type(within(next).getByLabelText("Service account key (JSON)"), "key-json");
    await userEvent.click(within(next).getByRole("button", { name: "Add connection" }));
    await waitFor(() => expect(api.connections[1]).toMatchObject({ kind: "bigquery", host: "bigquery.googleapis.com", warehouse: "" }));
  });
});

describe("On-premises agents (EN-1.4)", () => {
  it("creates an agent, shows its token once, and connects Oracle through it without credentials", async () => {
    const api = fakeApi();
    open(api, "/settings");
    // Oracle needs an agent: until there is one, the connection cannot be added.
    const form = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "oracle");
    expect(within(form).getByText(/read through an on-premises agent/)).toBeInTheDocument();
    expect(within(form).getByRole("button", { name: "Add connection" })).toBeDisabled();

    const agentForm = screen.getByRole("form", { name: "New agent" });
    await userEvent.type(within(agentForm).getByLabelText("Agent name"), "Data centre");
    await userEvent.click(within(agentForm).getByRole("button", { name: "Create agent" }));
    expect(await screen.findByText("rdl_agent_TOKEN-shown-once")).toBeInTheDocument();
    expect(within(screen.getByRole("list", { name: "On-premises agents" })).getByText(/last called in never/)).toBeInTheDocument();

    // With an agent, Oracle goes through it; host, login and password are not asked for.
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "postgres");
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "oracle");
    expect(within(form).getByLabelText("Where the database is")).toHaveDisplayValue("Inside our network, through Data centre");
    expect(within(form).queryByLabelText("Host")).not.toBeInTheDocument();
    expect(within(form).queryByLabelText("Password")).not.toBeInTheDocument();
    await userEvent.type(within(form).getByLabelText("Name"), "Clinical DW");
    expect(within(form).getByText(/in a source named exactly like this connection: “Clinical DW”/)).toBeInTheDocument();
    await userEvent.click(within(form).getByRole("button", { name: "Add connection" }));
    await waitFor(() => expect(api.connections[0]).toMatchObject({ kind: "oracle", agent_id: api.agents[0]?.id, host: "", username: "", password: "" }));
    expect(await screen.findByText(/Through Data centre · tables reported not yet/)).toBeInTheDocument();

    // A database the platform can reach can still be added directly.
    const next = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(next).getByLabelText("Source type"), "postgres");
    expect(within(next).getByLabelText("Where the database is")).toHaveDisplayValue("Reachable from this platform");
    expect(within(next).getByLabelText("Host")).toBeInTheDocument();

    // The agent cannot be deleted while a connection goes through it.
    await userEvent.click(screen.getByRole("button", { name: "Delete Data centre" }));
    await userEvent.click(screen.getByRole("button", { name: "Confirm: delete Data centre" }));
    expect(await screen.findByText(/1 connection\(s\) go through this agent/)).toBeInTheDocument();
  });
});

describe("Migration assistant (EN-2.5)", () => {
  const conn = { id: "00000000-0000-4000-8000-000000002000", name: "Registry", kind: "postgres" as const, host: "db.uni.example", port: 5432, database_name: "reg", username: "r", path: "", oauth_scope: "", warehouse: "", role_name: "", tls: "verify_full" as const, password: "x", agent_id: null, agent_tables_at: null, last_tested_at: null, last_test_error: null, created_at: "", updated_at: "" };

  it("checks several tables first, then imports them", async () => {
    const api = fakeApi();
    api.connections.push(conn);
    const p = await api.createProject(T1, W1, { title: "Cohort" });
    open(api, `/projects/${p.id}`);
    await userEvent.selectOptions(await screen.findByLabelText("Connection"), "Registry");
    const many = await screen.findByRole("group", { name: "Several tables at once" });
    await userEvent.click(within(many).getByLabelText("public.students"));
    await userEvent.click(within(many).getByLabelText("public.visits"));
    await userEvent.click(within(many).getByRole("button", { name: "Check 2 tables" }));
    const checked = await within(many).findByRole("list", { name: "Check results" });
    expect(within(checked).getAllByRole("listitem").map((l) => l.textContent)).toEqual(["public.students: can be read", "public.visits: can be read"]);
    expect(api.imports).toHaveLength(0);
    await userEvent.click(within(many).getByRole("button", { name: "Import 2 tables" }));
    expect(await within(many).findByRole("list", { name: "Import results" })).toHaveTextContent("public.visits: import started");
    expect(api.imports.map((i) => `${i.source_schema}.${i.source_table}`)).toEqual(["public.students", "public.visits"]);
    expect(await screen.findByRole("listitem", { name: "Import of public.visits" })).toBeInTheDocument();
  });

  it("compares an import with its source", async () => {
    const api = fakeApi();
    api.connections.push(conn);
    const p = await api.createProject(T1, W1, { title: "Cohort" });
    api.imports.push({ id: crypto.randomUUID(), project_id: p.id, connection_id: conn.id, source_schema: "public", source_table: "students", mode: "full", cursor_column: null, cursor_value: null, refresh_hours: null, next_run_at: null, table_id: crypto.randomUUID(), last_status: "succeeded", last_error: null, last_run_at: null, last_row_count: 3, created_by: "u1", created_at: "" });
    api.sourceRows = 5;
    open(api, `/projects/${p.id}`);
    await userEvent.click(await screen.findByRole("button", { name: "Check public.students against the source" }));
    expect(await screen.findByText("Differs from the source: 5 rows there, 3 here; columns that differ: name. Re-import to catch up.")).toBeInTheDocument();
    api.sourceRows = 3;
    await userEvent.click(screen.getByRole("button", { name: "Check public.students against the source" }));
    expect(await screen.findByText(/^Matches the source: 3 rows/)).toBeInTheDocument();
  });
});

describe("File connections (EN-2.2)", () => {
  it("asks only for what each storage needs", async () => {
    const api = fakeApi();
    open(api, "/settings");
    const form = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(form).getByLabelText("Source type"), "azure_files");
    expect(within(form).queryByLabelText("Host")).not.toBeInTheDocument();
    expect(within(form).queryByLabelText("Encryption")).not.toBeInTheDocument();
    await userEvent.type(within(form).getByLabelText("Name"), "Lab lake");
    await userEvent.type(within(form).getByLabelText("Folder"), "/curated");
    await userEvent.type(within(form).getByLabelText("Container"), "research");
    await userEvent.type(within(form).getByLabelText("Storage account"), "UniLake");
    await userEvent.type(within(form).getByLabelText("Account key"), "a2V5");
    await userEvent.click(within(form).getByRole("button", { name: "Add connection" }));
    expect(await screen.findByText(/unilake\.blob\.core\.windows\.net · research\/curated/)).toBeInTheDocument();
    expect(api.connections[0]).toMatchObject({ kind: "azure_files", host: "unilake.blob.core.windows.net", port: 443, tls: "verify_full", username: "UniLake", path: "/curated" });

    const next = await screen.findByRole("form", { name: "Add a connection" });
    await userEvent.selectOptions(within(next).getByLabelText("Source type"), "gcs_files");
    expect(within(next).queryByLabelText("Username")).not.toBeInTheDocument();
    expect(within(next).getByLabelText("Service account key (JSON)")).toBeRequired();
    await userEvent.selectOptions(within(next).getByLabelText("Source type"), "s3_files");
    expect(within(next).getByLabelText("Endpoint host")).toBeRequired();
    expect(within(next).getByLabelText("Access key ID")).toBeRequired();
  });
});

describe("Importing a table into a project", () => {
  it("imports a table, schedules it, re-imports and stops after confirming", async () => {
    const api = fakeApi();
    api.connections.push({ id: "00000000-0000-4000-8000-000000002000", name: "Registry", kind: "postgres", host: "db.uni.example", port: 5432, database_name: "reg", username: "r", path: "", oauth_scope: "", warehouse: "", role_name: "", tls: "verify_full", password: "x", agent_id: null, agent_tables_at: null, last_tested_at: null, last_test_error: null, created_at: "", updated_at: "" });
    const p = await api.createProject(T1, W1, { title: "Cohort" });
    open(api, `/projects/${p.id}`);
    const form = await screen.findByRole("form", { name: "Import a table" });
    await userEvent.selectOptions(within(form).getByLabelText("Connection"), "Registry");
    await userEvent.selectOptions(await within(form).findByLabelText("Table"), "public.students");
    await userEvent.selectOptions(within(form).getByLabelText("Each time it runs"), "incremental");
    const cursor = within(form).getByLabelText("Column that tells new rows apart");
    expect(within(cursor).getAllByRole("option").map((o) => o.textContent)).toEqual(["Choose a column", "id (bigint)", "updated_at (timestamp with time zone)"]);
    expect(within(form).getByRole("button", { name: "Import table" })).toBeDisabled();
    await userEvent.selectOptions(cursor, "updated_at");
    await userEvent.selectOptions(within(form).getByLabelText("Refresh"), "Every day");
    await userEvent.click(within(form).getByRole("button", { name: "Import table" }));

    const item = await screen.findByRole("listitem", { name: "Import of public.students" });
    expect(api.imports[0]).toMatchObject({ source_schema: "public", source_table: "students", mode: "incremental", cursor_column: "updated_at", refresh_hours: 24 });
    expect(within(item).getByText(/New rows only, by updated_at/)).toHaveTextContent(/Every day/);

    await userEvent.selectOptions(within(item).getByLabelText("Schedule for public.students"), "Only when I ask");
    await waitFor(() => expect(api.imports[0]?.refresh_hours).toBeNull());
    await userEvent.click(within(item).getByRole("button", { name: "Re-import public.students now" }));
    await waitFor(() => expect(api.imports[0]?.last_status).toBe("running"));
    expect(await within(await screen.findByRole("listitem", { name: "Import of public.students" })).findByText("Running")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Stop importing public.students" }));
    expect(api.imports).toHaveLength(1);
    await userEvent.click(screen.getByRole("button", { name: "Confirm: stop importing public.students" }));
    expect(await screen.findByText("Nothing imported from a database yet.")).toBeInTheDocument();
  });

  it("points to Workspace settings when there are no connections", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Cohort" });
    open(api, `/projects/${p.id}`);
    expect(await screen.findByText(/An organisation admin can add one in Workspace settings/)).toBeInTheDocument();
  });
});
