import type { Flow, Page, Span } from "../selection/model";

/**
 * Where a view puts its rows (Tech PRD «ფაილების სია»), as lines along the axis the list scrolls,
 * `perLine` rows to a line. Details: rows one under another, each the list's whole width. Grid:
 * cells side by side in lines that go down. List: rows one under another in columns that go
 * right. Positions are CSS px from the first row's top left (the list's body, past its header and
 * padding), and every row has one whether it is in the DOM or not, so the marquee, the keys and
 * scrolling reach rows the virtualizer hasn't rendered.
 */
export interface Layout extends Flow {
  /** List scrolls sideways; Details and Grid scroll down. */
  horizontal: boolean;
  /** From a line's start to the next one's, along the scroll axis. */
  lineSize: number;
  /** A row's length along the scroll axis: its line's, less the gap after it. */
  along: number;
  /** From a row's start to the next one's across its line; 0 in Details, where a row is its line. */
  acrossStep: number;
  /** A row's width across its line (none in Details: the list's). */
  across: number;
}

/** A row's box, or the marquee's, in CSS px from the first row's top left. */
export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Details: rows of the density's height, one under another. */
export function detailsLayout(rowHeight: number): Layout {
  return {
    kind: "rows",
    perLine: 1,
    horizontal: false,
    lineSize: rowHeight,
    along: rowHeight,
    acrossStep: 0,
    across: 0,
  };
}

/** The Grid view's sizes (design: «Grid view»), in CSS px. */
export interface GridSizes {
  rowHeight: number;
  gap: number;
  /** A cell narrower than this costs the grid a column. */
  minWidth: number;
}

/**
 * Grid: as many columns as cells of at least `minWidth` fit in `width` (the list's, less its
 * padding), at least one; the cells share the width, `gap` apart, in whole pixels.
 */
export function gridLayout(width: number, { rowHeight, gap, minWidth }: GridSizes): Layout {
  const columns = Math.max(1, Math.floor((width + gap) / (minWidth + gap)));
  const cell = Math.max(1, Math.floor((width - gap * (columns - 1)) / columns));
  return {
    kind: "grid",
    perLine: columns,
    horizontal: false,
    lineSize: rowHeight + gap,
    along: rowHeight,
    acrossStep: cell + gap,
    across: cell,
  };
}

/**
 * List: columns `columnWidth` wide (a `gap` between them), each with as many rows of `rowHeight`
 * as fit in `height` (the list's, less its padding), at least one.
 */
export function listLayout(
  height: number,
  rowHeight: number,
  columnWidth: number,
  gap: number,
): Layout {
  return {
    kind: "columns",
    perLine: Math.max(1, Math.floor(height / rowHeight)),
    horizontal: true,
    lineSize: columnWidth + gap,
    along: columnWidth,
    acrossStep: rowHeight,
    across: rowHeight,
  };
}

/** The lines `count` rows take. */
export function lineCount(layout: Layout, count: number): number {
  return Math.ceil(count / layout.perLine);
}

/** Row `index`'s box; in Details its width is 0: the row is as wide as the list. */
export function boxOf(layout: Layout, index: number): Box {
  const along = Math.floor(index / layout.perLine) * layout.lineSize;
  const across = (index % layout.perLine) * layout.acrossStep;
  return layout.horizontal
    ? { left: along, top: across, width: layout.along, height: layout.across }
    : { left: across, top: along, width: layout.across, height: layout.along };
}

/**
 * The lines among `lines` that a stretch from `from` to `to` (either order) overlaps, as
 * `[first, last]`; `first > last` when it overlaps none. Lines start `step` apart and are `size`
 * long: the gap after one belongs to none.
 */
function linesCrossed(
  from: number,
  to: number,
  step: number,
  size: number,
  lines: number,
): [number, number] {
  const low = Math.min(from, to);
  const high = Math.max(from, to);
  if (high <= 0 || lines === 0) {
    return [0, -1];
  }
  const first = low <= 0 ? 0 : Math.floor(low / step) + (low % step >= size ? 1 : 0);
  const last = Math.min(lines - 1, Math.ceil(high / step) - 1);
  return [first, last];
}

/**
 * The rows among `count` that a marquee drawn as `box` crosses, as spans of indexes: one in
 * Details, where only its height counts; in Grid and List one for each line it crosses, the rows
 * of that line whose boxes it overlaps.
 */
export function rowsCrossed(layout: Layout, count: number, box: Box): Span[] {
  const { horizontal, perLine } = layout;
  const start = horizontal ? box.left : box.top;
  const end = start + (horizontal ? box.width : box.height);
  const [first, last] = linesCrossed(
    start,
    end,
    layout.lineSize,
    layout.along,
    lineCount(layout, count),
  );
  if (first > last) {
    return [];
  }
  const side = horizontal ? box.top : box.left;
  const [from, to] =
    layout.acrossStep === 0
      ? [0, 0]
      : linesCrossed(
          side,
          side + (horizontal ? box.height : box.width),
          layout.acrossStep,
          layout.across,
          perLine,
        );
  if (from > to) {
    return [];
  }
  const lastRow = count - 1;
  if (from === 0 && to === perLine - 1) {
    return [[first * perLine, Math.min(lastRow, last * perLine + to)]];
  }
  const spans: Span[] = [];
  for (let line = first; line <= last && line * perLine + from <= lastRow; line++) {
    spans.push([line * perLine + from, Math.min(lastRow, line * perLine + to)]);
  }
  return spans;
}

/** The lines wholly in view, with the list scrolled `offset` along and `length` of it showing. */
export function pageOf(layout: Layout, offset: number, length: number): Page {
  const first = Math.ceil(offset / layout.lineSize);
  const last = Math.floor((offset + length - layout.along) / layout.lineSize);
  return { first, last: Math.max(first, last) };
}

/** The scroll offset that brings row `index` into view with the least scrolling. */
export function revealOffset(
  layout: Layout,
  index: number,
  offset: number,
  length: number,
): number {
  const start = Math.floor(index / layout.perLine) * layout.lineSize;
  if (start < offset) {
    return start;
  }
  const end = start + layout.along;
  return end > offset + length ? end - length : offset;
}

/** The scroll offset that puts row `index` in the middle of the view, unless it is in view. */
export function centerOffset(
  layout: Layout,
  index: number,
  offset: number,
  length: number,
): number {
  const start = Math.floor(index / layout.perLine) * layout.lineSize;
  const shown = start >= offset && start + layout.along <= offset + length;
  return shown ? offset : Math.max(0, start - (length - layout.along) / 2);
}
