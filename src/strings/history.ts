/** Undo and Redo (Ctrl+Z, Ctrl+Y): the toast, and what stayed as it was. English only (PRD). */

import type { HistoryKind, UndoSkipReason } from "../ipc";
import { errorText } from "./errors";

const integer = new Intl.NumberFormat("en-US");

const counted = (count: number, one: string, many: string) =>
  `${integer.format(count)} ${count === 1 ? one : many}`;

/** What the operation was, as a noun: "move". */
const noun: Record<HistoryKind, string> = {
  copy: "copy",
  move: "move",
  rename: "rename",
  delete: "deletion",
  newFolder: "new folder",
  newFile: "new file",
  newShortcut: "new shortcut",
  attributes: "attribute change",
};

/** "5 files", "2 folders", "7 items": a copy and a move count their files, as their own toast does. */
function what(kind: HistoryKind, files: number, folders: number): string {
  if (folders === 0 || (files > 0 && (kind === "copy" || kind === "move"))) {
    return counted(files, "file", "files");
  }
  return files === 0
    ? counted(folders, "folder", "folders")
    : counted(files + folders, "item", "items");
}

/** Why an item stays as it is, as a sentence about it. */
export function skipText(reason: UndoSkipReason): string {
  switch (reason.kind) {
    case "changed":
      return "It has changed since.";
    case "gone":
      return "It isn't there any more.";
    case "nameTaken":
      return "Another item has its name there now.";
    case "notEmpty":
      return "The folder isn't empty any more.";
    case "notInBin":
      return "It isn't in the Recycle Bin any more.";
    case "noRecycleBin":
      return "The Recycle Bin can't take it.";
    case "unknown":
      return "Jerry can't tell whether it has changed.";
    case "notMoved":
      return "The transfer didn't move it.";
    case "failed":
      return errorText(reason.error);
  }
}

export const historyStrings = {
  /** "Undone: move of 5 files", "Redone: rename of 1 file", "Undone: new folder". */
  title: (redo: boolean, kind: HistoryKind, files: number, folders: number) => {
    const done = redo ? "Redone" : "Undone";
    if (kind === "newShortcut" && files > 1) {
      return `${done}: ${integer.format(files)} new shortcuts`;
    }
    return kind === "newFolder" || kind === "newFile" || kind === "newShortcut"
      ? `${done}: ${noun[kind]}`
      : `${done}: ${noun[kind]} of ${what(kind, files, folders)}`;
  },
  /** Nothing of it could be put back: "Couldn't undo the move". */
  nothingDone: (redo: boolean, kind: HistoryKind) =>
    `Couldn't ${redo ? "redo" : "undo"} the ${noun[kind]}`,
  /** Under the title: the one item that stays, with why. */
  oneSkipped: (name: string, reason: UndoSkipReason) =>
    // An error names its file itself.
    reason.kind === "failed" ? skipText(reason) : `${name}: ${skipText(reason)}`,
  /** Under the title: how many stay. */
  skipped: (count: number) => `${counted(count, "item was", "items were")} left as they are`,
  /** Opens the list of them, with why. */
  details: "Details",
  /** The command itself failed. */
  failed: (redo: boolean) => (redo ? "Couldn't redo" : "Couldn't undo"),
  /** A toast's Undo or a list's Try again, after the operation was taken back another way. */
  nothing: (redo: boolean) => (redo ? "It is redone already" : "It is undone already"),
  /** The transfer queue is moving the same items back for the Undo before. */
  busy: "Still undoing the last step",
  busyDetail: "Try again when the transfer has finished",
  /** The list of what stayed. */
  list: {
    title: (redo: boolean) => (redo ? "Not everything was redone" : "Not everything was undone"),
    summary: (count: number) =>
      count === 1
        ? "1 item was left as it is."
        : `${integer.format(count)} items were left as they are.`,
    /** Past the ones listed by name. */
    more: (count: number) => `…and ${counted(count, "more item", "more items")}.`,
    retry: "Try again",
    dismiss: "Close",
    close: "Esc",
  },
} as const;
