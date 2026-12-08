/** Properties (Alt+Enter) and Calculate size (#74). English only (PRD). */

import { sizeText } from "./errors";

const integer = new Intl.NumberFormat("en-US");

const plural = (count: number, one: string, many: string) =>
  `${integer.format(count)} ${count === 1 ? one : many}`;

export const propertiesStrings = {
  close: "Esc",
  /** The dialog's title: the item's name, or how many. */
  title: (count: number, name: string | undefined) =>
    count === 1 && name !== undefined ? name : `${integer.format(count)} items`,
  /** Under the title of several items: "3 files, 2 folders". */
  kinds: (files: number, folders: number) =>
    [
      ...(files > 0 ? [plural(files, "file", "files")] : []),
      ...(folders > 0 ? [plural(folders, "folder", "folders")] : []),
    ].join(", "),
  reading: "Reading…",
  labels: {
    type: "Type",
    location: "Location",
    size: "Size",
    contains: "Contains",
    created: "Created",
    modified: "Modified",
    attributes: "Attributes",
  },
  /** Several items in different folders (search results). */
  variousFolders: "Various folders",
  /** "1.2 MB (1,234,567 bytes)". */
  size: (bytes: number) =>
    bytes < 1024
      ? plural(bytes, "byte", "bytes")
      : `${sizeText(bytes)} (${integer.format(bytes)} bytes)`,
  /** A folder's size while it is counted. */
  counting: (bytes: number) => `Calculating… ${sizeText(bytes)} so far`,
  /** A folder's size the user stopped counting, or that hasn't been counted. */
  notCounted: "Not calculated",
  calculate: "Calculate",
  stop: "Stop",
  /** "1,234 files, 56 folders". */
  contains: (files: number, folders: number) =>
    `${plural(files, "file", "files")}, ${plural(folders, "folder", "folders")}`,
  /** Folders inside that couldn't be read: what they hold isn't counted. */
  skipped: (count: number) =>
    count === 1
      ? "1 folder couldn't be read, so the size is at least this."
      : `${integer.format(count)} folders couldn't be read, so the size is at least this.`,
  readOnly: "Read-only",
  hidden: "Hidden",
  /** On Read-only when only folders are chosen: Windows reads it as "customized" there. */
  filesOnly: "Read-only applies to files only.",
  ok: "OK",
  cancel: "Cancel",
  /** Attributes that couldn't change. */
  failed: (count: number) =>
    count === 1
      ? "This item's attributes couldn't change:"
      : `${integer.format(count)} items' attributes couldn't change:`,
  /** Under the first 50 of them. */
  more: (count: number) => `…and ${integer.format(count)} more.`,
  dismiss: "Close",
  /** The Size column of a folder: counting, and why it has no size. */
  column: {
    counting: "Calculating size…",
    countingSoFar: (bytes: number) => `Calculating size… ${sizeText(bytes)} so far`,
    skipped: (count: number) =>
      count === 1
        ? "1 folder inside couldn't be read: the size is at least this."
        : `${integer.format(count)} folders inside couldn't be read: the size is at least this.`,
  },
};
