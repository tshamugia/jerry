import {
  type PointerEvent,
  type RefObject,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { strings } from "../../../strings";
import { MinusIcon, PlusIcon } from "../../../ui/icons";
import { type BoxSize, useBoxSize } from "../../../ui/useBoxSize";
import { whyFailed } from "./failure";
import { Stage, ViewerButton, ViewerControls } from "./Stage";
import { extensionOf, type ViewerProps } from "./viewers";
import { fitZoom, maxZoom, toggledZoom, wheelFactor, ZOOM_STEP, zoomBy } from "./zoom";

const t = strings.preview.viewer;

/**
 * An image, always as an `<img>`: an SVG in one runs no script and loads nothing it links to.
 * It fits the stage; the buttons, Ctrl+wheel and a double click zoom, and a drag moves what
 * doesn't fit.
 */
export default function ImageViewer({ url, name, stage, cover, onFail, onDetails }: ViewerProps) {
  const vector = extensionOf(name) === "svg";
  const scroller = useRef<HTMLDivElement>(null);
  const image = useRef<HTMLImageElement>(null);
  const box = useBoxSize(scroller);
  /** The image's own size, once it has loaded. */
  const [size, setSize] = useState<BoxSize>();
  /** The zoom the user set; none fits the stage, whatever its size. */
  const [chosen, setChosen] = useState<number>();
  // Scrollbars take room from the box: what fits is settled before there are any.
  const [whole, setWhole] = useState<BoxSize>();
  if (chosen === undefined && box !== whole) {
    setWhole(box);
  }

  const ratio = globalThis.devicePixelRatio || 1;
  const fit = size && whole ? fitZoom(size, whole, ratio, vector) : 1;
  // A cached image can load before the box is measured. Shown at its full size until then, a large
  // photo would hold up the window's drawing while all of it is decoded.
  const ready = size !== undefined && whole !== undefined;
  const zoom = Math.max(chosen ?? fit, fit);
  const zoomed = zoom > fit;

  /** The point of the image that stays where it is while the zoom changes. */
  const anchor = useRef<{ x: number; y: number; clientX: number; clientY: number }>(undefined);
  const zoomTo = (next: number, at?: { clientX: number; clientY: number }) => {
    const shown = image.current?.getBoundingClientRect();
    const view = scroller.current?.getBoundingClientRect();
    if (shown && view) {
      const clientX = at?.clientX ?? view.left + view.width / 2;
      const clientY = at?.clientY ?? view.top + view.height / 2;
      anchor.current = {
        x: (clientX - shown.left) / shown.width,
        y: (clientY - shown.top) / shown.height,
        clientX,
        clientY,
      };
    }
    setChosen(next > fit ? next : undefined);
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once the new zoom is laid out.
  useLayoutEffect(() => {
    const shown = image.current?.getBoundingClientRect();
    const at = anchor.current;
    if (shown && at && scroller.current) {
      scroller.current.scrollLeft += shown.left + at.x * shown.width - at.clientX;
      scroller.current.scrollTop += shown.top + at.y * shown.height - at.clientY;
    }
    anchor.current = undefined;
  }, [zoom]);

  // React's own wheel listener is passive, so it couldn't keep the wheel from scrolling.
  const onWheel = useEffectEvent((event: WheelEvent) => {
    if (event.ctrlKey && ready) {
      event.preventDefault();
      zoomTo(zoomBy(zoom, wheelFactor(event.deltaY), fit), event);
    }
  });
  useEffect(() => {
    const view = scroller.current;
    const turn = (event: WheelEvent) => onWheel(event);
    view?.addEventListener("wheel", turn, { passive: false });
    return () => view?.removeEventListener("wheel", turn);
  }, []);

  const pan = usePan(scroller);

  return (
    <>
      <Stage className={stage} cover={ready ? undefined : cover} loading={!ready}>
        <section
          ref={scroller}
          aria-label={name}
          className={`absolute inset-0 flex p-2.5 ${zoomed ? "cursor-grab overflow-auto overscroll-contain active:cursor-grabbing" : "overflow-hidden"}`}
          // On the box, not the image: a pressed pointer belongs to the box while it pans.
          onDoubleClick={(event) => ready && zoomTo(toggledZoom(zoom, fit), event)}
          {...(zoomed && pan)}
        >
          <img
            ref={image}
            src={url}
            alt={name}
            draggable={false}
            decoding="async"
            className={`m-auto max-w-none shrink-0 ${ready ? "" : "invisible absolute"}`}
            style={
              ready
                ? { width: (size.width * zoom) / ratio, height: (size.height * zoom) / ratio }
                : undefined
            }
            onLoad={(event) => {
              const { naturalWidth, naturalHeight } = event.currentTarget;
              // An SVG may have no size of its own.
              setSize({ width: naturalWidth || 300, height: naturalHeight || 150 });
              if (!vector) {
                onDetails?.({ width: naturalWidth, height: naturalHeight });
              }
            }}
            onError={() => void whyFailed(url).then(onFail)}
          />
        </section>
      </Stage>
      <ViewerControls>
        <ViewerButton
          label={t.zoomOut}
          disabled={!zoomed}
          onClick={() => zoomTo(zoomBy(zoom, 1 / ZOOM_STEP, fit))}
        >
          <MinusIcon />
        </ViewerButton>
        {ready && (
          <button
            type="button"
            title={zoomed ? t.fit : t.actualSize}
            className="h-viewer-btn min-w-12 rounded-ctrl hover:bg-hover"
            onClick={() => zoomTo(toggledZoom(zoom, fit))}
          >
            {t.zoom(zoom)}
          </button>
        )}
        <ViewerButton
          label={t.zoomIn}
          disabled={!ready || zoom >= maxZoom(fit)}
          onClick={() => zoomTo(zoomBy(zoom, ZOOM_STEP, fit))}
        >
          <PlusIcon />
        </ViewerButton>
      </ViewerControls>
    </>
  );
}

/** Dragging inside `scroller` moves its content, like a sheet under the hand. */
function usePan(scroller: RefObject<HTMLElement | null>) {
  const from = useRef<{ x: number; y: number; left: number; top: number }>(undefined);
  const drop = () => {
    from.current = undefined;
  };
  return {
    onPointerDown(event: PointerEvent<HTMLElement>) {
      const view = scroller.current;
      // A press on a scrollbar is the scrollbar's.
      if (event.button !== 0 || !view || event.target === view) {
        return;
      }
      view.setPointerCapture(event.pointerId);
      from.current = {
        x: event.clientX,
        y: event.clientY,
        left: view.scrollLeft,
        top: view.scrollTop,
      };
    },
    onPointerMove(event: PointerEvent<HTMLElement>) {
      const view = scroller.current;
      const start = from.current;
      if (view && start) {
        view.scrollLeft = start.left - (event.clientX - start.x);
        view.scrollTop = start.top - (event.clientY - start.y);
      }
    },
    onPointerUp: drop,
    onPointerCancel: drop,
  };
}
