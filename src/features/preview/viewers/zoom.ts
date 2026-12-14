import type { BoxSize } from "../../../ui/useBoxSize";

/**
 * An image's zoom: the device pixels one of its own pixels takes, so 1 (100%) shows the image
 * pixel for pixel whatever Windows' display scale is.
 */

/** One step of the zoom buttons, and of the mouse wheel. */
export const ZOOM_STEP = 1.5;
const WHEEL_STEP = 1.25;

/** The furthest an image zooms in. */
const MAX_ZOOM = 8;

/** The most of a wheel's movement that is a touchpad's pinch; a mouse wheel's notch is 100+. */
const PINCH_DELTA = 50;

/**
 * The zoom at which an image of `image` pixels fits `box` whole. A small picture stays small, as
 * its thumbnail does; one drawn at any size (`vector`, SVG) fills the box.
 */
export function fitZoom(image: BoxSize, box: BoxSize, pixelRatio: number, vector = false): number {
  const zoom = Math.min(
    (box.width * pixelRatio) / image.width,
    (box.height * pixelRatio) / image.height,
  );
  return vector ? zoom : Math.min(zoom, 1);
}

/** The furthest an image that fits at `fit` zooms in: a vector that fits past 800% still zooms. */
export function maxZoom(fit: number): number {
  return Math.max(MAX_ZOOM, fit * 4);
}

/** `zoom` times `factor`, between fitting the box and the furthest in. */
export function zoomBy(zoom: number, factor: number, fit: number): number {
  return Math.min(Math.max(zoom * factor, fit), maxZoom(fit));
}

/**
 * What a double click or the percent goes to: actual size from a picture shown smaller, twice
 * the size from one that fits at its own size or larger, and from any zoom back to fitting.
 */
export function toggledZoom(zoom: number, fit: number): number {
  if (zoom > fit) {
    return fit;
  }
  return fit < 1 ? 1 : Math.min(fit * 2, maxZoom(fit));
}

/** The factor a Ctrl+wheel turn of `delta` zooms by; a touchpad's pinch arrives as one too. */
export function wheelFactor(delta: number): number {
  return Math.abs(delta) < PINCH_DELTA ? Math.exp(-delta / 100) : WHEEL_STEP ** -Math.sign(delta);
}
