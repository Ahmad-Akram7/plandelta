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

The interface selects, validates basic file properties, and uploads one PDF.
The server performs the authoritative size and PDF-header checks. A successful
upload means the file was stored; it does not mean the drawing was parsed,
rendered, compared, or measured.
