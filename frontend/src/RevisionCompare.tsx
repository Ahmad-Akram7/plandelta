import { useEffect, useState } from "react";
import {
  deleteComparisonSession,
  listComparisonSessions,
  loadComparisonSession,
  saveComparisonSession,
  type ComparisonSession,
  type ReviewStatus,
} from "./comparison-store";
import * as pdfjsLib from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import { estimateRegistration } from "./registration";

pdfjsLib.GlobalWorkerOptions.workerSrc = workerUrl;

type CandidateRegion = {
  id: string;
  x: number;
  y: number;
  width: number;
  height: number;
};

type Comparison = {
  pageNumber: number;
  pageCount: number;
  width: number;
  height: number;
  oldPreview: string;
  preview: string;
  changedPercent: number;
  alignmentX: number;
  alignmentY: number;
  registrationImprovement: number;
  registrationScale: number;
  registrationRotationDegrees: number;
  regions: CandidateRegion[];
};

const MAX_FILE_BYTES = 25 * 1024 * 1024;
const MAX_RENDER_PIXELS = 4_000_000;
const MAX_RENDER_EDGE = 1800;
const TILE_SIZE = 24;
const PIXEL_DELTA_THRESHOLD = 40;
const TILE_CHANGE_THRESHOLD = 0.04;

function findRegions(
  counts: Uint32Array,
  columns: number,
  rows: number,
  width: number,
  height: number,
): CandidateRegion[] {
  const active = new Uint8Array(counts.length);
  for (let y = 0; y < rows; y += 1) {
    for (let x = 0; x < columns; x += 1) {
      const tileWidth = Math.min(TILE_SIZE, width - x * TILE_SIZE);
      const tileHeight = Math.min(TILE_SIZE, height - y * TILE_SIZE);
      const tileIndex = y * columns + x;
      active[tileIndex] =
        counts[tileIndex] / (tileWidth * tileHeight) >= TILE_CHANGE_THRESHOLD ? 1 : 0;
    }
  }

  const visited = new Uint8Array(active.length);
  const queue = new Int32Array(active.length);
  const regions: CandidateRegion[] = [];

  for (let start = 0; start < active.length; start += 1) {
    if (!active[start] || visited[start]) continue;

    let head = 0;
    let tail = 0;
    let minX = columns;
    let minY = rows;
    let maxX = 0;
    let maxY = 0;
    queue[tail++] = start;
    visited[start] = 1;

    while (head < tail) {
      const current = queue[head++];
      const tileX = current % columns;
      const tileY = Math.floor(current / columns);
      minX = Math.min(minX, tileX);
      minY = Math.min(minY, tileY);
      maxX = Math.max(maxX, tileX);
      maxY = Math.max(maxY, tileY);

      for (let dy = -1; dy <= 1; dy += 1) {
        for (let dx = -1; dx <= 1; dx += 1) {
          if (dx === 0 && dy === 0) continue;
          const nextX = tileX + dx;
          const nextY = tileY + dy;
          if (nextX < 0 || nextX >= columns || nextY < 0 || nextY >= rows) continue;
          const next = nextY * columns + nextX;
          if (active[next] && !visited[next]) {
            visited[next] = 1;
            queue[tail++] = next;
          }
        }
      }
    }

    const x = minX * TILE_SIZE;
    const y = minY * TILE_SIZE;
    const right = Math.min(width, (maxX + 1) * TILE_SIZE);
    const bottom = Math.min(height, (maxY + 1) * TILE_SIZE);
    regions.push({
      id: `p1-x${x}-y${y}-w${right - x}-h${bottom - y}`,
      x,
      y,
      width: right - x,
      height: bottom - y,
    });
  }

  return regions.sort((a, b) => a.y - b.y || a.x - b.x);
}

async function renderPage(
  pdf: pdfjsLib.PDFDocumentProxy,
  pageNumber: number,
  width: number,
  height: number,
): Promise<HTMLCanvasElement> {
  const page = await pdf.getPage(pageNumber);
  const viewport = page.getViewport({ scale: 1 });
  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) throw new Error("The browser could not create a comparison canvas.");

  await page.render({
    canvas,
    canvasContext: context,
    viewport,
    transform: [width / viewport.width, 0, 0, height / viewport.height, 0, 0],
  }).promise;
  return canvas;
}


function grayscaleSample(canvas: HTMLCanvasElement): { pixels: Uint8Array; width: number; height: number } {
  const scale = Math.min(1, 160 / Math.max(canvas.width, canvas.height));
  const width = Math.max(1, Math.round(canvas.width * scale));
  const height = Math.max(1, Math.round(canvas.height * scale));
  const sample = document.createElement("canvas");
  sample.width = width;
  sample.height = height;
  const context = sample.getContext("2d", { willReadFrequently: true });
  if (!context) throw new Error("Could not prepare page registration samples.");
  context.drawImage(canvas, 0, 0, width, height);
  const data = context.getImageData(0, 0, width, height).data;
  const pixels = new Uint8Array(width * height);
  for (let i = 0; i < pixels.length; i += 1) {
    const offset = i * 4;
    pixels[i] = Math.round(data[offset] * 0.299 + data[offset + 1] * 0.587 + data[offset + 2] * 0.114);
  }
  return { pixels, width, height };
}

async function comparePage(
  oldFile: File,
  newFile: File,
  pageNumber: number,
): Promise<Comparison> {
  const oldTask = pdfjsLib.getDocument({ data: new Uint8Array(await oldFile.arrayBuffer()) });
  const newTask = pdfjsLib.getDocument({ data: new Uint8Array(await newFile.arrayBuffer()) });
  let oldPdf: pdfjsLib.PDFDocumentProxy | undefined;
  let newPdf: pdfjsLib.PDFDocumentProxy | undefined;

  try {
    [oldPdf, newPdf] = await Promise.all([oldTask.promise, newTask.promise]);
    const pageCount = Math.min(oldPdf.numPages, newPdf.numPages);
    if (pageNumber < 1 || pageNumber > pageCount) {
      throw new Error(`Choose a page between 1 and ${pageCount}.`);
    }

    const [oldPage, newPage] = await Promise.all([
      oldPdf.getPage(pageNumber),
      newPdf.getPage(pageNumber),
    ]);
    const oldViewport = oldPage.getViewport({ scale: 1 });
    const newViewport = newPage.getViewport({ scale: 1 });
    const oldRatio = oldViewport.width / oldViewport.height;
    const newRatio = newViewport.width / newViewport.height;
    if (Math.abs(oldRatio - newRatio) / Math.max(oldRatio, newRatio) > 0.005) {
      throw new Error("These pages have different aspect ratios. Automatic page registration is not available yet.");
    }

    const rawWidth = Math.max(oldViewport.width, newViewport.width);
    const rawHeight = Math.max(oldViewport.height, newViewport.height);
    const scale = Math.min(
      1,
      MAX_RENDER_EDGE / Math.max(rawWidth, rawHeight),
      Math.sqrt(MAX_RENDER_PIXELS / (rawWidth * rawHeight)),
    );
    const width = Math.max(1, Math.round(rawWidth * scale));
    const height = Math.max(1, Math.round(rawHeight * scale));

    const [oldCanvas, newCanvas] = await Promise.all([
      renderPage(oldPdf, pageNumber, width, height),
      renderPage(newPdf, pageNumber, width, height),
    ]);
    const oldContext = oldCanvas.getContext("2d", { willReadFrequently: true });
    const newContext = newCanvas.getContext("2d", { willReadFrequently: true });
    if (!oldContext || !newContext) throw new Error("Could not read rendered page pixels.");

    const oldSample = grayscaleSample(oldCanvas);
    const newSample = grayscaleSample(newCanvas);
    const registration = estimateRegistration(
      oldSample.pixels,
      newSample.pixels,
      oldSample.width,
      oldSample.height,
    );
    const alignmentX = Math.round(-registration.dx * width / oldSample.width);
    const alignmentY = Math.round(-registration.dy * height / oldSample.height);
    const alignedCanvas = document.createElement("canvas");
    alignedCanvas.width = width;
    alignedCanvas.height = height;
    const alignedContext = alignedCanvas.getContext("2d", { willReadFrequently: true });
    if (!alignedContext) throw new Error("Could not create the registered page image.");
    alignedContext.fillStyle = "#fff";
    alignedContext.fillRect(0, 0, width, height);
    const renderScale = width / oldSample.width;
    const angle = registration.rotationDegrees * Math.PI / 180;
    const cosine = Math.cos(angle) / registration.scale;
    const sine = Math.sin(angle) / registration.scale;
    const centerX = (width - 1) / 2;
    const centerY = (height - 1) / 2;
    const sourceOffsetX = centerX + registration.dx * renderScale;
    const sourceOffsetY = centerY + registration.dy * renderScale;
    alignedContext.setTransform(
      cosine,
      -sine,
      sine,
      cosine,
      centerX - cosine * sourceOffsetX - sine * sourceOffsetY,
      centerY + sine * sourceOffsetX - cosine * sourceOffsetY,
    );
    alignedContext.drawImage(newCanvas, 0, 0);
    alignedContext.setTransform(1, 0, 0, 1, 0, 0);

    const oldPixels = oldContext.getImageData(0, 0, width, height).data;
    const newPixels = alignedContext.getImageData(0, 0, width, height).data;
    const columns = Math.ceil(width / TILE_SIZE);
    const rows = Math.ceil(height / TILE_SIZE);
    const tileCounts = new Uint32Array(columns * rows);
    let changedPixels = 0;

    for (let y = 0; y < height; y += 1) {
      for (let x = 0; x < width; x += 1) {
        const pixel = (y * width + x) * 4;
        const delta = Math.max(
          Math.abs(oldPixels[pixel] - newPixels[pixel]),
          Math.abs(oldPixels[pixel + 1] - newPixels[pixel + 1]),
          Math.abs(oldPixels[pixel + 2] - newPixels[pixel + 2]),
        );
        if (delta > PIXEL_DELTA_THRESHOLD) {
          changedPixels += 1;
          tileCounts[Math.floor(y / TILE_SIZE) * columns + Math.floor(x / TILE_SIZE)] += 1;
        }
      }
    }

    const regions = findRegions(tileCounts, columns, rows, width, height).map((region, index) => ({
      ...region,
      id: `p${pageNumber}-r${index + 1}`,
    }));

    return {
      pageNumber,
      pageCount,
      width,
      height,
      oldPreview: oldCanvas.toDataURL("image/png"),
      preview: alignedCanvas.toDataURL("image/png"),
      changedPercent: (changedPixels / (width * height)) * 100,
      alignmentX,
      alignmentY,
      registrationImprovement: registration.improvement,
      registrationScale: registration.scale,
      registrationRotationDegrees: registration.rotationDegrees,
      regions,
    };
  } finally {
    await Promise.all([oldTask.destroy(), newTask.destroy()]);
  }
}

function validPdf(file: File): string | null {
  if (!file.name.toLowerCase().endsWith(".pdf")) return "Choose a PDF file.";
  if (file.size === 0) return "The selected PDF is empty.";
  if (file.size > MAX_FILE_BYTES) return "Each PDF must be 25 MiB or smaller.";
  return null;
}

export default function RevisionCompare({ apiKey }: { apiKey: string }) {
  const [oldFile, setOldFile] = useState<File | null>(null);
  const [newFile, setNewFile] = useState<File | null>(null);
  const [pageNumber, setPageNumber] = useState(1);
  const [comparison, setComparison] = useState<Comparison | null>(null);
  const [reviewStatuses, setReviewStatuses] = useState<Record<string, ReviewStatus>>({});
  const [savedSessions, setSavedSessions] = useState<ComparisonSession<Comparison>[]>([]);
  const [selectedSessionId, setSelectedSessionId] = useState("");
  const [storageError, setStorageError] = useState("");
  const [persistentSessionId, setPersistentSessionId] = useState("");
  const [auditMessage, setAuditMessage] = useState("");
  const [auditError, setAuditError] = useState("");
  const [reviewSaving, setReviewSaving] = useState("");

  useEffect(() => {
    listComparisonSessions<Comparison>()
      .then(setSavedSessions)
      .catch(() => setStorageError("Saved sessions are unavailable in this browser."));
  }, []);

  async function saveCurrentSession() {
    if (!comparison) return;
    const id = selectedSessionId || crypto.randomUUID();
    const session: ComparisonSession<Comparison> = {
      id,
      savedAt: Date.now(),
      title: `${oldFile?.name ?? "Previous PDF"} → ${newFile?.name ?? "New PDF"} · Page ${comparison.pageNumber}`,
      comparison,
      reviewStatuses,
    };
    try {
      await saveComparisonSession(session);
      setSavedSessions(await listComparisonSessions<Comparison>());
      setSelectedSessionId(id);
      setStorageError("");
    } catch {
      setStorageError("Could not save this session. Check available browser storage.");
    }
  }

  async function saveAuditRecord() {
    if (!comparison || !apiKey.trim() || persistentSessionId) return;
    setAuditError("");
    setAuditMessage("");
    try {
      const response = await fetch(`${import.meta.env.VITE_API_BASE_URL?.trim().replace(/\/$/, "") ?? ""}/api/v1/comparison-sessions`, {
        method: "POST",
        headers: {
          "content-type": "application/json",
          Authorization: `Bearer ${apiKey}`,
        },
        body: JSON.stringify({
          title: `${oldFile?.name ?? "Previous PDF"} → ${newFile?.name ?? "New PDF"} · Page ${comparison.pageNumber}`,
          page_number: comparison.pageNumber,
          page_count: comparison.pageCount,
          width: comparison.width,
          height: comparison.height,
          changed_percent: comparison.changedPercent,
          alignment_x: comparison.alignmentX,
          alignment_y: comparison.alignmentY,
          registration_improvement: comparison.registrationImprovement,
          registration_scale: comparison.registrationScale,
          registration_rotation_degrees: comparison.registrationRotationDegrees,
          candidates: comparison.regions.map((region) => ({
            candidate_key: region.id,
            x: region.x,
            y: region.y,
            width: region.width,
            height: region.height,
            status: reviewStatuses[region.id] ?? "pending",
          })),
        }),
      });
      const payload = await response.json().catch(() => ({}));
      if (!response.ok || typeof payload.id !== "string") {
        throw new Error(typeof payload.error === "string" ? payload.error : `Audit save failed (${response.status}).`);
      }
      setPersistentSessionId(payload.id);
      setAuditMessage("Comparison metadata and current review decisions are stored in the organization audit trail.");
    } catch (cause) {
      setAuditError(cause instanceof Error ? cause.message : "Could not save the audit record.");
    }
  }

  async function updateCandidateStatus(candidateKey: string, status: ReviewStatus) {
    if (persistentSessionId && apiKey.trim()) {
      setReviewSaving(candidateKey);
      setAuditError("");
      try {
        const response = await fetch(
          `${import.meta.env.VITE_API_BASE_URL?.trim().replace(/\/$/, "") ?? ""}/api/v1/comparison-sessions/${persistentSessionId}/candidates/${encodeURIComponent(candidateKey)}/reviews`,
          {
            method: "POST",
            headers: {
              "content-type": "application/json",
              Authorization: `Bearer ${apiKey}`,
            },
            body: JSON.stringify({ status }),
          },
        );
        const payload = await response.json().catch(() => ({}));
        if (!response.ok) {
          throw new Error(typeof payload.error === "string" ? payload.error : `Review update failed (${response.status}).`);
        }
        setReviewStatuses((current) => ({ ...current, [candidateKey]: status }));
        setAuditMessage("Review decision appended to the organization audit trail.");
      } catch (cause) {
        setAuditError(cause instanceof Error ? cause.message : "Could not save the review decision.");
      } finally {
        setReviewSaving("");
      }
      return;
    }
    setReviewStatuses((current) => ({ ...current, [candidateKey]: status }));
  }

  async function restoreSession(id: string) {
    if (!id) return;
    try {
      const session = await loadComparisonSession<Comparison>(id);
      if (!session) return;
      setComparison(session.comparison);
      setReviewStatuses(session.reviewStatuses);
      setPageNumber(session.comparison.pageNumber);
      setSelectedSessionId(id);
      setPersistentSessionId("");
      setError("");
      setStorageError("");
    } catch {
      setStorageError("Could not load this saved session.");
    }
  }

  async function removeSession() {
    if (!selectedSessionId) return;
    try {
      await deleteComparisonSession(selectedSessionId);
      setSavedSessions(await listComparisonSessions<Comparison>());
      setSelectedSessionId("");
    } catch {
      setStorageError("Could not delete this saved session.");
    }
  }
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  async function runComparison() {
    if (!oldFile || !newFile || busy) return;
    setBusy(true);
    setError("");
    setComparison(null);
    setReviewStatuses({});
    setSelectedSessionId("");
    setPersistentSessionId("");
    setAuditMessage("");
    setAuditError("");
    try {
      const result = await comparePage(oldFile, newFile, pageNumber);
      setComparison(result);
    } catch (compareError) {
      setError(compareError instanceof Error ? compareError.message : "The pages could not be compared.");
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="workspace compare-workspace" aria-labelledby="compare-heading">
      <div className="section-heading">
        <div>
          <div className="step-label">STEP 02</div>
          <h2 id="compare-heading">Compare revisions</h2>
        </div>
        <span className="file-limit">LOCAL · PAGE PIXEL DIFF</span>
      </div>

      <div className="compare-inputs">
        <label>
          <span>Previous revision</span>
          <input
            type="file"
            accept=".pdf,application/pdf"
            onChange={(event) => {
              const file = event.currentTarget.files?.[0] ?? null;
              setOldFile(file);
              setComparison(null);
              setPersistentSessionId("");
              setAuditMessage("");
              setAuditError("");
              setError(file ? validPdf(file) ?? "" : "");
            }}
          />
          {oldFile && <small>{oldFile.name}</small>}
        </label>
        <label>
          <span>New revision</span>
          <input
            type="file"
            accept=".pdf,application/pdf"
            onChange={(event) => {
              const file = event.currentTarget.files?.[0] ?? null;
              setNewFile(file);
              setComparison(null);
              setPersistentSessionId("");
              setAuditMessage("");
              setAuditError("");
              setError(file ? validPdf(file) ?? "" : "");
            }}
          />
          {newFile && <small>{newFile.name}</small>}
        </label>
      </div>

      <div className="compare-controls">
        <label>
          <span>Page number</span>
          <input
            type="number"
            min="1"
            max="500"
            value={pageNumber}
            onChange={(event) => setPageNumber(Math.max(1, Number(event.currentTarget.value) || 1))}
          />
        </label>
        <button
          className="primary-button"
          type="button"
          onClick={runComparison}
          disabled={!oldFile || !newFile || busy || Boolean(validPdf(oldFile)) || Boolean(validPdf(newFile))}
        >
          {busy ? "Comparing…" : "Find candidate changes"}
        </button>
      </div>

      {error && <p className="feedback error" role="alert">{error}</p>}
      <div className="saved-session-controls">
        <label>
          <span>Saved comparison sessions</span>
          <select value={selectedSessionId} onChange={(event) => setSelectedSessionId(event.currentTarget.value)}>
            <option value="">Choose a saved session</option>
            {savedSessions.map((session) => (
              <option key={session.id} value={session.id}>
                {session.title} · {new Date(session.savedAt).toLocaleString()}
              </option>
            ))}
          </select>
        </label>
        <button type="button" onClick={() => void restoreSession(selectedSessionId)} disabled={!selectedSessionId}>Load</button>
        <button type="button" onClick={() => void removeSession()} disabled={!selectedSessionId}>Delete</button>
      </div>
      {storageError && <p className="feedback error" role="alert">{storageError}</p>}
      <div className="saved-session-controls">
        <button
          type="button"
          onClick={() => void saveAuditRecord()}
          disabled={!comparison || !apiKey.trim() || Boolean(persistentSessionId)}
        >
          {persistentSessionId ? "Audit record saved" : "Save server audit record"}
        </button>
        {persistentSessionId && <small>Audit ID: {persistentSessionId}</small>}
      </div>
      {auditMessage && <p className="boq-notice" role="status">{auditMessage}</p>}
      {auditError && <p className="feedback error" role="alert">{auditError}</p>}


      {comparison && (
        <div className="comparison-result" aria-live="polite">
          <div className="comparison-summary">
            <button type="button" onClick={() => void saveCurrentSession()}>Save session</button>
            <strong>Page {comparison.pageNumber}</strong>
            <span>{comparison.regions.length} candidate regions</span>
            <span>{comparison.changedPercent.toFixed(2)}% pixels changed</span>
            <span>
              {comparison.registrationImprovement > 0
                ? `Alignment: x ${comparison.alignmentX}px, y ${comparison.alignmentY}px · ${comparison.registrationRotationDegrees.toFixed(1)}° · ${((comparison.registrationScale - 1) * 100).toFixed(1)}% scale · ${(comparison.registrationImprovement * 100).toFixed(1)}% fit improvement`
                : "No confident page registration detected"}
            </span>
            <span>
              {comparison.regions.filter((region) => reviewStatuses[region.id] === "confirmed").length} confirmed ·{" "}
              {comparison.regions.filter((region) => reviewStatuses[region.id] === "rejected").length} rejected ·{" "}
              {comparison.regions.filter((region) => !reviewStatuses[region.id] || reviewStatuses[region.id] === "pending").length} pending
            </span>
          </div>
          <div className="comparison-pair">
            <div className="comparison-page">
              <strong>Previous revision · page {comparison.pageNumber}</strong>
              <div className="comparison-image" style={{ aspectRatio: `${comparison.width} / ${comparison.height}` }}>
                <img src={comparison.oldPreview} alt={`Previous revision page ${comparison.pageNumber}`} />
              </div>
            </div>
            <div className="comparison-page">
              <strong>New revision · page {comparison.pageNumber}</strong>
              <div className="comparison-image" style={{ aspectRatio: `${comparison.width} / ${comparison.height}` }}>
                <img src={comparison.preview} alt={`New revision page ${comparison.pageNumber}`} />
                <svg
                  viewBox={`0 0 ${comparison.width} ${comparison.height}`}
                  role="img"
                  aria-label="Candidate change regions"
                  preserveAspectRatio="none"
                >
                  {comparison.regions.map((region) => (
                    <g key={region.id}>
                      <rect
                        x={region.x}
                        y={region.y}
                        width={region.width}
                        height={region.height}
                        className="candidate-region"
                      />
                      <text x={region.x + 3} y={Math.max(12, region.y + 12)}>{region.id}</text>
                    </g>
                  ))}
                </svg>
              </div>
            </div>
          </div>
          {comparison.regions.length > 0 ? (
            <ol className="candidate-list">
              {comparison.regions.map((region) => (
                <li key={region.id}>
                  <strong>{region.id}</strong>
                  <span>
                    x {region.x}, y {region.y}, w {region.width}, h {region.height} px
                  </span>
                  <div className="candidate-review">
                    <span>Status: {reviewStatuses[region.id] ?? "pending"}</span>
                    <button type="button" onClick={() => void updateCandidateStatus(region.id, "confirmed")} disabled={reviewSaving === region.id}>Confirm</button>
                    <button type="button" onClick={() => void updateCandidateStatus(region.id, "rejected")} disabled={reviewSaving === region.id}>Reject</button>
                    <button type="button" onClick={() => void updateCandidateStatus(region.id, "pending")} disabled={reviewSaving === region.id}>Reset</button>
                  </div>
                </li>
              ))}
            </ol>
          ) : (
            <p className="comparison-empty">No candidate regions exceeded the pixel-change threshold.</p>
          )}
          <p className="comparison-caveat">
            Candidate detection only. Registration searches translation within 2% of page dimensions, rotation within ±2°, and uniform scale within ±2%. Estimates at search boundaries or with less than 1% fit improvement are rejected. Coordinates refer to the registered raster. This is a bounded raster heuristic, not geometric proof of drawing equivalence; inspect all results before relying on them.
          </p>
        </div>
      )}
    </section>
  );
}
