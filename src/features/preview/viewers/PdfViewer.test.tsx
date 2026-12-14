import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test, vi } from "vitest";
import type { BoxSize } from "../../../ui/useBoxSize";
import { fakeBoxes } from "../../../ui/useBoxSize.testing";
import PdfViewer from "./PdfViewer";
import { openPdf, type PdfDocument, type PdfFile } from "./pdf";
import type { FileDetails } from "./viewers";

vi.mock("./pdf", async (original) => ({
  ...(await original<typeof import("./pdf")>()),
  openPdf: vi.fn(),
}));
// The real one needs what jsdom hasn't; these tests never open a file with it.
vi.mock("pdfjs-dist/legacy/build/pdf.mjs", () => ({ PDFDataRangeTransport: class {} }));

/** jsdom lays nothing out: the stage is as tall as one page and a bit, its content as it says. */
const STAGE: BoxSize = { width: 200, height: 320 };
const layout: Record<string, (element: HTMLElement) => number> = {
  clientHeight: () => STAGE.height,
  offsetHeight: () => STAGE.height,
  offsetWidth: () => STAGE.width,
  scrollHeight: (element) =>
    Number.parseFloat(element.querySelector<HTMLElement>("[style*=height]")?.style.height ?? "0"),
};
const own = Object.keys(layout).map(
  (name) => [name, Object.getOwnPropertyDescriptor(HTMLElement.prototype, name)] as const,
);
beforeAll(() => {
  for (const [name, value] of Object.entries(layout)) {
    Object.defineProperty(HTMLElement.prototype, name, {
      configurable: true,
      get(this: HTMLElement) {
        return value(this);
      },
    });
  }
  HTMLElement.prototype.scrollTo = function scrollTo(
    this: HTMLElement,
    to?: ScrollToOptions | number,
  ) {
    this.scrollTop = typeof to === "object" ? (to.top ?? 0) : 0;
    fireEvent.scroll(this);
  } as typeof HTMLElement.prototype.scrollTo;
});
afterAll(() => {
  for (const [name, descriptor] of own) {
    if (descriptor) Object.defineProperty(HTMLElement.prototype, name, descriptor);
    else Reflect.deleteProperty(HTMLElement.prototype, name);
  }
});

/** A promise the test settles itself. */
function deferred<T>() {
  let resolve: (value: T) => void = () => {};
  let reject: (error: unknown) => void = () => {};
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

/** A document of `pages` A4 pages whose drawing the test finishes itself. */
function fakePdf(pages: number, details: FileDetails = { pages }) {
  const painted: { index: number; width: number; cancelled: boolean }[] = [];
  const drawings = new Map<number, ReturnType<typeof deferred<HTMLCanvasElement>>>();
  const document_: PdfDocument = {
    pages,
    pageSize: async () => ({ width: 600, height: 900 }),
    paint(index, width) {
      const painting = { index, width, cancelled: false };
      painted.push(painting);
      const drawing = deferred<HTMLCanvasElement>();
      drawings.set(index, drawing);
      return {
        canvas: drawing.promise,
        cancel: () => {
          painting.cancelled = true;
          drawing.reject(new Error("cancelled"));
        },
      };
    },
    details: async () => details,
  };
  const opened = deferred<PdfDocument>();
  const close = vi.fn();
  let lost: (error: unknown) => void = () => {};
  vi.mocked(openPdf).mockImplementation((_url, onLost): PdfFile => {
    lost = onLost;
    return { opened: opened.promise, close };
  });
  return {
    painted,
    close,
    open: () => act(async () => opened.resolve(document_)),
    refuse: (error: unknown) => act(async () => opened.reject(error)),
    lose: (error: unknown) => act(async () => lost(error)),
    draw: (index: number) =>
      act(async () => drawings.get(index)?.resolve(document.createElement("canvas"))),
    breakPage: (index: number) =>
      act(async () => drawings.get(index)?.reject(new Error("broken page"))),
  };
}

let boxes: ReturnType<typeof fakeBoxes>;
beforeEach(() => {
  boxes = fakeBoxes({ width: STAGE.width - 20, height: STAGE.height });
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.mocked(openPdf).mockReset();
});

function show() {
  const onFail = vi.fn();
  const onDetails = vi.fn();
  const view = render(
    <PdfViewer
      url="http://asset.localhost/preview-1"
      name="plan.pdf"
      stage="h-8"
      cover={<i>thumbnail</i>}
      onFail={onFail}
      onDetails={onDetails}
    />,
  );
  boxes.measure();
  return { ...view, onFail, onDetails };
}

const button = (name: string) => screen.getByRole("button", { name });

test("the first page is drawn first, alone; then the ones near it", async () => {
  const pdf = fakePdf(12, { pages: 12, title: "LAN layout" });
  const { onDetails } = show();
  expect(screen.getByText("thumbnail")).toBeInTheDocument();
  await pdf.open();
  expect(await screen.findByText("Page 1 of 12")).toBeInTheDocument();
  await waitFor(() => expect(pdf.painted.map((page) => page.index)).toContain(0));
  expect(pdf.painted.map((page) => page.index)).not.toContain(1);
  expect(screen.getByText("thumbnail")).toBeInTheDocument();
  expect(onDetails).toHaveBeenCalledWith({ pages: 12, title: "LAN layout" });

  await pdf.draw(0);
  expect(screen.queryByText("thumbnail")).toBeNull();
  expect(screen.getByRole("img", { name: "Page 1" }).querySelector("canvas")).not.toBeNull();
  await waitFor(() => expect(pdf.painted.map((page) => page.index)).toContain(1));
  // As wide as the stage; far pages aren't drawn, or even there.
  expect(pdf.painted.every((page) => page.width === 180)).toBe(true);
  expect(screen.queryByRole("img", { name: "Page 9" })).toBeNull();
});

test("the pager goes from page to page and follows the scrolling", async () => {
  const pdf = fakePdf(12);
  show();
  await pdf.open();
  await waitFor(() => expect(pdf.painted.length).toBeGreaterThan(0));
  await pdf.draw(0);
  expect(button("Previous page")).toBeDisabled();

  fireEvent.click(button("Next page"));
  expect(await screen.findByText("Page 2 of 12")).toBeInTheDocument();
  fireEvent.click(button("Previous page"));
  expect(await screen.findByText("Page 1 of 12")).toBeInTheDocument();

  // A page is 270 px tall at this width, with 10 px between two.
  const scroller = screen.getByRole("region", { name: "plan.pdf" });
  scroller.scrollTop = 5 * 280;
  fireEvent.scroll(scroller);
  expect(await screen.findByText("Page 6 of 12")).toBeInTheDocument();
  await waitFor(() => expect(pdf.painted.map((page) => page.index)).toContain(5));
  // At the end it is the last one, though the middle of the stage may be on the one before.
  scroller.scrollTop = 12 * 280 + 10 - STAGE.height;
  fireEvent.scroll(scroller);
  expect(await screen.findByText("Page 12 of 12")).toBeInTheDocument();
  expect(button("Next page")).toBeDisabled();
});

test("a PDF that can't be opened says why", async () => {
  const locked = fakePdf(1);
  const { onFail } = show();
  await locked.refuse(Object.assign(new Error("No password given"), { name: "PasswordException" }));
  expect(onFail).toHaveBeenCalledWith("password");
});

test("a first page that can't be drawn fails the file; a later one says so in its place", async () => {
  const pdf = fakePdf(3);
  const { onFail } = show();
  await pdf.open();
  await waitFor(() => expect(pdf.painted.length).toBeGreaterThan(0));
  await pdf.draw(0);
  await waitFor(() => expect(pdf.painted.map((page) => page.index)).toContain(1));
  await pdf.breakPage(1);
  expect(await screen.findByText("This page can't be shown")).toBeInTheDocument();
  expect(onFail).not.toHaveBeenCalled();
});

test("a first page that can't be drawn means the file can't be shown", async () => {
  const pdf = fakePdf(3);
  const { onFail } = show();
  await pdf.open();
  await waitFor(() => expect(pdf.painted.length).toBeGreaterThan(0));
  await pdf.breakPage(0);
  expect(onFail).toHaveBeenCalledWith("damaged");
});

test("a file that can't be read any further fails once, and a closed one not at all", async () => {
  const pdf = fakePdf(3);
  const { onFail, unmount } = show();
  await pdf.open();
  await waitFor(() => expect(pdf.painted.length).toBeGreaterThan(0));
  await pdf.lose(new Error("gone"));
  await pdf.lose(new Error("gone"));
  expect(onFail).toHaveBeenCalledOnce();

  unmount();
  expect(pdf.close).toHaveBeenCalledOnce();
  expect(pdf.painted.every((page) => page.cancelled)).toBe(true);
  expect(onFail).toHaveBeenCalledOnce();
});
