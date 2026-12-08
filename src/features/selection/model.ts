import type { Selection } from "../../stores/folder";
import { wildcardMatcher } from "../filter/wildcard";

/**
 * The selection model, as Explorer behaves: pure functions from a selection, the rows the list
 * shows (entry ids in display order) and the input to the next selection. Rows are found by
 * entry id, never kept as indexes, so a sort or a change in the folder keeps the selection.
 * Every change makes a new `selected` set; one that changes nothing returns the same selection.
 */

export interface Modifiers {
  ctrl: boolean;
  shift: boolean;
}

export const NO_MODIFIERS: Modifiers = { ctrl: false, shift: false };

/** The row index of entry `id`, if the list shows it. */
export function indexOf(rows: Uint32Array, id: number | undefined): number | undefined {
  if (id === undefined) {
    return undefined;
  }
  const at = rows.indexOf(id);
  return at < 0 ? undefined : at;
}

/** The ids of rows `from` to `to`, both included, in either order. */
function span(rows: Uint32Array, from: number, to: number): Uint32Array {
  return rows.subarray(Math.min(from, to), Math.max(from, to) + 1);
}

/**
 * A click on row `index`: alone it selects only that row; Ctrl toggles it; Shift selects the
 * range from the anchor in place of the selection, Ctrl+Shift adds the range to it. Without
 * Shift the anchor moves to the row; the focus always does.
 */
export function clickRow(
  selection: Selection,
  rows: Uint32Array,
  index: number,
  { ctrl, shift }: Modifiers,
): Selection {
  const id = rows[index];
  if (id === undefined) {
    return selection;
  }
  if (shift) {
    // Without an anchor, the range starts at the focus, or else at the row itself.
    const from = indexOf(rows, selection.anchor) ?? indexOf(rows, selection.focused) ?? index;
    const range = span(rows, from, index);
    const selected = ctrl ? new Set(selection.selected) : new Set<number>();
    for (const each of range) {
      selected.add(each);
    }
    return { selected, anchor: rows[from], focused: id };
  }
  if (ctrl) {
    const selected = new Set(selection.selected);
    if (!selected.delete(id)) {
      selected.add(id);
    }
    return { selected, anchor: id, focused: id };
  }
  return { selected: new Set([id]), anchor: id, focused: id };
}

/**
 * The keyboard moving to row `index` (arrows, Home, End, PageUp, PageDown): alone it selects the
 * row as a click does, Shift selects the range from the anchor (Ctrl+Shift adds it), Ctrl moves
 * only the focus.
 */
export function moveTo(
  selection: Selection,
  rows: Uint32Array,
  index: number,
  modifiers: Modifiers,
): Selection {
  if (modifiers.ctrl && !modifiers.shift) {
    const id = rows[index];
    return id === undefined ? selection : { ...selection, focused: id };
  }
  return clickRow(selection, rows, index, modifiers);
}

/** The lines wholly in view, as indexes: rows in Details, a grid's rows, List's columns. */
export interface Page {
  first: number;
  last: number;
}

/**
 * How a view lays out its rows, for the keys that move through them. Details puts them one under
 * another; Grid puts `perLine` side by side in each line, lines going down; List puts `perLine`
 * one under another in each column, columns going right.
 */
export interface Flow {
  kind: "rows" | "grid" | "columns";
  /** Rows to a line: 1 in Details, the grid's columns, a List column's rows. */
  perLine: number;
}

/** The Details view's flow. */
export const ROWS: Flow = { kind: "rows", perLine: 1 };

/** The keys that move through the list. */
export type MoveKey =
  | "ArrowUp"
  | "ArrowDown"
  | "ArrowLeft"
  | "ArrowRight"
  | "Home"
  | "End"
  | "PageUp"
  | "PageDown";

/**
 * Whether `key` moves through a list laid out as `flow`. ← and → don't in Details: there they
 * scroll the columns sideways.
 */
export function isMoveKey(key: string, flow: Flow = ROWS): key is MoveKey {
  if (key === "ArrowLeft" || key === "ArrowRight") {
    return flow.kind !== "rows";
  }
  return ["ArrowUp", "ArrowDown", "Home", "End", "PageUp", "PageDown"].includes(key);
}

/**
 * The row `key` moves to from row `at` (none focused: the first) among `count` rows laid out as
 * `flow`, as in Explorer. One arrow pair steps to the next or previous row (↑↓ in Details and
 * List, ←→ in Grid), the other a whole line (↑↓ in Grid, ←→ in List), staying in its place in
 * the line, or going to the last row where the last line is shorter; past the first or last
 * line it stays. PageDown goes to the last line wholly in view (`page`), or from there a page
 * further; PageUp the same backwards.
 */
export function rowForKey(
  key: MoveKey,
  at: number | undefined,
  count: number,
  page: Page,
  flow: Flow = ROWS,
): number | undefined {
  if (count === 0) {
    return undefined;
  }
  const last = count - 1;
  if (key === "Home") return 0;
  if (key === "End") return last;
  if (at === undefined) return 0;
  const n = Math.max(1, flow.perLine);
  const line = Math.floor(at / n);
  const slot = at % n;
  const lastLine = Math.floor(last / n);
  const toLine = (target: number) => Math.min(last, target * n + slot);
  const step = Math.max(1, page.last - page.first);
  switch (key) {
    case "PageUp":
      return toLine(Math.max(0, line > page.first ? page.first : line - step));
    case "PageDown":
      return toLine(Math.min(lastLine, line < page.last ? page.last : line + step));
  }
  const back = key === "ArrowUp" || key === "ArrowLeft";
  const sideways = key === "ArrowLeft" || key === "ArrowRight";
  // ←→ step a row in Grid; ↑↓ do in Details and List.
  if (flow.kind === "grid" ? sideways : !sideways) {
    return Math.min(last, Math.max(0, at + (back ? -1 : 1)));
  }
  const target = line + (back ? -1 : 1);
  return target < 0 || target > lastLine ? at : toLine(target);
}

/** Ctrl+Space: selects or deselects the focused row; the anchor moves to it. */
export function toggleFocused(selection: Selection, rows: Uint32Array): Selection {
  const at = indexOf(rows, selection.focused);
  return at === undefined ? selection : clickRow(selection, rows, at, { ctrl: true, shift: false });
}

/** Ctrl+A: every row the list shows; the focus and anchor stay. */
export function selectAll(selection: Selection, rows: Uint32Array): Selection {
  if (selection.selected.size === rows.length && rows.every((id) => selection.selected.has(id))) {
    return selection;
  }
  return { ...selection, selected: new Set(rows) };
}

/** Ctrl+I: the rows that aren't selected, and only those. */
export function invert(selection: Selection, rows: Uint32Array): Selection {
  const selected = new Set<number>();
  for (const id of rows) {
    if (!selection.selected.has(id)) {
      selected.add(id);
    }
  }
  return { ...selection, selected };
}

/** Esc: nothing selected; the focus and anchor stay. */
export function clear(selection: Selection): Selection {
  return selection.selected.size === 0 ? selection : { ...selection, selected: new Set() };
}

/**
 * Select by pattern: exactly the rows whose names match `pattern` (the quick filter's
 * `wildcardMatcher`: `*.pdf`, `*_rev*`, or a part of the name), in place of the selection.
 * The focus and anchor stay.
 */
export function selectMatching(
  selection: Selection,
  rows: Uint32Array,
  names: readonly string[],
  pattern: string,
): Selection {
  const matches = wildcardMatcher(pattern);
  const selected = new Set<number>();
  for (const id of rows) {
    if (matches(names[id] ?? "")) {
      selected.add(id);
    }
  }
  return { ...selection, selected };
}

/**
 * How a marquee combines with the selection it started from: alone it replaces it, Ctrl toggles
 * the rows it crosses, Shift adds them. Which rows it crosses is the view's geometry
 * (`src/features/file-list/layout.ts`).
 */
export type MarqueeMode = "replace" | "toggle" | "add";

export function marqueeMode({ ctrl, shift }: Modifiers): MarqueeMode {
  return ctrl ? "toggle" : shift ? "add" : "replace";
}

/** Rows `first` to `last`, as indexes, both included. */
export type Span = readonly [first: number, last: number];

/**
 * The selection while a marquee crosses the rows in `crossed` (in Details one span; in Grid and
 * List one for each line it crosses). `initial` is the selection when it started. The anchor and
 * focus stay.
 */
export function marquee(
  initial: Selection,
  rows: Uint32Array,
  crossed: readonly Span[],
  mode: MarqueeMode,
): Selection {
  const selected = mode === "replace" ? new Set<number>() : new Set(initial.selected);
  for (const [first, last] of crossed) {
    for (const id of rows.subarray(first, last + 1)) {
      if (mode === "toggle" && initial.selected.has(id)) {
        selected.delete(id);
      } else {
        selected.add(id);
      }
    }
  }
  return { ...initial, selected };
}
