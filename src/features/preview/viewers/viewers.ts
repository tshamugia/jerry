import { type ComponentType, type LazyExoticComponent, lazy, type ReactNode } from "react";

/**
 * Which viewer shows a file, by its type: the one place that decides it. A type joins here, with
 * its extensions and a component that takes `ViewerProps`; `FileViewer` does the rest (its
 * loading, what shows when it can't, its thumbnail until then).
 *
 * A viewer knows nothing of the preview panel: whatever shows files (Quick Look too) gives it
 * the stage's look and the cover. Each one loads in a chunk of its own, the first time a file
 * needs it.
 */

/** What a viewer found out about the file; the panel adds it where the Shell has nothing. */
export interface FileDetails {
  /** An image's or a video's size in pixels. */
  width?: number;
  height?: number;
  /** A document's page count, title and author. */
  pages?: number;
  title?: string;
  author?: string;
}

/** Why a file couldn't be shown; the words are in `strings.preview.viewer.failed`. */
export type ViewFailure =
  | "damaged"
  | "password"
  | "tooLarge"
  | "notFound"
  | "accessDenied"
  | "inUse"
  | "unreadable";

export interface ViewerProps {
  /** Where the core serves the file (`previewAssetUrl`). Another file has another URL. */
  url: string;
  /** The file's name: for screen readers, and for its extension. */
  name: string;
  /** Classes that size and fill the stage, the box the file shows in. */
  stage: string;
  /** What the stage shows until the file does: its thumbnail. */
  cover: ReactNode;
  /** The file can't be shown: `FileViewer` goes back to the cover and says why. */
  onFail: (why: ViewFailure) => void;
  onDetails?: (details: FileDetails) => void;
}

export type ViewerKind = "image" | "pdf" | "video" | "audio";

export interface Viewer {
  kind: ViewerKind;
  /** Lower case, without the dot. */
  extensions: readonly string[];
  /** It has a row of buttons under the stage: the row's place is kept while the file loads. */
  controls: boolean;
  Component: LazyExoticComponent<ComponentType<ViewerProps>>;
}

const VIEWERS: readonly Viewer[] = [
  {
    kind: "image",
    // SVG too: an `<img>` never runs its scripts and loads nothing it links to.
    extensions: ["jpg", "jpeg", "jpe", "jfif", "png", "gif", "webp", "svg", "bmp", "dib"],
    controls: true,
    Component: lazy(() => import("./ImageViewer")),
  },
  {
    kind: "pdf",
    extensions: ["pdf"],
    controls: true,
    Component: lazy(() => import("./PdfViewer")),
  },
  {
    kind: "video",
    extensions: ["mp4", "m4v"],
    controls: false,
    Component: lazy(() => import("./VideoViewer")),
  },
  {
    kind: "audio",
    extensions: ["mp3", "wav"],
    controls: false,
    Component: lazy(() => import("./AudioViewer")),
  },
];

const byExtension = new Map(
  VIEWERS.flatMap((viewer) => viewer.extensions.map((extension) => [extension, viewer] as const)),
);

/** What is known of an entry before any of it is read. */
export interface ViewedEntry {
  name: string;
  folder: boolean;
  /** Only in the cloud: never read for the preview, which would download it. */
  cloudOnly: boolean;
}

/** The viewer for an entry; none shows its thumbnail alone. */
export function viewerFor({ name, folder, cloudOnly }: ViewedEntry): Viewer | undefined {
  return folder || cloudOnly ? undefined : byExtension.get(extensionOf(name));
}

/** A name's extension, lower case, without the dot. */
export function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot < 0 ? "" : name.slice(dot + 1).toLowerCase();
}
