/** The clipboard (Ctrl+C, Ctrl+X, Ctrl+V, Copy path, Copy name). English only (PRD). */

export const clipboardStrings = {
  /** The names Paste as suggests for an image or text saved as a new file. */
  names: { image: "Pasted image.png", text: "Pasted text.txt" },
  /** Pasted into a folder that isn't open: the list doesn't show the file. */
  savedIn: {
    title: (name: string) => `Created “${name}”`,
    detail: (folder: string) => `in ${folder}`,
  },
  /** A clipboard command failed: the title says which, the core's reason follows. */
  failed: {
    copy: "Couldn't copy",
    cut: "Couldn't cut",
    paste: "Couldn't paste",
    copyPath: "Couldn't copy the path",
    copyName: "Couldn't copy the name",
  },
  retry: "Retry",
  close: "Close",
  closeHint: "Esc",
} as const;
