import { describe, expect, it } from "vitest";
import {
  boxOf,
  centerOffset,
  detailsLayout,
  gridLayout,
  lineCount,
  listLayout,
  pageOf,
  revealOffset,
  rowsCrossed,
} from "./layout";
import { longestNames } from "./useLayout";

const box = (left: number, top: number, width: number, height: number) => ({
  left,
  top,
  width,
  height,
});
/** From one point to another, in either direction. */
const between = (x1: number, y1: number, x2: number, y2: number) =>
  box(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1));

describe("Details", () => {
  const details = detailsLayout(30);

  it("puts the rows one under another, as wide as the list", () => {
    expect(lineCount(details, 6)).toBe(6);
    expect(boxOf(details, 2)).toEqual(box(0, 60, 0, 30));
  });

  it("a marquee crosses the rows between its top and bottom, in either direction", () => {
    expect(rowsCrossed(details, 6, between(5, 35, 300, 95))).toEqual([[1, 3]]);
    expect(rowsCrossed(details, 6, between(300, 95, 5, 35))).toEqual([[1, 3]]);
    expect(rowsCrossed(details, 6, between(5, 40, 5, 40))).toEqual([[1, 1]]);
    // From below the last row, upwards; from above the first, downwards.
    expect(rowsCrossed(details, 6, between(0, 400, 0, 130))).toEqual([[4, 5]]);
    expect(rowsCrossed(details, 6, between(0, -20, 0, 10))).toEqual([[0, 0]]);
  });

  it("a marquee crosses none in the empty space below the rows or above them", () => {
    expect(rowsCrossed(details, 6, between(0, 200, 0, 260))).toEqual([]);
    expect(rowsCrossed(details, 6, between(0, -40, 0, -5))).toEqual([]);
    expect(rowsCrossed(details, 0, between(0, 0, 50, 50))).toEqual([]);
  });

  it("pages, reveals and centers by rows", () => {
    // 300 px shown from 45: rows 2 to 10 wholly in view.
    expect(pageOf(details, 45, 300)).toEqual({ first: 2, last: 10 });
    expect(revealOffset(details, 1, 45, 300)).toBe(30);
    expect(revealOffset(details, 11, 45, 300)).toBe(60);
    expect(revealOffset(details, 5, 45, 300)).toBe(45);
    expect(centerOffset(details, 5, 45, 300)).toBe(45);
    expect(centerOffset(details, 50, 45, 300)).toBe(1365);
    expect(centerOffset(details, 1, 300, 300)).toBe(0);
  });
});

describe("Grid", () => {
  // 124 px cells at least 104 wide, 4 px apart.
  const sizes = { rowHeight: 124, gap: 4, minWidth: 104 };

  it("fits as many columns as cells of the least width, sharing the width", () => {
    const grid = gridLayout(500, sizes);
    expect(grid.perLine).toBe(4);
    expect(grid.across).toBe(122);
    expect(grid.lineSize).toBe(128);
    expect(boxOf(grid, 5)).toEqual(box(126, 128, 122, 124));
    expect(gridLayout(50, sizes).perLine).toBe(1);
    expect(gridLayout(0, sizes).perLine).toBe(1);
  });

  it("a marquee crosses the cells its box overlaps, line by line", () => {
    const grid = gridLayout(500, sizes);
    // 10 cells: lines 0-3, 4-7, 8-9. Over the 2nd and 3rd columns of the first two lines.
    expect(rowsCrossed(grid, 10, between(130, 10, 300, 200))).toEqual([
      [1, 2],
      [5, 6],
    ]);
    // Over every column: one span, cut at the last cell.
    expect(rowsCrossed(grid, 10, between(0, 140, 499, 400))).toEqual([[4, 9]]);
    // Columns past the last cell of the last line cross nothing there.
    expect(rowsCrossed(grid, 10, between(260, 140, 499, 400))).toEqual([[6, 7]]);
  });

  it("the gaps between cells belong to none", () => {
    const grid = gridLayout(500, sizes);
    // In the gap between the first two columns, and between the first two lines.
    expect(rowsCrossed(grid, 10, between(123, 10, 125, 100))).toEqual([]);
    expect(rowsCrossed(grid, 10, between(10, 125, 100, 127))).toEqual([]);
  });

  it("pages by whole lines", () => {
    const grid = gridLayout(500, sizes);
    expect(pageOf(grid, 0, 400)).toEqual({ first: 0, last: 2 });
    expect(pageOf(grid, 100, 400)).toEqual({ first: 1, last: 2 });
    expect(revealOffset(grid, 13, 0, 400)).toBe(3 * 128 + 124 - 400);
  });
});

describe("List", () => {
  it("fills columns with as many rows as fit in the height, then goes right", () => {
    const list = listLayout(100, 30, 200, 4);
    expect(list.perLine).toBe(3);
    expect(list.horizontal).toBe(true);
    expect(lineCount(list, 10)).toBe(4);
    expect(boxOf(list, 4)).toEqual(box(204, 30, 200, 30));
    expect(listLayout(10, 30, 200, 4).perLine).toBe(1);
  });

  it("a marquee crosses the rows of each column it reaches", () => {
    const list = listLayout(100, 30, 200, 4);
    // Rows 1 and 2 of the first two columns.
    expect(rowsCrossed(list, 10, between(100, 40, 300, 80))).toEqual([
      [1, 2],
      [4, 5],
    ]);
    // Top to bottom across three columns: one span.
    expect(rowsCrossed(list, 10, between(100, 0, 500, 90))).toEqual([[0, 8]]);
    // In the gap between columns, none.
    expect(rowsCrossed(list, 10, between(201, 0, 203, 90))).toEqual([]);
  });

  it("pages and reveals by columns, sideways", () => {
    const list = listLayout(100, 30, 200, 4);
    expect(pageOf(list, 0, 500)).toEqual({ first: 0, last: 1 });
    expect(revealOffset(list, 9, 0, 500)).toBe(3 * 204 + 200 - 500);
    expect(revealOffset(list, 0, 300, 500)).toBe(0);
  });
});

describe("List column width", () => {
  it("measures only the longest names the list shows", () => {
    const names = ["a", "abcd", "ab", "abcdef", "abc", "hidden name, very long"];
    const rows = Uint32Array.from([0, 1, 2, 3, 4]);
    expect(longestNames(rows, names, 2)).toEqual(["abcdef", "abcd"]);
    expect(longestNames(rows, names, 10)).toHaveLength(5);
    expect(longestNames(new Uint32Array(0), names, 2)).toEqual([]);
  });
});
