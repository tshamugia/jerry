import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useEffectEvent, useLayoutEffect, useRef, useState } from "react";
import { strings } from "../../../strings";
import { NextIcon, PreviousIcon } from "../../../ui/icons";
import { type BoxSize, useBoxSize } from "../../../ui/useBoxSize";
import { useSettled } from "../hooks";
import { openPdf, type PdfDocument, pdfFailure } from "./pdf";
import { Stage, ViewerButton, ViewerControls } from "./Stage";
import type { ViewerProps } from "./viewers";

const t = strings.preview.viewer;

/** Around the pages and between them, as the thumbnail's inset (`p-2.5`). */
const PADDING = 10;
/** How long the stage's width must stay put before pages are drawn again for it. */
const RESIZE_MS = 150;
/** A4, for a page whose size isn't known yet. */
const A4: BoxSize = { width: 595, height: 842 };

/**
 * A PDF's pages under one another, as wide as the stage: the first page is drawn first, the
 * others as they come near. The pager goes from page to page and says which one it is.
 */
export default function PdfViewer({ url, name, stage, cover, onFail, onDetails }: ViewerProps) {
  const [pdf, setPdf] = useState<PdfDocument>();
  /** Page sizes by index, as they become known. */
  const [sizes, setSizes] = useState<ReadonlyMap<number, BoxSize>>(new Map());
  const [firstDrawn, setFirstDrawn] = useState(false);
  const [page, setPage] = useState(0);

  const learnSize = (index: number, size: BoxSize) =>
    setSizes((known) => (known.has(index) ? known : new Map(known).set(index, size)));
  const fail = useEffectEvent((error: unknown) => onFail(pdfFailure(error)));
  const opened = useEffectEvent((document: PdfDocument, first: BoxSize) => {
    learnSize(0, first);
    setPdf(document);
    void document.details().then(onDetails, () => onDetails?.({ pages: document.pages }));
  });
  useEffect(() => {
    let live = true;
    const lost = (error: unknown) => {
      if (live) {
        live = false;
        fail(error);
      }
    };
    const file = openPdf(url, lost);
    file.opened
      .then(async (document) => {
        const first = await document.pageSize(0);
        if (live) {
          opened(document, first);
        }
      })
      .catch(lost);
    return () => {
      live = false;
      file.close();
    };
  }, [url]);

  const frame = useRef<HTMLDivElement>(null);
  const scroller = useRef<HTMLDivElement>(null);
  const outer = useBoxSize(frame);
  const inner = useBoxSize(scroller);
  const pages = pdf?.pages ?? 0;
  const firstSize = sizes.get(0) ?? A4;
  const heightAt = (index: number, width: number) => {
    const size = sizes.get(index) ?? firstSize;
    return Math.max(1, Math.round((width * size.height) / size.width));
  };
  // Whether there is a scrollbar is settled from the box without one, so it can't come and go.
  const scrolls =
    pages > 1 || (outer !== undefined && heightAt(0, outer.width - 2 * PADDING) > outer.height);
  const width = inner?.width ?? 0;
  const drawnWidth = Number(useSettled(String(width), RESIZE_MS));

  const virtualizer = useVirtualizer({
    count: width > 0 ? pages : 0,
    getScrollElement: () => scroller.current,
    estimateSize: (index) => heightAt(index, width),
    gap: PADDING,
    paddingStart: PADDING,
    paddingEnd: PADDING,
    overscan: 1,
  });
  // Heights follow the width and the sizes; the place in the document stays.
  const shown = useRef(width);
  // biome-ignore lint/correctness/useExhaustiveDependencies: measures again for those two.
  useLayoutEffect(() => {
    const view = scroller.current;
    const share = view && view.scrollHeight > 0 ? view.scrollTop / view.scrollHeight : 0;
    virtualizer.measure();
    if (view && shown.current !== width && shown.current > 0) {
      requestAnimationFrame(() => {
        view.scrollTop = share * view.scrollHeight;
      });
    }
    shown.current = width;
  }, [virtualizer, width, sizes]);

  /** The page at the middle of the stage; the last one once it is scrolled to the end. */
  const follow = () => {
    const view = scroller.current;
    if (view && pages > 0) {
      const atEnd = view.scrollTop + view.clientHeight >= view.scrollHeight - 1;
      const middle = virtualizer.getVirtualItemForOffset(view.scrollTop + view.clientHeight / 2);
      setPage(atEnd ? pages - 1 : (middle?.index ?? 0));
    }
  };
  const goTo = (index: number) => {
    virtualizer.scrollToIndex(index, { align: "start" });
    setPage(index);
  };

  return (
    <>
      <Stage className={stage} cover={firstDrawn ? undefined : cover} loading={!firstDrawn}>
        <div ref={frame} className="absolute inset-0">
          <section
            ref={scroller}
            aria-label={name}
            onScroll={follow}
            className={`size-full overscroll-contain px-2.5 ${scrolls ? "overflow-y-scroll" : "overflow-hidden"} ${firstDrawn ? "" : "invisible"}`}
          >
            <div className="flex min-h-full flex-col justify-center">
              <div className="relative shrink-0" style={{ height: virtualizer.getTotalSize() }}>
                {pdf &&
                  virtualizer.getVirtualItems().map((item) => (
                    <PdfPage
                      key={item.key}
                      pdf={pdf}
                      index={item.index}
                      top={item.start}
                      height={item.size}
                      width={drawnWidth}
                      // The first page has the workers to itself.
                      draw={firstDrawn || item.index === 0}
                      onSize={learnSize}
                      onDrawn={() => setFirstDrawn(true)}
                      onBroken={fail}
                    />
                  ))}
              </div>
            </div>
          </section>
        </div>
      </Stage>
      <ViewerControls>
        <ViewerButton label={t.previousPage} disabled={page === 0} onClick={() => goTo(page - 1)}>
          <PreviousIcon />
        </ViewerButton>
        {pdf && <span>{t.pageOf(page + 1, pages)}</span>}
        <ViewerButton
          label={t.nextPage}
          disabled={page >= pages - 1}
          onClick={() => goTo(page + 1)}
        >
          <NextIcon />
        </ViewerButton>
      </ViewerControls>
    </>
  );
}

/**
 * One page: blank paper of its size until it is drawn. Drawn again for another width, with the
 * old drawing stretched until the new one is ready. The first page that can't be drawn fails
 * the document (`onBroken`); another one says so in its place.
 */
function PdfPage({
  pdf,
  index,
  top,
  height,
  width,
  draw,
  onSize,
  onDrawn,
  onBroken,
}: {
  pdf: PdfDocument;
  index: number;
  top: number;
  height: number;
  width: number;
  draw: boolean;
  onSize: (index: number, size: BoxSize) => void;
  onDrawn: () => void;
  onBroken: (error: unknown) => void;
}) {
  const paper = useRef<HTMLDivElement>(null);
  const [broken, setBroken] = useState(false);
  const learnSize = useEffectEvent(onSize);
  const drawn = useEffectEvent(onDrawn);
  const failed = useEffectEvent((error: unknown) => {
    if (index === 0) {
      onBroken(error);
    } else {
      setBroken(true);
    }
  });

  useEffect(() => {
    if (!draw || width <= 0) {
      return;
    }
    let live = true;
    void pdf.pageSize(index).then(
      (size) => live && learnSize(index, size),
      () => undefined,
    );
    const painting = pdf.paint(index, width * (globalThis.devicePixelRatio || 1));
    painting.canvas.then(
      (canvas) => {
        if (live) {
          canvas.className = "block size-full";
          paper.current?.replaceChildren(canvas);
          drawn();
        }
      },
      (error) => {
        if (live) {
          failed(error);
        }
      },
    );
    return () => {
      live = false;
      painting.cancel();
    };
  }, [pdf, index, width, draw]);

  return (
    <div
      role="img"
      aria-label={t.page(index + 1)}
      className="absolute inset-x-0 bg-paper shadow-paper"
      style={{ transform: `translateY(${top}px)`, height }}
    >
      <div ref={paper} className="size-full" />
      {broken && (
        <p className="absolute inset-0 flex items-center justify-center bg-pane p-2.5 text-center text-fg-2 text-small">
          {t.brokenPage}
        </p>
      )}
    </div>
  );
}
