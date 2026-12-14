import { type RefObject, useLayoutEffect, useState } from "react";

export interface BoxSize {
  width: number;
  height: number;
}

/**
 * The size of `element`'s content box (without its padding and scrollbars) in CSS pixels,
 * following its changes; undefined until it is measured.
 */
export function useBoxSize(element: RefObject<HTMLElement | null>): BoxSize | undefined {
  const [size, setSize] = useState<BoxSize>();
  useLayoutEffect(() => {
    const target = element.current;
    if (!target || typeof ResizeObserver === "undefined") {
      return;
    }
    const observer = new ResizeObserver((entries) => {
      const box = entries.at(-1)?.contentRect;
      if (box) {
        setSize((now) =>
          now?.width === box.width && now.height === box.height
            ? now
            : { width: box.width, height: box.height },
        );
      }
    });
    observer.observe(target);
    return () => observer.disconnect();
  }, [element]);
  return size;
}
