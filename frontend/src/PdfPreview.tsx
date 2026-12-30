import { useEffect, useRef, useState } from "react";
import * as pdfjsLib from "pdfjs-dist";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";

pdfjsLib.GlobalWorkerOptions.workerSrc = workerUrl;

type PdfPreviewProps = {
  file: File;
};

export default function PdfPreview({ file }: PdfPreviewProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [pdfDocument, setPdfDocument] = useState<pdfjsLib.PDFDocumentProxy | null>(null);
  const [pageNumber, setPageNumber] = useState(1);
  const [pageCount, setPageCount] = useState(0);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  useEffect(() => {
    let cancelled = false;
    let loadingTask: pdfjsLib.PDFDocumentLoadingTask | undefined;

    async function loadDocument() {
      setLoading(true);
      setError("");
      setPdfDocument(null);
      setPageCount(0);
      setPageNumber(1);

      try {
        const data = new Uint8Array(await file.arrayBuffer());
        if (cancelled) return;

        loadingTask = pdfjsLib.getDocument({ data });
        const document = await loadingTask.promise;
        if (cancelled) return;

        setPdfDocument(document);
        setPageCount(document.numPages);
      } catch (loadError) {
        if (!cancelled) {
          setError(
            loadError instanceof Error
              ? loadError.message
              : "This PDF could not be opened.",
          );
          setLoading(false);
        }
      }
    }

    void loadDocument();

    return () => {
      cancelled = true;
      void loadingTask?.destroy();
    };
  }, [file]);

  useEffect(() => {
    const currentDocument = pdfDocument;
    if (!currentDocument) return;

    let cancelled = false;
    let renderTask: pdfjsLib.RenderTask | undefined;

    async function renderPage(document: pdfjsLib.PDFDocumentProxy) {
      setLoading(true);
      setError("");

      try {
        const page = await document.getPage(pageNumber);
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
        renderTask = page.render({ canvas, canvasContext: context, viewport });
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

    void renderPage(currentDocument);

    return () => {
      cancelled = true;
      renderTask?.cancel();
    };
  }, [pdfDocument, pageNumber]);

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
