import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { FileReadError } from "./fileRange";
import { openPdf, pdfFailure, scaleFor } from "./pdf";
import { fakeAsset } from "./viewers.testing";

/** What pdf.js was asked to open, and the document it gives. */
const pdfjs = vi.hoisted(() => ({
  options: undefined as Record<string, unknown> | undefined,
  destroy: vi.fn(async () => undefined),
  ports: {} as { workerPort?: unknown; rendererPorts?: unknown },
}));
vi.mock("pdfjs-dist/legacy/build/pdf.mjs", () => ({
  GlobalWorkerOptions: pdfjs.ports,
  VerbosityLevel: { ERRORS: 0 },
  PDFDataRangeTransport: class {
    received: [number, Uint8Array][] = [];
    constructor(
      readonly length: number,
      readonly initialData: Uint8Array,
    ) {}
    onDataRange(begin: number, bytes: Uint8Array) {
      this.received.push([begin, bytes]);
    }
  },
  getDocument(options: Record<string, unknown>) {
    pdfjs.options = options;
    return { promise: Promise.resolve({ numPages: 3 }), destroy: pdfjs.destroy };
  },
}));

const workers: FakeWorker[] = [];
class FakeWorker extends EventTarget {
  terminate = vi.fn();
  constructor() {
    super();
    workers.push(this);
  }
}

interface Transport {
  length: number;
  initialData: Uint8Array;
  received: [number, Uint8Array][];
  requestDataRange: (begin: number, end: number) => void;
}

const MB = 1 << 20;

beforeEach(() => {
  workers.length = 0;
  pdfjs.options = undefined;
  vi.stubGlobal("Worker", FakeWorker);
});
afterEach(() => vi.unstubAllGlobals());

test("a small file is read whole, in its own two workers, and nothing in it runs", async () => {
  const bytes = new Uint8Array(5000).fill(7);
  const { asked } = fakeAsset({ bytes });
  const file = openPdf("asset", vi.fn());
  expect((await file.opened).pages).toBe(3);
  expect(asked).toEqual([`bytes=0-${MB - 1}`]);
  expect(pdfjs.options).toMatchObject({ data: bytes, isEvalSupported: false });
  expect(pdfjs.options).not.toHaveProperty("enableScripting");
  expect(workers).toHaveLength(2);
  expect(pdfjs.ports).toEqual({ workerPort: workers[0], rendererPorts: [workers[1]] });

  file.close();
  await vi.waitFor(() => {
    for (const worker of workers) {
      expect(worker.terminate).toHaveBeenCalledOnce();
    }
  });
  expect(pdfjs.destroy).toHaveBeenCalled();
});

test("of a large file only the start is read, then what pdf.js asks for", async () => {
  const bytes = new Uint8Array(3 * MB).fill(1);
  const { asked, file: served } = fakeAsset({ bytes });
  const onLost = vi.fn();
  const file = openPdf("asset", onLost);
  await file.opened;
  const range = pdfjs.options?.range as Transport;
  expect([range.length, range.initialData.length]).toEqual([3 * MB, MB]);
  expect(asked).toHaveLength(1);

  range.requestDataRange(2 * MB, 2 * MB + 100);
  await vi.waitFor(() => expect(range.received).toHaveLength(1));
  expect(range.received[0]?.[0]).toBe(2 * MB);
  expect(range.received[0]?.[1]).toHaveLength(100);

  // Saved again, shorter: the parts no longer belong together.
  served.bytes = bytes.slice(0, 2 * MB + 50);
  range.requestDataRange(2 * MB, 2 * MB + 100);
  await vi.waitFor(() => expect(onLost).toHaveBeenCalledOnce());
  // Gone.
  served.refuses = 404;
  range.requestDataRange(0, 100);
  await vi.waitFor(() => expect(onLost).toHaveBeenCalledTimes(2));
  expect(pdfFailure(onLost.mock.lastCall?.[0])).toBe("notFound");
  expect(range.received).toHaveLength(1);

  // Nobody is told about a read that closing ended.
  file.close();
  range.requestDataRange(0, 100);
  await Promise.resolve();
  expect(onLost).toHaveBeenCalledTimes(2);
});

test("a worker that doesn't start, or a file the core won't serve, fails the opening", async () => {
  fakeAsset({ bytes: new Uint8Array(10) });
  vi.stubGlobal("fetch", () => new Promise(() => {}));
  const { opened } = openPdf("asset", vi.fn());
  workers[0]?.dispatchEvent(new Event("error"));
  await expect(opened).rejects.toThrow("worker");

  fakeAsset({ refuses: 403 });
  const refused = await openPdf("asset", vi.fn()).opened.catch(pdfFailure);
  expect(refused).toBe("accessDenied");
});

test("why a PDF can't be shown", () => {
  expect(pdfFailure(new FileReadError("inUse"))).toBe("inUse");
  expect(pdfFailure(Object.assign(new Error(), { name: "PasswordException" }))).toBe("password");
  expect(pdfFailure(new Error("Invalid PDF structure."))).toBe("damaged");
});

test("a page is drawn as wide as asked, but never too large for a canvas", () => {
  expect(scaleFor({ width: 600, height: 900 }, 300)).toBe(0.5);
  const pixels = (width: number, height: number) => {
    const scale = scaleFor({ width, height }, 100_000);
    return [width * scale, height * scale] as const;
  };
  const [width, height] = pixels(600, 900);
  expect(width * height).toBeLessThanOrEqual(2 ** 24 + 1);
  expect(Math.max(...pixels(10, 14_400))).toBeLessThanOrEqual(16_384);
});

// CLAUDE.md: "pdf.js with isEvalSupported: false". From pdf.js 6 there is no such switch because
// there is no eval: this keeps it so when pdf.js is updated.
test("the pdf.js Jerry ships never makes code from text", async () => {
  const sources = await Promise.all([
    import("pdfjs-dist/legacy/build/pdf.mjs?raw"),
    import("pdfjs-dist/legacy/build/pdf.worker.mjs?raw"),
    import("pdfjs-dist/legacy/build/pdf.renderer.mjs?raw"),
  ]);
  for (const { default: code } of sources) {
    expect(code.length).toBeGreaterThan(100_000);
    expect(code.match(/\bnew Function\s*\(|[^\w.$]eval\s*\(/g)).toBeNull();
  }
});
