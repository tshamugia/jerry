import {
  type MouseEvent,
  type PointerEvent,
  type RefObject,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import type { Folder, Selection } from "../../stores/folder";
import { type Layout, rowsCrossed } from "../file-list/layout";
import { selectionOf } from "./commands";
import {
  clear,
  clickRow,
  indexOf,
  type MarqueeMode,
  type Modifiers,
  marquee,
  marqueeMode,
  NO_MODIFIERS,
} from "./model";
import { pastDragThreshold } from "./threshold";

/** Auto-scroll per frame: this much of the distance past the edge, at least 1 px, at most the max. */
const SCROLL_RATE = 0.4;
const SCROLL_MAX_PX = 48;

/** The marquee as drawn, in CSS px from the first row's top left. */
export interface MarqueeRect {
  left: number;
  top: number;
  width: number;
  height: number;
}

interface Press {
  pointer: number;
  /** The button pressed, as `PointerEvent.button` numbers it: 0 left, 2 right. */
  button: number;
  /** Where it started, on the screen and from the first row's top left. */
  clientX: number;
  clientY: number;
  x: number;
  y: number;
  modifiers: Modifiers;
  /** The row clicked when the button comes up without a drag. */
  clickOnUp: number | undefined;
  canMarquee: boolean;
  dragging: boolean;
  /** The selection the marquee started from, and how it changes it. */
  initial: Selection;
  mode: MarqueeMode;
  /** The rows the marquee crosses: `rowsCrossed`'s spans written out, to compare. */
  crossed: string;
}

interface Options {
  folder: Folder;
  /** The rows the list shows. */
  rows: Uint32Array;
  /** Where the view puts them. */
  layout: Layout;
  /** The list's scroll element and the element the rows are positioned in. */
  scroller: RefObject<HTMLElement | null>;
  body: RefObject<HTMLElement | null>;
  /**
   * From the scroll element's start to the first row's, along the axis it scrolls: in Details the
   * column header and the gap under it, in Grid and List the padding.
   */
  margin: number;
  /**
   * A press on a row's icon or name moved past Windows' drag threshold with the button still down:
   * the selection (which holds that row) leaves Jerry in Windows' drag.
   */
  onDragOut: () => void;
}

/**
 * Mouse selection as in Explorer, in every view:
 * - A press on a row's icon or name selects it at once (Ctrl toggles, Shift selects the range);
 *   on a row already selected the click lands on release, so a drag can take the selection.
 *   Dragged past Windows' drag threshold, with the left or the right button, it drags the
 *   selected files out (`onDragOut`).
 * - A press anywhere else, in a row's other columns, between Grid's cells or past the rows, can
 *   become a marquee: it selects the rows it crosses (Ctrl toggles them, Shift adds them) and
 *   scrolls the list when it is dragged past the edges the list scrolls by (top and bottom; in
 *   List left and right). Released without a drag, it clicks the row, or on empty space clears
 *   the selection.
 * - A right press on a row not selected selects it alone.
 */
export function usePointerSelection({
  folder,
  rows,
  layout,
  scroller,
  body,
  margin,
  onDragOut,
}: Options) {
  const [rect, setRect] = useState<MarqueeRect>();
  const press = useRef<Press | undefined>(undefined);
  const pointer = useRef({ x: 0, y: 0 });
  /** A drag just ended: the click that follows isn't one. */
  const dragged = useRef(false);
  const latest = useRef({ rows, layout, margin });
  useEffect(() => {
    latest.current = { rows, layout, margin };
  });

  /** Follows the pointer: the rows crossed and the drawn rectangle. */
  const update = useCallback(() => {
    const p = press.current;
    const view = scroller.current;
    const area = body.current?.getBoundingClientRect();
    if (!p?.dragging || !view || !area) {
      return;
    }
    const { rows, layout, margin } = latest.current;
    const x = pointer.current.x - area.left;
    const y = pointer.current.y - area.top;
    const crossed = rowsCrossed(layout, rows.length, {
      left: Math.min(p.x, x),
      top: Math.min(p.y, y),
      width: Math.abs(x - p.x),
      height: Math.abs(y - p.y),
    });
    const key = crossed.join(";");
    if (key !== p.crossed) {
      p.crossed = key;
      folder.setSelection(marquee(p.initial, rows, crossed, p.mode));
    }
    // Drawn inside the scrolled content only, so it never makes the list longer or wider.
    const width = body.current?.offsetWidth ?? 0;
    const height = body.current?.offsetHeight ?? 0;
    const right = layout.horizontal ? Math.max(width, view.clientWidth - margin) : width;
    const bottom = layout.horizontal ? height : Math.max(height, view.clientHeight - margin);
    const clamp = (value: number, max: number) => Math.min(Math.max(value, 0), max);
    const left = clamp(Math.min(p.x, x), right);
    const top = clamp(Math.min(p.y, y), bottom);
    setRect({
      left,
      top,
      width: clamp(Math.max(p.x, x), right) - left,
      height: clamp(Math.max(p.y, y), bottom) - top,
    });
  }, [folder, scroller, body]);

  // While a marquee is dragged, the list scrolls when the pointer is past the top or bottom of
  // the rows in view (in List the left or right), faster the further past.
  const dragging = rect !== undefined;
  useEffect(() => {
    if (!dragging) {
      return;
    }
    let frame = requestAnimationFrame(function tick() {
      const view = scroller.current;
      if (view) {
        const box = view.getBoundingClientRect();
        const { layout, margin } = latest.current;
        const side = layout.horizontal ? "scrollLeft" : "scrollTop";
        const [start, end, at] = layout.horizontal
          ? [box.left + margin, box.left + view.clientWidth, pointer.current.x]
          : [box.top + margin, box.top + view.clientHeight, pointer.current.y];
        const past = at < start ? at - start : at > end ? at - end : 0;
        const step = Math.min(Math.ceil(Math.abs(past) * SCROLL_RATE), SCROLL_MAX_PX);
        const before = view[side];
        view[side] += Math.sign(past) * step;
        if (view[side] !== before) {
          update();
        }
      }
      frame = requestAnimationFrame(tick);
    });
    return () => cancelAnimationFrame(frame);
  }, [dragging, scroller, update]);

  const end = useCallback(() => {
    press.current = undefined;
    setRect(undefined);
  }, []);

  const onPointerDown = (event: PointerEvent<HTMLElement>) => {
    const target = event.target as Element;
    const area = body.current;
    // The scroll bars are the list itself; the column header has its own clicks.
    if (target === event.currentTarget || !area || isHeader(target)) {
      return;
    }
    const modifiers = { ctrl: event.ctrlKey, shift: event.shiftKey };
    const selection = selectionOf(folder.store.getState());
    const row = target.closest<HTMLElement>("[data-id]");
    const id = row ? Number(row.dataset.id) : undefined;
    const index = indexOf(rows, id);
    const onItem = index !== undefined && target.closest("[data-item]") !== null;

    if (event.button === 2) {
      if (index !== undefined && id !== undefined && !selection.selected.has(id)) {
        folder.setSelection(clickRow(selection, rows, index, NO_MODIFIERS));
      } else if (index === undefined && !modifiers.ctrl && !modifiers.shift) {
        folder.setSelection(clear(selection));
      }
      // A right press on an item can drag it out, as in Explorer: Windows asks on the drop.
      press.current = onItem
        ? { ...pressAt(event, area), clickOnUp: undefined, canMarquee: false, initial: selection }
        : undefined;
      return;
    }
    if (event.button !== 0) {
      return;
    }

    let clickOnUp: number | undefined;
    if (index !== undefined && id !== undefined) {
      const selected = selection.selected.has(id);
      if (onItem && !(selected && !modifiers.shift)) {
        folder.setSelection(clickRow(selection, rows, index, modifiers));
      } else {
        clickOnUp = id;
      }
    } else if (!modifiers.ctrl && !modifiers.shift) {
      folder.setSelection(clear(selection));
    }

    press.current = { ...pressAt(event, area), clickOnUp, canMarquee: !onItem, initial: selection };
    pointer.current = { x: event.clientX, y: event.clientY };
    dragged.current = false;
  };

  const onPointerMove = (event: PointerEvent<HTMLElement>) => {
    const p = press.current;
    if (!p || event.pointerId !== p.pointer) {
      return;
    }
    pointer.current = { x: event.clientX, y: event.clientY };
    if (!p.dragging) {
      if (!pastDragThreshold(event.clientX - p.clientX, event.clientY - p.clientY)) {
        return;
      }
      if (!p.canMarquee) {
        // Windows runs the drag from here on: the page hears no release, so the press ends now,
        // and a click it deferred to the release (on a row already selected) never comes.
        if (held(event, p.button)) {
          end();
          onDragOut();
        }
        return;
      }
      p.dragging = true;
      p.initial = selectionOf(folder.store.getState());
      // Only now: a captured pointer's click and double click go to the list, not to the row.
      event.currentTarget.setPointerCapture?.(event.pointerId);
    }
    update();
  };

  const onPointerUp = (event: PointerEvent<HTMLElement>) => {
    const p = press.current;
    if (!p || event.pointerId !== p.pointer) {
      return;
    }
    end();
    dragged.current = p.dragging;
    if (!p.dragging && p.clickOnUp !== undefined) {
      const index = indexOf(latest.current.rows, p.clickOnUp);
      if (index !== undefined) {
        const selection = selectionOf(folder.store.getState());
        folder.setSelection(clickRow(selection, latest.current.rows, index, p.modifiers));
      }
    }
  };

  /** Whether a click is the end of a marquee, not a click on a row. */
  const wasDrag = (event: MouseEvent) => {
    const was = dragged.current;
    dragged.current = false;
    return was || event.button !== 0;
  };

  return {
    rect,
    wasDrag,
    handlers: {
      onPointerDown,
      onPointerMove,
      onPointerUp,
      onPointerCancel: end,
      onLostPointerCapture: (event: PointerEvent<HTMLElement>) => {
        if (press.current?.pointer === event.pointerId) {
          end();
        }
      },
      /** Wheel scrolling while dragging moves the marquee's end with the rows. */
      onScroll: update,
    },
  };
}

/** A new press, before what depends on where it landed. */
function pressAt(
  event: PointerEvent<HTMLElement>,
  area: HTMLElement,
): Omit<Press, "clickOnUp" | "canMarquee" | "initial"> {
  const box = area.getBoundingClientRect();
  const modifiers = { ctrl: event.ctrlKey, shift: event.shiftKey };
  return {
    pointer: event.pointerId,
    button: event.button,
    clientX: event.clientX,
    clientY: event.clientY,
    x: event.clientX - box.left,
    y: event.clientY - box.top,
    modifiers,
    dragging: false,
    mode: marqueeMode(modifiers),
    crossed: "",
  };
}

/** Whether `button` (0 left, 2 right) is still down during a pointer move. */
function held(event: PointerEvent, button: number): boolean {
  const mask = button === 2 ? 2 : 1;
  return (event.buttons & mask) !== 0;
}

function isHeader(target: Element): boolean {
  const row = target.closest('[role="row"]');
  return row !== null && !row.hasAttribute("data-id");
}
