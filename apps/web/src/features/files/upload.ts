// Resumable upload (US-4.1/4.4): split into parts, send each with retries,
// then complete. A failed part is simply re-sent; parts already stored are
// kept by the server.
import type { ApiClient } from "../../api/client";
import type { CompletedUpload } from "../../api/schemas";

export interface UploadOptions {
  partSize?: number;
  retries?: number;
  retryDelayMs?: number;
  onProgress?: (fraction: number) => void;
  signal?: AbortSignal;
}

export async function uploadFile(
  api: ApiClient,
  tenantId: string,
  projectId: string,
  file: File,
  opts: UploadOptions = {},
): Promise<CompletedUpload> {
  const { retries = 3, retryDelayMs = 1000, onProgress, signal } = opts;
  const session = await api.createUpload(tenantId, projectId, { file_name: file.name, size: file.size });
  const partSize = Math.min(opts.partSize ?? session.recommended_part_size, session.max_part_size);
  const parts = Math.max(1, Math.ceil(file.size / partSize));
  let sent = 0;
  onProgress?.(0);
  for (let n = 1; n <= parts; n++) {
    const chunk = file.slice((n - 1) * partSize, Math.min(n * partSize, file.size));
    for (let attempt = 0; ; attempt++) {
      signal?.throwIfAborted();
      try {
        await api.putPart(tenantId, session.session.id, n, chunk);
        break;
      } catch (e) {
        if (attempt >= retries) throw e;
        await new Promise((r) => setTimeout(r, retryDelayMs * 2 ** attempt));
      }
    }
    sent += chunk.size;
    onProgress?.(sent / file.size);
  }
  return api.completeUpload(tenantId, session.session.id);
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n / 1024;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(v < 10 ? 1 : 0)} ${units[i]}`;
}
