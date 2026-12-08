import { create } from "zustand";
import { commands, type JerryError, type TransferKind } from "../../ipc";
import type { Folder } from "../../stores/folder";
import { activeTab } from "../../stores/tabs";
import { useWindow } from "../../stores/window";
import type { Subject } from "../../strings/copying";
import { chosenItems } from "../navigation/open";
import { isDual, otherPane } from "../navigation/panes";
import { activeFolder, shownRows } from "../selection/commands";

/**
 * Starting a copy or a move (PRD «ორპანელიანი რეჟიმი», «Clipboard», «შექმნა», #54). F5 copies the
 * chosen rows into the other pane's folder and F6 moves them, both after a question; Shift+F5 and
 * Shift+F6 ask where (favorites and recent folders on top); Ctrl+D copies them into their own
 * folder as `name (copy)`. Every one is a job in the transfer queue: its conflicts, progress and
 * summary are the queue's. A move that takes a system folder with it asks for an extra
 * confirmation (data safety rule 6). The core picks the paths; the UI names entries, a listing or
 * a folder token (CLAUDE.md rule 4).
 */

/** Entries of one listing to copy or move. */
export interface TransferRequest {
  kind: TransferKind;
  folder: Folder;
  listing: number;
  /** Entry ids, in display order. */
  ids: number[];
  /** A move that takes a system folder with it: it needs the user's extra confirmation. */
  system: boolean;
}

/** Where a transfer goes. */
export interface TransferTarget {
  /** The open listing that shows the folder, or a folder token from the core. */
  destination: { kind: "listing"; listing: number } | { kind: "folder"; folder: number };
  /** The folder's name, for the question. */
  name: string;
  /** Its full path as display text. */
  path: string;
}

/** What failed to start, for the failure dialog's title. */
export type StartAction = TransferKind | "duplicate";

export type TransferDialogState =
  /** F5 or F6 (or Move to with a system folder): the question before the job is queued. */
  | { kind: "confirm"; request: TransferRequest; target: TransferTarget; toOtherPane: boolean }
  /** Copy to or Move to: where it goes. */
  | { kind: "choose"; request: TransferRequest }
  | { kind: "failed"; action: StartAction; error: JerryError; retry: () => void };

/** The copy and move dialog this window shows, if any. */
export const useTransferDialog = create<{ dialog: TransferDialogState | undefined }>(() => ({
  dialog: undefined,
}));

const show = (dialog: TransferDialogState | undefined) => useTransferDialog.setState({ dialog });

/** The rows a copy or move acts on in `folder`: the selected ones the list shows, else the focused one. */
function chosen(folder: Folder): number[] {
  return chosenItems(folder, shownRows(folder));
}

/** What is being copied or moved, for the dialogs' text. */
export function subjectOf(request: TransferRequest): Subject {
  const { ids, folder } = request;
  return {
    count: ids.length,
    name: ids.length === 1 ? folder.store.getState().entries.names[ids[0] ?? -1] : undefined,
  };
}

/** The active pane's chosen rows, if its listing is open and has any. */
function source(): { folder: Folder; listing: number; ids: number[] } | undefined {
  const folder = activeFolder();
  const listing = folder?.store.getState().listing;
  if (!folder || listing === undefined) {
    return undefined;
  }
  const ids = chosen(folder);
  return ids.length > 0 ? { folder, listing, ids } : undefined;
}

/**
 * The other pane's folder as a destination: its open listing. Search results have no folder of
 * their own to go into. Only with two panes showing.
 */
export function otherPaneTarget(): TransferTarget | undefined {
  if (!isDual()) {
    return undefined;
  }
  const tab = activeTab(otherPane(useWindow.getState().activePane));
  const state = tab?.folder.store.getState();
  const current = tab?.current();
  if (!state || !current || state.listing === undefined || state.search !== undefined) {
    return undefined;
  }
  return {
    destination: { kind: "listing", listing: state.listing },
    name: current.name,
    path: state.path ?? current.path,
  };
}

/** Whether F5 and F6 have rows to act on and a folder in the other pane to put them in. */
export function canTransferToOtherPane(): boolean {
  return source() !== undefined && otherPaneTarget() !== undefined;
}

/** Whether Copy to, Move to and Duplicate have rows to act on. */
export function canTransfer(): boolean {
  return source() !== undefined;
}

/** The request for the active pane's chosen rows; a move asks the core about system folders. */
async function request(kind: TransferKind): Promise<TransferRequest | undefined> {
  const from = source();
  if (!from) {
    return undefined;
  }
  let system = false;
  if (kind === "move") {
    const check = await commands.deleteCheck(from.listing, from.ids);
    // Should the check itself fail, the core still refuses an unconfirmed system folder.
    system = check.status === "ok" && check.data.system;
  }
  return { kind, ...from, system };
}

/** F5 (`copy`) or F6 (`move`): asks, then puts the chosen rows into the other pane's folder. */
export async function transferToOtherPane(kind: TransferKind): Promise<void> {
  const target = otherPaneTarget();
  const asked = target && (await request(kind));
  if (target && asked) {
    show({ kind: "confirm", request: asked, target, toOtherPane: true });
  }
}

/** Shift+F5 (`copy`) or Shift+F6 (`move`): the window that asks where. */
export async function openTransferTo(kind: TransferKind): Promise<void> {
  const asked = await request(kind);
  if (asked) {
    show({ kind: "choose", request: asked });
  }
}

/**
 * Copy to or Move to picked `target`. A move that takes a system folder still asks; anything
 * else is queued at once.
 */
export async function chooseTarget(target: TransferTarget): Promise<void> {
  const dialog = useTransferDialog.getState().dialog;
  if (dialog?.kind !== "choose") {
    return;
  }
  if (dialog.request.system) {
    show({ kind: "confirm", request: dialog.request, target, toOtherPane: false });
    return;
  }
  show(undefined);
  await enqueue(dialog.request, target, false);
}

/** The question's confirm button: `agreed` is the system folder's extra confirmation. */
export async function confirmTransfer(agreed: boolean): Promise<void> {
  const dialog = useTransferDialog.getState().dialog;
  if (dialog?.kind !== "confirm" || (dialog.request.system && !agreed)) {
    return;
  }
  show(undefined);
  await enqueue(dialog.request, dialog.target, agreed);
}

async function enqueue(
  request: TransferRequest,
  target: TransferTarget,
  system: boolean,
): Promise<void> {
  const result = await commands.transferEnqueue(
    request.kind,
    request.listing,
    request.ids,
    target.destination,
    system,
  );
  if (result.status === "error") {
    fail(request.kind, result.error, () => void enqueue(request, target, system));
  }
}

/** Ctrl+D: copies of the chosen rows in their own folder, `name (copy).ext`. */
export async function duplicate(): Promise<void> {
  const from = source();
  if (!from) {
    return;
  }
  const again = async (): Promise<void> => {
    const result = await commands.transferDuplicate(from.listing, from.ids);
    if (result.status === "error") {
      fail("duplicate", result.error, () => void again());
    }
  };
  await again();
}

function fail(action: StartAction, error: JerryError, retry: () => void): void {
  show({ kind: "failed", action, error, retry });
}

/** The failure dialog's Retry. */
export function retryTransfer(): void {
  const dialog = useTransferDialog.getState().dialog;
  show(undefined);
  if (dialog?.kind === "failed") {
    dialog.retry();
  }
}

/** Cancel, Close or Esc: nothing is queued. */
export function dismissTransfer(): void {
  show(undefined);
}
