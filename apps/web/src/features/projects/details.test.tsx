import { QueryClient } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "../../App";
import { fakeApi, T1, W1 } from "../../test/fakeApi";

afterEach(() => window.history.replaceState(null, "", "/"));

const open = (api: ReturnType<typeof fakeApi>, id: string) => {
  window.history.replaceState(null, "", `/projects/${id}`);
  render(
    <App
      api={api}
      queryClient={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    />,
  );
};

describe("Editing project details (US-3.1)", () => {
  it("edits title, description, domain, questions and tags", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, {
      title: "Cohort",
      tags: ["pilot"],
    });
    open(api, p.id);
    await userEvent.click(
      await screen.findByRole("button", { name: "Edit details" }),
    );
    const form = screen.getByRole("form", { name: "Edit project details" });
    expect(within(form).getByLabelText("Tags")).toHaveValue("pilot");
    await userEvent.clear(within(form).getByLabelText("Title"));
    await userEvent.type(within(form).getByLabelText("Title"), "Cohort 2026");
    await userEvent.type(
      within(form).getByLabelText("Description"),
      "Readmissions",
    );
    await userEvent.type(within(form).getByLabelText("Domain"), "Health");
    await userEvent.type(
      within(form).getByLabelText("Research questions"),
      "Who is readmitted?{enter}{enter}  Why?  ",
    );
    await userEvent.type(
      within(form).getByLabelText("Tags"),
      ", hospital, pilot",
    );
    await userEvent.click(
      within(form).getByRole("button", { name: "Save details" }),
    );

    expect(
      await screen.findByRole("heading", { name: "Cohort 2026" }),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("form", { name: "Edit project details" }),
    ).not.toBeInTheDocument();
    expect(p).toMatchObject({
      description: "Readmissions",
      domain: "Health",
      questions: ["Who is readmitted?", "Why?"],
      tags: ["pilot", "hospital"],
    });
    expect(screen.getByText("Why?")).toBeInTheDocument();
  });

  it("explains a refusal and hides editing on archived projects", async () => {
    const api = fakeApi();
    const p = await api.createProject(T1, W1, { title: "Cohort" });
    api.projectEditForbidden = true;
    open(api, p.id);
    await userEvent.click(
      await screen.findByRole("button", { name: "Edit details" }),
    );
    await userEvent.click(screen.getByRole("button", { name: "Save details" }));
    expect(
      await screen.findByText(
        "Your role in this project does not allow changing its details.",
      ),
    ).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    await userEvent.click(
      screen.getByRole("button", { name: "Archive project" }),
    );
    expect(
      await screen.findByText("This project is archived and read-only."),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Edit details" }),
    ).not.toBeInTheDocument();
  });
});
