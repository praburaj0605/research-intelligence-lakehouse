import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type FormEvent } from "react";
import { ApiError } from "../../api/client";
import { useApi } from "../../api/context";
import type { Project } from "../../api/schemas";
import { useTenant } from "../../app/tenant-context";
import { Alert, Button, TextField } from "../../design-system/components";

const lines = (s: string) =>
  s
    .split("\n")
    .map((l) => l.trim())
    .filter(Boolean);
const tagList = (s: string) => [
  ...new Set(
    s
      .split(",")
      .map((t) => t.trim())
      .filter(Boolean),
  ),
];

/** US-3.1: edit a project's title, description, domain, questions and tags. */
export function DetailsEditor({
  project,
  onDone,
}: {
  project: Project;
  onDone: () => void;
}) {
  const api = useApi();
  const qc = useQueryClient();
  const { tenantId } = useTenant();
  const [title, setTitle] = useState(project.title);
  const [description, setDescription] = useState(project.description);
  const [domain, setDomain] = useState(project.domain);
  const [questions, setQuestions] = useState(project.questions.join("\n"));
  const [tags, setTags] = useState(project.tags.join(", "));
  const descId = useId();
  const questionsId = useId();
  const save = useMutation({
    mutationFn: () =>
      api.updateProject(tenantId, project.id, {
        title,
        description,
        domain,
        questions: lines(questions),
        tags: tagList(tags),
      }),
    onSuccess: async (p) => {
      qc.setQueryData(["project", tenantId, project.id], p);
      await qc.invalidateQueries({ queryKey: ["projects"] });
      onDone();
    },
  });
  const error =
    save.error instanceof ApiError && save.error.status === 403
      ? "Your role in this project does not allow changing its details."
      : save.error instanceof ApiError
        ? save.error.message
        : "Could not save the details. Try again.";
  return (
    <form
      className="form"
      aria-label="Edit project details"
      onSubmit={(e: FormEvent) => (e.preventDefault(), save.mutate())}
    >
      <TextField
        label="Title"
        value={title}
        onChange={(e) => setTitle(e.target.value)}
        required
        maxLength={300}
      />
      <div className="field">
        <label htmlFor={descId}>Description</label>
        <textarea
          id={descId}
          className="input"
          rows={3}
          maxLength={20000}
          value={description}
          onChange={(e) => setDescription(e.target.value)}
        />
      </div>
      <TextField
        label="Domain"
        value={domain}
        onChange={(e) => setDomain(e.target.value)}
        maxLength={200}
        hint="For example: Health, Education."
      />
      <div className="field">
        <label htmlFor={questionsId}>Research questions</label>
        <textarea
          id={questionsId}
          className="input"
          rows={4}
          value={questions}
          onChange={(e) => setQuestions(e.target.value)}
          aria-describedby={`${questionsId}-hint`}
        />
        <span id={`${questionsId}-hint`} className="field-hint">
          One question per line.
        </span>
      </div>
      <TextField
        label="Tags"
        value={tags}
        onChange={(e) => setTags(e.target.value)}
        hint="Separate tags with commas."
      />
      <div>
        <Button
          type="submit"
          variant="primary"
          disabled={save.isPending || !title.trim()}
        >
          Save details
        </Button>{" "}
        <Button type="button" onClick={onDone} disabled={save.isPending}>
          Cancel
        </Button>
      </div>
      {save.isError && <Alert>{error}</Alert>}
    </form>
  );
}
