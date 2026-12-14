import { expect, test } from "vitest";
import { fitZoom, maxZoom, toggledZoom, wheelFactor, ZOOM_STEP, zoomBy } from "./zoom";

const box = { width: 200, height: 100 };

test("an image fits the box by its longer side; a small one stays its own size", () => {
  expect(fitZoom({ width: 400, height: 100 }, box, 1)).toBe(0.5);
  expect(fitZoom({ width: 400, height: 400 }, box, 1)).toBe(0.25);
  expect(fitZoom({ width: 20, height: 10 }, box, 1)).toBe(1);
  // At 200% display scale the box has twice the pixels.
  expect(fitZoom({ width: 400, height: 100 }, box, 2)).toBe(1);
  // An SVG is sharp at any size.
  expect(fitZoom({ width: 20, height: 10 }, box, 1, true)).toBe(10);
});

test("the zoom stays between fitting and the furthest in", () => {
  expect(zoomBy(0.5, ZOOM_STEP, 0.25)).toBe(0.75);
  expect(zoomBy(0.3, 1 / ZOOM_STEP, 0.25)).toBe(0.25);
  expect(zoomBy(7, ZOOM_STEP, 0.25)).toBe(8);
  expect(maxZoom(10)).toBe(40);
});

test("a double click goes to actual size and back to fitting", () => {
  expect(toggledZoom(0.25, 0.25)).toBe(1);
  expect(toggledZoom(1, 0.25)).toBe(0.25);
  expect(toggledZoom(3, 0.25)).toBe(0.25);
  // One that fits at its own size is doubled.
  expect(toggledZoom(1, 1)).toBe(2);
});

test("a wheel's notch is one step, whatever its size; a pinch is smooth", () => {
  expect(wheelFactor(-100)).toBe(1.25);
  expect(wheelFactor(-360)).toBe(1.25);
  expect(wheelFactor(100)).toBe(0.8);
  expect(wheelFactor(-2)).toBeCloseTo(1.02, 2);
});
