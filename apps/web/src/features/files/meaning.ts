import type { MeaningRole } from "../../api/schemas";

/** Labels for what a column means (US-5.3), shared by the column profile and the suggestions. */
export const MEANING_LABEL: Record<MeaningRole, string> = {
  identifier: "Identifier",
  date: "Date",
  measure: "Measure",
  category: "Category",
  flag: "Yes/no flag",
  contact: "Contact detail",
  text: "Free text",
  other: "Other",
};

export const meaningLabel = (role: string | undefined) =>
  role !== undefined && Object.hasOwn(MEANING_LABEL, role) ? MEANING_LABEL[role as MeaningRole] : "Other";

export const percent = (x: number) => `${Math.round(x * 100)}%`;
