import { type RefObject, useEffect } from "react";

/**
 * Plays `url` in a `<video>` or `<audio>`. Set here, not as the element's `src`: one that only
 * leaves the page keeps its connection and its decoder until it is collected, so this one lets
 * go of them, and the file, as the viewer goes.
 */
export function useMediaSource(media: RefObject<HTMLMediaElement | null>, url: string): void {
  useEffect(() => {
    const element = media.current;
    if (!element) {
      return;
    }
    element.src = url;
    return () => {
      element.removeAttribute("src");
      element.load();
    };
  }, [media, url]);
}

/**
 * What both players share: WebView2's own controls without what Jerry has no place for (saving
 * the file, casting, the full screen Quick Look will be), and nothing read until Play but the
 * length and the first frame.
 */
export const PLAYER = {
  controls: true,
  controlsList: "nodownload noremoteplayback nofullscreen",
  preload: "metadata",
} as const;
