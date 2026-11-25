# Current Task
_Last updated: 2026-11-25 (Session 3)_

## Next: US-4.4 web UI for uploads, file status and profiles
**Why next:** upload, ingestion, scanning and profiling work through the API, but researchers can't use them from the web app.

**Scope**
1. Project detail page: "Data files" section. Upload button (file picker + drag and drop), client-side splitting into 8 MiB parts with retry per part (resumable), progress bar, then complete.
2. File list with status badges (quarantined → processing → ready / rejected / failed), polling while not terminal; rejection reasons shown.
3. File detail: schema table + profile (per column: type, nulls %, distinct, min/max/mean, top values), with accessible tables.
4. Contract checks for DatasetFile, DatasetProfile, Job, UploadSessionResponse.
5. Tests: upload flow with a fake API (part retry), status polling, profile rendering; browser check in light/dark/mobile.

**Then:** US-5.6 dataset search → M2 decision gates (DG-1 Iceberg capability matrix, DG-4 catalog, DG-5 DataFusion).
