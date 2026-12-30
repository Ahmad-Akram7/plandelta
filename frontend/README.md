# PlanDelta frontend

React and TypeScript upload workspace built with Vite.

## Requirements

- Node.js 22.12+ or 24+
- npm

## Run

Start the Rust API from the repository root:

```sh
cargo run -p plandelta-backend
```

Then, in this directory:

```sh
npm install
npm run dev
```

The Vite development server binds to `127.0.0.1` and proxies `/health` and
`/api` requests to the Rust API at `127.0.0.1:3000`.

## Current scope

The interface selects and validates a PDF, renders its pages locally in the browser with PDF.js, and uploads the original file. Page navigation is available in the preview. The preview does not create server-side thumbnails or persist rendered pages.

The server performs the authoritative size and PDF-header checks. A successful upload means the file was stored; it does not mean the drawing was compared or measured.


## Revision comparison

The comparison workspace accepts two local PDF files and displays the selected page from both revisions side by side. It normalizes both page renders to a common raster size, applies a per-pixel color threshold, groups changed 24-pixel tiles into candidate regions, overlays those regions on the new revision, and allows each candidate to be marked confirmed or rejected for the current session.

This visual-difference pass estimates a bounded similarity transform from downsampled grayscale samples before pixel comparison: translation within 2% of page dimensions, uniform scale within ±2%, and rotation within ±2°. Estimates with less than 1% error improvement or at any configured search boundary are rejected. It does not correct non-uniform scale, skew, perspective, or non-linear page distortion. The search is a raster heuristic and is not proof that two drawings share the same geometry. Rasterization and lineweight differences can still create false candidates. Browser-local rendered sessions and review state can be saved using IndexedDB. When an API key and API connection are configured, comparison metadata, candidate regions, and subsequent review events can also be persisted server-side under the authenticated organization. Original PDFs and preview images are not uploaded as part of the comparison audit record. No measurement or engineering approval is inferred.

Run the registration self-tests and production build with `npm run build`.

### Saved comparison sessions

The comparison workspace supports browser-local IndexedDB sessions and server-persisted comparison audit sessions. Browser-local sessions retain rendered comparison output, candidate regions, and review decisions on that browser; they do not sync and may be removed when site data is cleared. Server sessions persist comparison metadata and candidate-region geometry for the authenticated organization. Confirm/reject/reset actions append review events with timestamps and the acting API-key identity. The server audit ledger does not store the original PDFs or rendered preview images. Database triggers reject ordinary update/delete operations, but the ledger is not cryptographically tamper-proof. Configure the API base URL and enter an organization API key in the workspace to use server persistence.


## Production configuration

Set `VITE_API_BASE_URL` to the deployed Rust API origin when building the frontend for production. The organization API key is entered in the workspace and kept in page memory; do not embed a secret API key in a Vite environment variable or public frontend bundle. The API must allow the exact frontend origin through `PLANDELTA_ALLOWED_ORIGINS`.
