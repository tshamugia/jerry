import { act } from "@testing-library/react";
import { vi } from "vitest";
import type { BoxSize } from "./useBoxSize";

/**
 * Stands in for the layout jsdom hasn't: every box `useBoxSize` measures is `size`, from the
 * first measuring on (the browser's next frame; `measure` here) and after each `resize`. Undone
 * by `vi.unstubAllGlobals`.
 */
export function fakeBoxes(size: BoxSize) {
  const observers = new Set<() => void>();
  let now = size;
  vi.stubGlobal(
    "ResizeObserver",
    class {
      readonly #tell: () => void;
      constructor(callback: (entries: { contentRect: BoxSize }[]) => void) {
        this.#tell = () => callback([{ contentRect: { ...now } }]);
      }
      observe() {
        observers.add(this.#tell);
      }
      unobserve() {}
      disconnect() {
        observers.delete(this.#tell);
      }
    },
  );
  const measure = () => act(() => observers.forEach((tell) => void tell()));
  return {
    measure,
    resize(next: BoxSize) {
      now = next;
      measure();
    },
  };
}
