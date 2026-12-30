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

The comparison workspace accepts two local PDF files and compares the selected page in the browser using PDF.js. It normalizes both page renders to a common raster size, applies a per-pixel color threshold, groups changed 24-pixel tiles into candidate regions, and overlays those regions on the new revision.

This is an initial visual-difference pass, not geometric page registration. It compares matching page numbers and rejects materially different page aspect ratios. Rasterization noise, shifts, and scale differences can still create false candidates. Results are not uploaded or persisted, and no measurement or engineering approval is inferred.
