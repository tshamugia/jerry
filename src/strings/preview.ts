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
  /** The viewers (#70): what shows the file itself, under it their buttons. */
  viewer: {
    /** A PDF's pager: "Page 1 of 4". */
    pageOf: (page: number, pages: number) =>
      `Page ${integer.format(page)} of ${integer.format(pages)}`,
    previousPage: "Previous page",
    nextPage: "Next page",
    /** A PDF's page, to a screen reader. */
    page: (page: number) => `Page ${integer.format(page)}`,
    /** One page of a PDF that can't be drawn; the others can. */
    brokenPage: "This page can't be shown",
    zoomIn: "Zoom in",
    zoomOut: "Zoom out",
    /** The zoom's button: the percent it shows, and what a click does. */
    zoom: (zoom: number) => `${integer.format(Math.round(zoom * 100))}%`,
    actualSize: "Show actual size",
    fit: "Fit to the preview",
    /** A video whose picture has no decoder here (HEVC without Windows' extension). */
    soundOnly: "Only this video's sound can be played here",
    retry: "Try again",
    /** Why the file itself doesn't show; its thumbnail does, and Open is right below. */
    failed: {
      damaged: "Jerry can't show this file. It may be damaged.",
      password: "This PDF needs a password. Open it to read it.",
      tooLarge: "This file is too large to preview. Open it to see it.",
      notFound: "This file is no longer here.",
      accessDenied: "You don't have permission to read this file.",
      inUse: "Another program is using this file.",
      unreadable: "This file couldn't be read.",
    },
  },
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
