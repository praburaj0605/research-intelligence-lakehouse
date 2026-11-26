import type { Sensitivity } from "../../api/schemas";

/** What each sensitivity label means and what it enforces (doc 04 §6, TD-031). */
export const SENSITIVITY: Record<Sensitivity, { label: string; effect: string }> = {
  public: { label: "Public", effect: "Publicly released data." },
  internal: { label: "Internal", effect: "Workspace members only, by their role." },
  confidential: { label: "Confidential", effect: "Downloads are recorded with this label." },
  sensitive: { label: "Sensitive", effect: "Can be analysed here but not downloaded; the copilot never sees example values or flagged columns." },
  restricted: { label: "Restricted", effect: "Cannot be downloaded and is never available to the AI copilot." },
};
