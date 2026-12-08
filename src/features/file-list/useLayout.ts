import { type RefObject, useLayoutEffect, useMemo, useState } from "react";
import type { Density, View } from "../../ipc";
import { detailsLayout, gridLayout, type Layout, listLayout } from "./layout";

/**
 * The views' sizes, from the design tokens (`design/tokens.css`), and what tests fall back to:
 * jsdom lays nothing out and has no styles.
 */
const TOKENS = {
  /** The density's row height: Details' rows and List's. */
  row: ["--jerry-row-h", 30],
  gridRow: ["--jerry-grid-row-h", 124],
  /** Between Grid's cells and List's columns. */
  gap: ["--jerry-grid-gap", 4],
  gridCellMin: ["--jerry-grid-cell-min-w", 104],
  gridThumb: ["--jerry-grid-thumb-w", 92],
  gridIcon: ["--jerry-grid-icon", 64],
  listMin: ["--jerry-list-col-min-w", 160],
  listMax: ["--jerry-list-col-max-w", 360],
} as const;

export type Sizes = Record<keyof typeof TOKENS, number>;

/** The views' sizes in CSS px, read again when the density changes. */
export function useSizes(density: Density): Sizes {
  // biome-ignore lint/correctness/useExhaustiveDependencies: the tokens follow the density.
  return useMemo(() => {
    const style = getComputedStyle(document.documentElement);
    const read = ([name, fallback]: readonly [string, number]) =>
      Number.parseFloat(style.getPropertyValue(name)) || fallback;
    return {
      row: read(TOKENS.row),
      gridRow: read(TOKENS.gridRow),
      gap: read(TOKENS.gap),
      gridCellMin: read(TOKENS.gridCellMin),
      gridThumb: read(TOKENS.gridThumb),
      gridIcon: read(TOKENS.gridIcon),
      listMin: read(TOKENS.listMin),
      listMax: read(TOKENS.listMax),
    };
  }, [density]);
}

/**
 * The list's scroll element as it is laid out: the room it shows (without its scroll bars) and
 * where its rows start in it (`left`, `top`: past the column header and padding).
 */
export interface Viewport {
  width: number;
  height: number;
  left: number;
  top: number;
}

/** `scroller`'s viewport, measured before the first paint and again whenever it resizes. */
export function useViewport(
  scroller: RefObject<HTMLElement | null>,
  body: RefObject<HTMLElement | null>,
): Viewport | undefined {
  const [viewport, setViewport] = useState<Viewport>();
  useLayoutEffect(() => {
    const view = scroller.current;
    if (!view) {
      return;
    }
    const measure = () => {
      const next = {
        width: view.clientWidth,
        height: view.clientHeight,
        left: body.current?.offsetLeft ?? 0,
        top: body.current?.offsetTop ?? 0,
      };
      setViewport((was) =>
        was &&
        was.width === next.width &&
        was.height === next.height &&
        was.left === next.left &&
        was.top === next.top
          ? was
          : next,
      );
    };
    measure();
    if (typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver(measure);
    observer.observe(view);
    return () => observer.disconnect();
  }, [scroller, body]);
  return viewport;
}

/** The view's layout for the viewport: Grid's columns follow its width, List's rows its height. */
export function useLayout(
  view: View,
  sizes: Sizes,
  viewport: Viewport | undefined,
  listColumn: number,
): Layout {
  const { width = 0, height = 0, left = 0, top = 0 } = viewport ?? {};
  return useMemo(() => {
    switch (view) {
      case "details":
        return detailsLayout(sizes.row);
      case "grid":
        return gridLayout(width - 2 * left, {
          rowHeight: sizes.gridRow,
          gap: sizes.gap,
          minWidth: sizes.gridCellMin,
        });
      case "list":
        return listLayout(height - 2 * top, sizes.row, listColumn, sizes.gap);
    }
  }, [view, sizes, width, height, left, top, listColumn]);
}

/** A List item's own width besides its name: 8 px padding at each side, the icon and the gap after it. */
const LIST_ITEM_CHROME = 8 + 16 + 8 + 8;
/** Names measured for List's column width: the longest by length. */
const MEASURED = 16;

/**
 * List's column width (#68): as wide as the longest names `rows` show need, as Explorer's List
 * view is, within the tokens' minimum and maximum and never wider than the list. The names are
 * measured in the list's font; only the longest few by length, so a folder of 100 000 costs one
 * pass over the names. Only while `enabled` (the List view).
 */
export function useListColumn(
  enabled: boolean,
  rows: Uint32Array,
  names: readonly string[],
  sizes: Sizes,
  viewport: Viewport | undefined,
  scroller: RefObject<HTMLElement | null>,
): number {
  const room = viewport ? viewport.width - 2 * viewport.left - sizes.gap : 0;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `names` grows in place with `rows`; `sizes` change with the font.
  const text = useMemo(
    () => (enabled ? widest(longestNames(rows, names, MEASURED), scroller.current) : 0),
    [enabled, rows, sizes, scroller],
  );
  const max = room > 0 ? Math.min(sizes.listMax, room) : sizes.listMax;
  return Math.round(Math.min(max, Math.max(sizes.listMin, text + LIST_ITEM_CHROME)));
}

/** The `count` longest of the names `rows` show, by length. */
export function longestNames(rows: Uint32Array, names: readonly string[], count: number): string[] {
  const longest: string[] = [];
  for (const id of rows) {
    const name = names[id] ?? "";
    if (longest.length === count && name.length <= (longest.at(-1)?.length ?? 0)) {
      continue;
    }
    let at = longest.findIndex((each) => each.length < name.length);
    if (at < 0) at = longest.length;
    longest.splice(at, 0, name);
    if (longest.length > count) longest.pop();
  }
  return longest;
}

/**
 * The width of the widest of `names` in `element`'s font, in CSS px. Without a canvas to measure
 * with (tests), an estimate from their length.
 */
function widest(names: readonly string[], element: HTMLElement | null): number {
  const style = element ? getComputedStyle(element) : undefined;
  const context =
    typeof OffscreenCanvas === "undefined" ? undefined : new OffscreenCanvas(1, 1).getContext("2d");
  if (!context || !style) {
    const size = Number.parseFloat(style?.fontSize ?? "") || 13;
    return Math.max(0, ...names.map((name) => name.length * size * 0.6));
  }
  context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
  return Math.max(0, ...names.map((name) => context.measureText(name).width));
}
