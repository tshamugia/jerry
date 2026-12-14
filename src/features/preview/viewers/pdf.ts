import {
  GlobalWorkerOptions,
  getDocument,
  PDFDataRangeTransport,
  type PDFDocumentLoadingTask,
  type PDFDocumentProxy,
  VerbosityLevel,
} from "pdfjs-dist/legacy/build/pdf.mjs";
import rendererUrl from "pdfjs-dist/legacy/build/pdf.renderer.min.mjs?url";
import workerUrl from "pdfjs-dist/legacy/build/pdf.worker.min.mjs?url";
import type { BoxSize } from "../../../ui/useBoxSize";
import { FileReadError, readRange } from "./fileRange";
import type { FileDetails, ViewFailure } from "./viewers";

/**
 * A PDF through pdf.js, kept off the main thread: one worker reads and decodes the file, another
 * draws its pages. Each document has workers of its own, so a heavy or a broken one is ended for
 * good when the preview moves on, and never holds up the next.
 *
 * The build is pdf.js's "legacy" one, for the Chromium Jerry is built for (`vite.config.ts`);
 * the other needs the newest WebView2.
 */

/** Read in one go first: all of a small file, the start of a large one. */
const FIRST_READ = 1 << 20;
/** What a large file is read in after that, as its pages need it. `FIRST_READ` is whole chunks. */
const CHUNK = 1 << 18;
/** The most a page is drawn at: 4 bytes a pixel, so 64 MB. */
const MAX_PIXELS = 1 << 24;
/** A canvas no side of which may be longer. */
const MAX_SIDE = 16_384;
/** How long a worker gets to end its work by itself. */
const CLOSE_MS = 500;

/**
 * pdf.js's data files, which Vite puts here (`vite.config.ts`): the character maps of Asian
 * fonts, the Symbol and ZapfDingbats fonts, the JBIG2, JPEG 2000 and ICC decoders.
 */
const data = new URL(
  import.meta.env.DEV ? "/node_modules/pdfjs-dist/" : "/pdfjs/",
  globalThis.location.href,
).href;

/** A page being drawn. */
export interface PagePainting {
  /** The drawn page; rejects when it can't be drawn, and when it is cancelled. */
  canvas: Promise<HTMLCanvasElement>;
  cancel: () => void;
}

export interface PdfDocument {
  pages: number;
  /** The size of page `index` (from 0), in points; pages may differ. */
  pageSize: (index: number) => Promise<BoxSize>;
  /** Draws page `index` `width` device pixels wide. */
  paint: (index: number, width: number) => PagePainting;
  /** The page count, title and author the file has. */
  details: () => Promise<FileDetails>;
}

/** A PDF that is open, or opening. */
export interface PdfFile {
  opened: Promise<PdfDocument>;
  /** Ends its reads and its workers. `opened` may then never settle. */
  close: () => void;
}

/**
 * Opens the PDF at `url`. `opened` rejects when it can't be opened; `onLost` is called when it
 * can't be read any further after that (the file went away, the drive was unplugged).
 */
export function openPdf(url: string, onLost: (error: unknown) => void): PdfFile {
  const reading = new AbortController();
  const reader = new Worker(workerUrl, { type: "module", name: "pdf" });
  const renderer = new Worker(rendererUrl, { type: "module", name: "pdf-renderer" });
  let task: PDFDocumentLoadingTask | undefined;

  const open = async (): Promise<PdfDocument> => {
    const first = await readRange(url, 0, FIRST_READ, reading.signal);
    reading.signal.throwIfAborted();
    // A worker serves one document: this one takes both in `getDocument`.
    GlobalWorkerOptions.workerPort = reader;
    GlobalWorkerOptions.rendererPorts = [renderer];
    const options = {
      ...(first.total <= first.bytes.length
        ? { data: first.bytes }
        : { range: new FileTransport(url, first, reading.signal, onLost) }),
      rangeChunkSize: CHUNK,
      disableStream: true,
      disableAutoFetch: true,
      // pdf.js 6 has no eval left to turn off. Said all the same, as CLAUDE.md asks: a file's
      // content must never run as script.
      isEvalSupported: false,
      useWorkerFetch: true,
      cMapUrl: `${data}cmaps/`,
      iccUrl: `${data}iccs/`,
      standardFontDataUrl: `${data}standard_fonts/`,
      wasmUrl: `${data}wasm/`,
      verbosity: VerbosityLevel.ERRORS,
    };
    task = getDocument(options);
    return asDocument(await task.promise);
  };
  const opened = Promise.race([
    open(),
    new Promise<never>((_, reject) => {
      reader.addEventListener("error", () => reject(new Error("the PDF worker didn't start")));
    }),
  ]);

  return {
    opened,
    close() {
      reading.abort();
      const ended = task?.destroy().catch(() => undefined);
      void Promise.race([ended, wait(CLOSE_MS)]).then(() => {
        reader.terminate();
        renderer.terminate();
      });
    },
  };
}

/** Why a PDF couldn't be shown, from what `opened` rejected with or `onLost` got. */
export function pdfFailure(error: unknown): ViewFailure {
  if (error instanceof FileReadError) {
    return error.why;
  }
  return error instanceof Error && error.name === "PasswordException" ? "password" : "damaged";
}

/** Gives pdf.js the parts of a large file it asks for. */
class FileTransport extends PDFDataRangeTransport {
  constructor(
    private readonly url: string,
    first: { bytes: Uint8Array<ArrayBuffer>; total: number },
    private readonly signal: AbortSignal,
    private readonly onLost: (error: unknown) => void,
  ) {
    super(first.total, first.bytes);
  }

  override requestDataRange(begin: number, end: number) {
    readRange(this.url, begin, end, this.signal).then(
      ({ bytes, total }) => {
        if (total === this.length) {
          this.onDataRange(begin, bytes);
        } else {
          // Saved again since it was opened: what was read before no longer fits.
          this.onLost(new FileReadError("unreadable"));
        }
      },
      (error) => {
        // pdf.js has no word for a part that can't be read: it would wait for it for good.
        if (!this.signal.aborted) {
          this.onLost(error);
        }
      },
    );
  }
}

function asDocument(pdf: PDFDocumentProxy): PdfDocument {
  return {
    pages: pdf.numPages,
    async pageSize(index) {
      const page = await pdf.getPage(index + 1);
      const { width, height } = page.getViewport({ scale: 1 });
      return { width, height };
    },
    paint(index, width) {
      let cancelled = false;
      let cancel = () => {};
      const draw = async () => {
        const page = await pdf.getPage(index + 1);
        if (cancelled) {
          throw new Error("cancelled");
        }
        const viewport = page.getViewport({ scale: 1 });
        const drawn = page.getViewport({ scale: scaleFor(viewport, width) });
        const canvas = document.createElement("canvas");
        canvas.width = Math.max(1, Math.floor(drawn.width));
        canvas.height = Math.max(1, Math.floor(drawn.height));
        const task = page.render({ canvas, viewport: drawn });
        cancel = () => task.cancel();
        try {
          await task.promise;
        } finally {
          // Its images and drawing commands; read again if the page is drawn again.
          page.cleanup();
        }
        return canvas;
      };
      return {
        canvas: draw(),
        cancel() {
          cancelled = true;
          cancel();
        },
      };
    },
    async details() {
      const { info } = await pdf.getMetadata();
      const { Title, Author } = info as { Title?: unknown; Author?: unknown };
      return { pages: pdf.numPages, title: text(Title), author: text(Author) };
    },
  };
}

/** The scale that draws a page `width` pixels wide, or as large as a canvas may get. */
export function scaleFor(page: BoxSize, width: number): number {
  return Math.min(
    width / page.width,
    Math.sqrt(MAX_PIXELS / (page.width * page.height)),
    MAX_SIDE / Math.max(page.width, page.height),
  );
}

function text(value: unknown): string | undefined {
  return typeof value === "string" && value.trim() !== "" ? value.trim() : undefined;
}

function wait(ms: number): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, ms);
  });
}
