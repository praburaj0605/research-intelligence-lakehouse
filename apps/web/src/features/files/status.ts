import type { DatasetFile } from "../../api/schemas";

export function statusTone(s: DatasetFile["status"]): "neutral" | "success" | "danger" {
  return s === "ready" ? "success" : s === "rejected" || s === "failed" ? "danger" : "neutral";
}

export const STATUS_LABEL: Record<DatasetFile["status"], string> = {
  quarantined: "Scanning",
  processing: "Processing",
  ready: "Ready",
  rejected: "Rejected",
  failed: "Failed",
};
