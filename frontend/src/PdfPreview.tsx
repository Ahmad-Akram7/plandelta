import { useEffect, useRef, useState } from "react";
import * as pdfjsLib from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

pdfjsLib.GlobalWorkerOptions.workerSrc = workerUrl;

type PdfPreviewProps = {
  file: File;
};

export default function PdfPreview({ file }: PdfPreviewProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [pageNumber, setPageNumber] = useState(1);
  const [pageCount, setPageCount] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  useEffect(() => {
    setPageNumber(1);
  }, [file]);

  useEffect(() => {
    let cancelled = false;
    let loadingTask: pdfjsLib.PDFDocumentLoadingTask | undefined;
    let renderTask: pdfjsLib.RenderTask | undefined;

    async function renderPage() {
      setLoading(true);
      setError("");

      try {
        const data = new Uint8Array(await file.arrayBuffer());
        if (cancelled) return;

        loadingTask = pdfjsLib.getDocument({ data });
        const document = await loadingTask.promise;
        if (cancelled) return;

        setPageCount(document.numPages);
        const page = await document.getPage(Math.min(pageNumber, document.numPages));
        if (cancelled) return;

        const baseViewport = page.getViewport({ scale: 1 });
        const scale = Math.min(1.5, 1800 / Math.max(baseViewport.width, baseViewport.height));
        const viewport = page.getViewport({ scale });
        const canvas = canvasRef.current;
        const context = canvas?.getContext("2d");
        if (!canvas || !context) {
          throw new Error("The browser could not create a PDF preview canvas.");
        }

        canvas.width = Math.ceil(viewport.width);
        canvas.height = Math.ceil(viewport.height);
        renderTask = page.render({ canvasContext: context, viewport });
        await renderTask.promise;

        if (!cancelled) setLoading(false);
      } catch (renderError) {
        if (!cancelled) {
          setError(
            renderError instanceof Error
              ? renderError.message
              : "This PDF page could not be rendered.",
          );
          setLoading(false);
        }
      }
    }

    void renderPage();

    return () => {
      cancelled = true;
      renderTask?.cancel();
      void loadingTask?.destroy();
    };
  }, [file, pageNumber]);

  return (
    <section className="pdf-preview" aria-label="PDF page preview">
      <div className="pdf-preview-heading">
        <div>
          <strong>PDF preview</strong>
          <span>{pageCount > 0 ? `${pageCount} pages` : "Local preview"}</span>
        </div>
        {pageCount > 1 && (
          <div className="pdf-page-controls">
            <button
              type="button"
              aria-label="Previous page"
              onClick={() => setPageNumber((page) => Math.max(1, page - 1))}
              disabled={pageNumber <= 1 || loading}
            >
              Previous
            </button>
            <span>Page {pageNumber} of {pageCount}</span>
            <button
              type="button"
              aria-label="Next page"
              onClick={() => setPageNumber((page) => Math.min(pageCount, page + 1))}
              disabled={pageNumber >= pageCount || loading}
            >
              Next
            </button>
          </div>
        )}
      </div>
      <div className="pdf-preview-canvas">
        <canvas ref={canvasRef} aria-label={`PDF page ${pageNumber}`} />
        {loading && <span className="pdf-preview-status">Rendering page…</span>}
        {error && <p className="pdf-preview-error" role="alert">{error}</p>}
      </div>
    </section>
  );
}
