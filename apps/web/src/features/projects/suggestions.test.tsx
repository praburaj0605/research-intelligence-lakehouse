import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import type { Suggestion } from "../../api/schemas";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

const TS = "00000000-0000-4000-8000-000000000001";
const TV = "00000000-0000-4000-8000-000000000002";

function suggestion(over: Partial<Suggestion>): Suggestion {
  const now = new Date().toISOString();
  return {
    id: crypto.randomUUID(),
    project_id: "",
    kind: "column_meaning",
    subject_key: crypto.randomUUID(),
    proposal: {},
    confidence: 0.85,
    evidence: [],
    status: "proposed",
    decision: null,
    decided_by: null,
    decided_at: null,
    created_at: now,
    updated_at: now,
    ...over,
  };
}

const SEED: Suggestion[] = [
  suggestion({
    kind: "join",
    subject_key: "join",
    confidence: 1,
    proposal: {
      left: { table_id: TV, table: "visits", column: "student_id" },
      right: { table_id: TS, table: "students", column: "student_id" },
      cardinality: "many_to_one",
    },
    evidence: ["the names match (student_id and student_id)", "100% of the distinct visits.student_id values appear in students.student_id"],
  }),
  suggestion({
    subject_key: "weight",
    proposal: { table_id: TS, table: "students", column: "weight_kg", role: "measure", unit: "kg" },
    evidence: ["the name gives the unit kg"],
  }),
  suggestion({
    subject_key: "email",
    confidence: 0.95,
    proposal: { table_id: TS, table: "students", column: "email", role: "contact", unit: null },
    evidence: ["100% of values look like email addresses"],
  }),
];

async function open(archived = false) {
  const api = fakeApi();
  api.suggestionSeed = SEED.map((s) => ({ ...s }));
  const p = await api.createProject(T1, W1, { title: "Attendance study" });
  if (archived) {
    await api.refreshSuggestions(T1, p.id);
    await api.archiveProject(T1, p.id);
  }
  window.history.replaceState(null, "", `/projects/${p.id}`);
  render(<App api={api} queryClient={new QueryClient({ defaultOptions: { queries: { retry: false } } })} />);
  return { api, p };
}

describe("Data suggestions", () => {
  it("finds suggestions, then accepts, rejects, corrects and undoes them", async () => {
    const { api } = await open();
    expect(await screen.findByText("No suggestions yet.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Find suggestions" }));

    const joins = await screen.findByRole("list", { name: "Joins" });
    expect(joins).toHaveTextContent("visits.student_id = students.student_id");
    expect(joins).toHaveTextContent("Many-to-one · 100% confidence");
    expect(within(joins).getByRole("list", { name: "Why: visits.student_id = students.student_id" })).toHaveTextContent(
      "100% of the distinct visits.student_id values appear",
    );
    const meanings = screen.getByRole("list", { name: "Column meanings" });
    expect(meanings).toHaveTextContent("Measure (kg) · 85% confidence");
    expect(meanings).toHaveTextContent("Contact detail");

    await userEvent.click(screen.getByRole("button", { name: "Accept visits.student_id = students.student_id" }));
    expect(await within(joins).findByText("Accepted")).toBeInTheDocument();
    expect(api.suggestions.find((s) => s.kind === "join")!.status).toBe("accepted");
    // Joins have no role or unit to correct.
    expect(screen.queryByRole("button", { name: /^Correct visits/ })).not.toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Reject students.email" }));
    expect(await screen.findByRole("button", { name: "Undo the decision on students.email" })).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Correct students.weight_kg" }));
    const form = screen.getByRole("form", { name: "Correct students.weight_kg" });
    expect(within(form).getByLabelText("Meaning")).toHaveValue("measure");
    await userEvent.clear(within(form).getByLabelText("Unit"));
    await userEvent.type(within(form).getByLabelText("Unit"), "g");
    await userEvent.click(within(form).getByRole("button", { name: "Save and accept" }));
    expect(await screen.findByText(/Measure \(g\) · 85% confidence · corrected/)).toBeInTheDocument();
    const weight = api.suggestions.find((s) => s.subject_key === "weight")!;
    expect(weight.status).toBe("accepted");
    expect(weight.decision).toMatchObject({ role: "measure", unit: "g" });

    // A refresh keeps every decision.
    await userEvent.click(screen.getByRole("button", { name: "Find suggestions" }));
    expect(await screen.findByText(/Measure \(g\)/)).toBeInTheDocument();
    expect(api.suggestions).toHaveLength(3);

    await userEvent.click(screen.getByRole("button", { name: "Undo the decision on students.email" }));
    expect(await screen.findByRole("button", { name: "Accept students.email" })).toBeInTheDocument();
    expect(api.suggestions.find((s) => s.subject_key === "email")!.status).toBe("proposed");
  });

  it("shows the server's reason when a decision is refused", async () => {
    const { api } = await open();
    api.decideSuggestion = async () => {
      throw new (await import("../../api/client")).ApiError(409, "conflict", "Resource is archived.");
    };
    await userEvent.click(await screen.findByRole("button", { name: "Find suggestions" }));
    await userEvent.click(await screen.findByRole("button", { name: "Reject students.email" }));
    expect(await screen.findByText("Resource is archived.")).toBeInTheDocument();
  });

  it("is read-only in an archived project", async () => {
    await open(true);
    expect(await screen.findByRole("list", { name: "Joins" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Find suggestions" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Accept / })).not.toBeInTheDocument();
  });
});
