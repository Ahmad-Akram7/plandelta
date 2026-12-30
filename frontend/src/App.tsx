import { lazy, Suspense, useRef, useState } from "react";

const PdfPreview = lazy(() => import("./PdfPreview"));
import RevisionCompare from "./RevisionCompare";
import BoqWorkspace from "./BoqWorkspace";

type UploadResult = {
  id: string;
  filename: string;
  size_bytes: number;
  status: "uploaded_unprocessed";
};

type ApiError = {
  error?: string;
};

const MAX_FILE_BYTES = 25 * 1024 * 1024;

function normalizeApiBaseUrl(value: string | undefined): string {
  const trimmed = value?.trim() ?? "";
  return trimmed.endsWith("/") ? trimmed.slice(0, -1) : trimmed;
}

const API_BASE_URL = import.meta.env.DEV
  ? ""
  : normalizeApiBaseUrl(import.meta.env.VITE_API_BASE_URL);
const API_AVAILABLE = import.meta.env.DEV || Boolean(API_BASE_URL);

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export default function App() {
  const inputRef = useRef<HTMLInputElement>(null);
  const [file, setFile] = useState<File | null>(null);
  const [uploading, setUploading] = useState(false);
  const [error, setError] = useState("");
  const [result, setResult] = useState<UploadResult | null>(null);
  const [dragging, setDragging] = useState(false);
  const [apiKey, setApiKey] = useState("");

  function selectFile(nextFile: File | undefined) {
    setError("");
    setResult(null);
    if (!nextFile) {
      setFile(null);
      return;
    }
    if (!nextFile.name.toLowerCase().endsWith(".pdf")) {
      setFile(null);
      setError("Choose a PDF drawing.");
      return;
    }
    if (nextFile.size > MAX_FILE_BYTES) {
      setFile(null);
      setError("The file exceeds the 25 MiB upload limit.");
      return;
    }
    if (nextFile.size === 0) {
      setFile(null);
      setError("The selected file is empty.");
      return;
    }
    setFile(nextFile);
  }

  async function uploadDrawing() {
    if (!file || uploading) return;

    setUploading(true);
    setError("");
    setResult(null);

    const form = new FormData();
    form.append("file", file);

    try {
      const response = await fetch(`${API_BASE_URL}/api/v1/drawings`, {
        method: "POST",
        headers: { Authorization: `Bearer ${apiKey}` },
        body: form,
      });
      const payload = (await response.json().catch(() => ({}))) as UploadResult | ApiError;
      if (!response.ok) {
        const message = "error" in payload ? payload.error : undefined;
        throw new Error(message || `Upload failed (${response.status}).`);
      }
      if (!("id" in payload) || !("filename" in payload) || !("size_bytes" in payload)) {
        throw new Error("The API returned an invalid upload response.");
      }
      setResult(payload as UploadResult);
    } catch (uploadError) {
      setError(
        uploadError instanceof Error
          ? uploadError.message
          : "Could not connect to the PlanDelta API.",
      );
    } finally {
      setUploading(false);
    }
  }

  return (
    <main className="app-shell">
      <header className="topbar">
        <a className="brand" href="/" aria-label="PlanDelta home">
          <span className="brand-mark">P</span>
          <span>PlanDelta</span>
        </a>
        <div className="topbar-meta">
          <label className="api-key-label" htmlFor="api-key">API key</label>
          <input
            id="api-key"
            className="api-key-input"
            type="password"
            autoComplete="off"
            placeholder="Paste organization API key"
            value={apiKey}
            onChange={(event) => setApiKey(event.target.value)}
          />
        </div>
      </header>

      <section className="hero">
        <div className="eyebrow">DRAWING REVISION INTELLIGENCE</div>
        <h1>Know what changed.<br /><span>Before it reaches site.</span></h1>
        <p className="hero-copy">
          Bring drawing revisions into one traceable workspace. Start by adding
          the first PDF drawing.
        </p>
      </section>

      <section className="workspace" aria-labelledby="upload-heading">
        <div className="section-heading">
          <div>
            <div className="step-label">STEP 01</div>
            <h2 id="upload-heading">Add a drawing</h2>
          </div>
          <span className="file-limit">PDF · MAX 25 MiB</span>
        </div>

        <button
          className={`dropzone ${dragging ? "is-dragging" : ""}`}
          type="button"
          onClick={() => inputRef.current?.click()}
          onDragOver={(event) => {
            event.preventDefault();
            setDragging(true);
          }}
          onDragLeave={() => setDragging(false)}
          onDrop={(event) => {
            event.preventDefault();
            setDragging(false);
            selectFile(event.dataTransfer.files[0]);
          }}
          disabled={uploading}
        >
          <span className="upload-icon" aria-hidden="true">
            <svg viewBox="0 0 24 24" fill="none">
              <path d="M12 16V4m0 0L7.5 8.5M12 4l4.5 4.5M4 15.5v3A1.5 1.5 0 0 0 5.5 20h13a1.5 1.5 0 0 0 1.5-1.5v-3" />
            </svg>
          </span>
          <strong>{file ? file.name : "Drop your drawing PDF here"}</strong>
          <span className="dropzone-hint">
            {file ? formatBytes(file.size) : "or click to browse your files"}
          </span>
        </button>
        {file && (
          <Suspense fallback={<div className="pdf-preview-loading">Loading PDF viewer…</div>}>
            <PdfPreview file={file} />
          </Suspense>
        )}

        <input
          ref={inputRef}
          className="visually-hidden"
          type="file"
          accept=".pdf,application/pdf"
          aria-label="Select a PDF drawing"
          onChange={(event) => {
            selectFile(event.currentTarget.files?.[0]);
            event.currentTarget.value = "";
          }}
        />

        {error && <p className="feedback error" role="alert">{error}</p>}

        {result && (
          <div className="feedback success" role="status">
            <span className="success-mark">✓</span>
            <div>
              <strong>Drawing uploaded</strong>
              <p>{result.filename} · {formatBytes(result.size_bytes)}</p>
              <small>Stored successfully. PDF processing has not run yet.</small>
              <code>{result.id}</code>
            </div>
          </div>
        )}

        <div className="upload-actions">
          <span className="privacy-note">
            {API_AVAILABLE
              ? "Original file retained. No drawing measurements are inferred."
              : "Live upload is not connected on this deployment yet."}
          </span>
          <button
            className="primary-button"
            type="button"
            onClick={uploadDrawing}
            disabled={!file || uploading || !API_AVAILABLE || !apiKey.trim()}
          >
            {uploading ? "Uploading…" : !API_AVAILABLE ? "Upload unavailable" : !apiKey.trim() ? "Enter API key" : "Upload drawing"}
            {!uploading && <span aria-hidden="true">↗</span>}
          </button>
        </div>
      </section>

      <RevisionCompare apiKey={apiKey} />
      <BoqWorkspace apiKey={apiKey} />

      <footer className="footer">
        <span>PLANDELTA · EARLY ACCESS BUILD</span>
        <span>Detection is not engineering approval.</span>
      </footer>
    </main>
  );
}
