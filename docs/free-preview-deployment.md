# Free preview deployment (no card)

This is a **preview deployment**, not a production configuration for confidential construction drawings.

## Stack

- Frontend: GitHub Pages, `https://ahmad-akram7.github.io/plandelta/`, built and
  deployed by `.github/workflows/pages.yml` on every push to `main`. Replaces
  the earlier Vercel deployment, which hit Vercel's free-tier limit; GitHub
  Pages has no comparable usage cap for a project this size and needs no
  separate account.
- API: Render Free Docker web service, Singapore region.
- Database: Neon Free Postgres, preferably Singapore (`aws-ap-southeast-1`).
- Object storage: Neon Object Storage is available on the Neon Free plan (5 GB/project), but the current Rust API still writes revision PDFs to its local upload directory. The S3-compatible storage adapter has **not** been implemented. Do not treat uploaded revisions as durable on Render Free.

## Why this is preview-only

Render Free services sleep after 15 minutes without inbound traffic, may restart, and have an ephemeral filesystem. Local files are lost on restart, spin-down, or redeploy. The current revision upload flow writes PDFs to `PLANDELTA_UPLOAD_DIR`; takeoff generation later reads those files from disk. Consequently, a revision may appear uploaded but become unavailable after the service restarts.

Use this configuration only for API integration checks and non-confidential experiments. Do not upload real project drawings or rely on stored revisions, takeoffs from uploaded PDFs, or audit evidence for business decisions until durable object storage is integrated and verified.

## 1. Create Neon resources

1. Create a Neon account and a Free project in Singapore (`aws-ap-southeast-1`).
2. Create a Postgres database/role for PlanDelta.
3. Copy the pooled connection string from Neon. It must use TLS; retain `sslmode=require` if present. URL-encode special characters in the password.
4. Create a **private** Object Storage bucket named `plandelta-uploads` for the future storage adapter. Keep its credentials private; do not add them to GitHub or Vercel frontend variables.

Neon Free currently includes 1 GB Postgres storage, 100 CU-hours per project/month, 5 GB object storage per project, and 5 GB egress per project/month. Hitting free compute or egress allowances can suspend compute or constrain usage until the next billing period.

## 2. Deploy the API preview to Render

1. Sign in to Render without adding a payment method.
2. Choose **New → Blueprint** and connect `Ahmad-Akram7/plandelta`.
3. Select branch `main`. Render reads the root `render.yaml`.
4. When prompted, provide `DATABASE_URL` using the Neon pooled connection string. Render generates `PLANDELTA_BOOTSTRAP_API_KEY`.
5. Confirm the service plan is **Free** and region is **Singapore**. Do not upgrade or attach a paid disk.
6. Wait for the deployment and the `/ready` health check to pass.

The manifest explicitly sets `PORT=3000` and `PLANDELTA_BIND=0.0.0.0:3000`, matching the existing Docker image's fixed `/ready` health check on port 3000. Render allows overriding its default port with the `PORT` environment variable. The manifest sets the browser CORS origin to the existing Vercel production URL.

## 3. Connect the GitHub Pages frontend

1. In the repository's Settings → Pages, set "Build and deployment" → Source to
   **GitHub Actions** (one-time; needs no new account or payment method).
2. In Settings → Secrets and variables → Actions → **Variables**, add
   `VITE_API_BASE_URL` set to the Render service URL, with no trailing slash.
3. Push to `main` (or re-run the "Deploy frontend to GitHub Pages" workflow
   manually) to build and publish. The site is served at
   `https://ahmad-akram7.github.io/plandelta/`.

Do not expose `DATABASE_URL`, `PLANDELTA_BOOTSTRAP_API_KEY`, or any object-storage credentials as `VITE_*` or other browser-visible variables. The bootstrap key is an administrator credential. Keep it server-side and use it only for initial organization provisioning.

## 4. Smoke checks

After deployment:

- `GET https://<render-service>.onrender.com/health` should return 200.
- `GET https://<render-service>.onrender.com/ready` should return 200 only when Neon Postgres is reachable.
- An unauthenticated `GET /api/v1/projects` should return 401.
- A request with a valid organization bearer key should return 200 from `GET /api/v1/projects`.
- Browser requests from `https://ahmad-akram7.github.io` should pass the configured CORS policy.

The first request after inactivity may take about a minute because the free API service has to wake up.

## Required before production

1. Implement and test the Rust S3-compatible storage adapter against Neon Object Storage.
2. Store immutable object keys and upload metadata with the revision record; upload cleanup must handle database failures and partial object writes.
3. Read source PDFs from object storage in takeoff generation; do not assume local disk.
4. Add integration tests for upload, read-back, failure cleanup, organization isolation, and missing-object behavior.
5. Add tested database/object backups and retention policy, monitoring, rate limiting, and an independent security review.
6. Verify the production API URL, CORS, authentication, and frontend upload flow end-to-end.

The current free stack is suitable for a demonstrator, not a production service with availability or data-durability guarantees.
