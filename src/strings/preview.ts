/** The preview panel (Alt+P, #69). English only (PRD). */

const integer = new Intl.NumberFormat("en-US");

const byteCount = (bytes: number) => `${integer.format(bytes)} ${bytes === 1 ? "byte" : "bytes"}`;

export const previewStrings = {
  /** The header while more than one item is selected: the panel shows one of them. */
  ofSelected: (count: number) => `· 1 of ${integer.format(count)} selected`,
  openDefault: "Open in default app",
  hide: "Hide preview",
  open: "Open",
  openWith: "Open with",
  /** Open with comes in v1.0 (#81). */
  openWithLater: "Open with comes in a later version",
  /** Nothing selected in the active pane. */
  nothing: "Select a file to preview",
  /** A cloud-only file: its content is never read for the preview (PRD, Tech PRD «OneDrive»). */
  cloudOnly: "This file is only in the cloud",
  /** The metadata list's labels. */
  metadata: "Details",
  size: "Size",
  dimensions: "Dimensions",
  pages: "Pages",
  title: "Title",
  author: "Author",
  created: "Created",
  modified: "Modified",
  location: "Location",
  tags: "Tags",
  /** "2.4 MB (2,516,582 bytes)"; under a KB, the bytes alone. */
  sizeWithBytes: (size: string, bytes: number) =>
    bytes < 1024 ? byteCount(bytes) : `${size} (${byteCount(bytes)})`,
  /** A document's page count. */
  pageCount: (count: number) => integer.format(count),
  /** An image's or a video's size in pixels. */
  pixels: (width: number, height: number) => `${integer.format(width)} × ${integer.format(height)}`,
  /** Under the name: "PDF Document · 2.4 MB". */
  typeAndSize: (type: string, size: string | undefined) =>
    size === undefined ? type : `${type} · ${size}`,
  /** Several authors or tags, as one line. */
  list: (items: readonly string[]) => items.join(", "),
} as const;
