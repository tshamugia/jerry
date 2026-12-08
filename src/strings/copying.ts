/**
 * Starting a copy or a move (#54): F5 and F6 into the other pane, Copy to and Move to, and
 * Duplicate. What the transfer then does is in `transfers.ts`. English only (PRD).
 */

import type { TransferKind } from "../ipc";

const integer = new Intl.NumberFormat("en-US");

/** What is being copied or moved: one item by name, or a count. */
export interface Subject {
  count: number;
  /** The item's name when there is one item. */
  name: string | undefined;
}

const subject = ({ count, name }: Subject) =>
  count === 1 && name !== undefined
    ? `“${name}”`
    : `${integer.format(count)} ${count === 1 ? "item" : "items"}`;

const verb = (kind: TransferKind) => (kind === "copy" ? "Copy" : "Move");

export const copyingStrings = {
  /** F5 and F6, and Move to with a system folder: the question before the transfer is queued. */
  confirm: {
    title: (kind: TransferKind) => (kind === "copy" ? "Copy to other pane" : "Move to other pane"),
    /** A Move to that takes a system folder asks too. */
    titleTo: (kind: TransferKind) => (kind === "copy" ? "Copy to" : "Move to"),
    /** "Copy “ნახაზი.dwg” to Archive?" */
    question: (kind: TransferKind, what: Subject, folder: string) =>
      `${verb(kind)} ${subject(what)} to ${folder}?`,
    /** Under the question: the destination's full path. */
    into: (path: string) => `Into ${path}`,
    confirm: verb,
    cancel: "Cancel",
  },
  /** The extra confirmation for moving system folders (data safety rule 6). */
  system: {
    warning: (count: number) =>
      count === 1
        ? "This is a Windows system folder, or holds one. Moving it can stop Windows or your programs from working."
        : "The selection includes a Windows system folder, or a folder that holds one. Moving it can stop Windows or your programs from working.",
    agree: "I understand. Move the system folder anyway.",
  },
  /** Copy to (Shift+F5) and Move to (Shift+F6): where the items go. */
  choose: {
    /** "Copy “ნახაზი.dwg” to…", "Move 3 items to…". */
    title: (kind: TransferKind, what: Subject) => `${verb(kind)} ${subject(what)} to…`,
    field: "Destination folder",
    placeholder: "Type a folder path, or pick one below",
    /** The groups of folders to pick from. */
    otherPane: "Other pane",
    favorites: "Favorites",
    recent: "Recent folders",
    /** The row of the typed text: the folder it names, once the core has found it. */
    typed: "Folder path",
    /** The typed path names a file: things go into folders. */
    notFolder: (text: string) => `“${text}” is a file. Type the folder to put the items in.`,
    hints: {
      here: (kind: TransferKind) => (kind === "copy" ? "Copy here" : "Move here"),
      folders: "Folders",
      close: "Close",
    },
  },
  /** Starting it failed: the title says which, the core's reason follows. */
  failed: {
    copy: "Couldn't copy",
    move: "Couldn't move",
    duplicate: "Couldn't duplicate",
  },
  retry: "Retry",
  close: "Close",
  closeHint: "Esc",
} as const;
