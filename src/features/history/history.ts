import { create } from "zustand";
import { commands, events, type HistoryState, subscribe, type Undone } from "../../ipc";
import { dismissToast, showToast, type Toast } from "../../stores/toasts";
import { errorText, strings } from "../../strings";
import { fileName } from "../../strings/errors";

/**
 * Undo and Redo (PRD «Undo და ოპერაციების ისტორია», #56). Ctrl+Z takes back the last operation of
 * this session and Ctrl+Y does it again; a copy or move's toast takes back that one. The core
 * keeps the operations and puts the files back (`jerry_core::history`); a move back from another
 * disk goes through the transfer queue, and `history:undone` says what it came to. Items that
 * changed since stay as they are, and the toast says why. Copies the Recycle Bin can't take are
 * deleted only if the user says so.
 */

const t = strings.history;

export type Direction = "undo" | "redo";

/** What can be undone and redone now, as the core last said it. */
export const useHistory = create<HistoryState>(() => ({
  generation: -1,
  undo: null,
  redo: null,
}));

export type HistoryDialogState =
  /** Copies the Recycle Bin can't take: delete them for good, or keep them? */
  | { kind: "confirm"; undone: Undone }
  /** What stayed as it was, and why. */
  | { kind: "skipped"; undone: Undone };

/** The Undo dialog this window shows, if any. */
export const useHistoryDialog = create<{ dialog: HistoryDialogState | undefined }>(() => ({
  dialog: undefined,
}));

const show = (dialog: HistoryDialogState | undefined) => useHistoryDialog.setState({ dialog });

/** The toasts that offer to undo an operation, by the operation: they go once it is undone. */
const offers = new Map<number, number>();

/** Loads the state and follows `history:changed` and `history:undone` until called. */
export function syncHistory(): () => void {
  const keep = (state: HistoryState) => {
    if (state.generation > useHistory.getState().generation) {
      useHistory.setState(state);
    }
  };
  const stopChanges = subscribe(events.historyChanged, keep, () => {
    void commands.historyState().then(keep);
  });
  const stopUndone = subscribe(events.historyUndone, report);
  return () => {
    stopChanges();
    stopUndone();
  };
}

export function canUndo(): boolean {
  return useHistory.getState().undo !== null;
}

export function canRedo(): boolean {
  return useHistory.getState().redo !== null;
}

let running = false;
let next: Direction | undefined;

/**
 * Ctrl+Z or Ctrl+Y. One runs at a time: of the presses that come meanwhile only the last one
 * waits, so holding the key down stops when it is let go.
 */
export async function step(direction: Direction): Promise<void> {
  if (running) {
    next = direction;
    return;
  }
  running = true;
  try {
    await takeBack(direction, null);
  } finally {
    running = false;
  }
  const waiting = next;
  next = undefined;
  if (waiting && (waiting === "undo" ? canUndo() : canRedo())) {
    await step(waiting);
  }
}

/** Takes back operation `id`, or the last one. */
async function takeBack(direction: Direction, id: number | null, forGood = false): Promise<void> {
  const result = await commands[direction](id, forGood);
  if (result.status === "error") {
    showToast({
      title: t.failed(direction === "redo"),
      detail: errorText(result.error),
      tone: "error",
    });
    return;
  }
  switch (result.data.kind) {
    case "done":
      report(result.data.undone);
      break;
    case "nothing":
      if (id !== null) {
        showToast({ title: t.nothing(direction === "redo") });
      }
      break;
    case "busy":
      showToast({ title: t.busy, detail: t.busyDetail });
      break;
    case "queued":
      // The transfer panel shows it, and `history:undone` follows.
      break;
  }
}

/** Shows what an Undo or Redo did: its toast, and the question about what has no Recycle Bin. */
function report(undone: Undone): void {
  const offer = offers.get(undone.id);
  if (offer !== undefined) {
    offers.delete(undone.id);
    dismissToast(offer);
  }
  const toast = undoneToast(undone);
  if (toast) {
    showToast(toast);
  }
  if (undone.noRecycleBin > 0) {
    show({ kind: "confirm", undone });
  }
}

/**
 * "Undone: move of 5 files", and under it what stayed as it was and why, with Details when there
 * is more to say. None when all there is to say is the question about the Recycle Bin.
 */
export function undoneToast(undone: Undone): Omit<Toast, "id"> | undefined {
  const { redo, kind, files, folders } = undone;
  const nothing = files + folders === 0;
  const skipped = undone.skipped - undone.noRecycleBin;
  if (nothing && skipped === 0 && undone.noRecycleBin > 0) {
    return undefined;
  }
  const toast: Omit<Toast, "id"> = nothing
    ? { tone: "error", title: t.nothingDone(redo, kind) }
    : { tone: "success", title: t.title(redo, kind, files, folders) };
  if (skipped === 0) {
    return toast;
  }
  const first = undone.skips.find((skip) => skip.reason.kind !== "noRecycleBin");
  return {
    ...toast,
    detail:
      skipped === 1 && first
        ? t.oneSkipped(fileName(first.path), first.reason)
        : t.skipped(skipped),
    action: { label: t.details, run: () => show({ kind: "skipped", undone }) },
  };
}

/** A toast's Undo for operation `id`, if it left anything to undo. */
export function undoAction(id: number | null): Toast["action"] {
  return id === null
    ? undefined
    : { label: strings.transfers.toast.undo, run: () => void takeBack("undo", id) };
}

/** Toast `toast` offers to undo operation `id`. */
export function offered(id: number, toast: number): void {
  offers.set(id, toast);
}

/** Whether trying `undone` again may do more: what stayed for a reason that passes. */
export function canRetry(undone: Undone): boolean {
  return undone.skips.some(({ reason }) => reason.kind === "failed" || reason.kind === "notMoved");
}

const directionOf = (undone: Undone): Direction => (undone.redo ? "redo" : "undo");

/** The list's Try again: the operation once more, for what stayed. */
export function retryUndo(): void {
  const dialog = useHistoryDialog.getState().dialog;
  show(undefined);
  if (dialog) {
    void takeBack(directionOf(dialog.undone), dialog.undone.id);
  }
}

/** The question's Delete permanently. */
export function deleteForGood(): void {
  const dialog = useHistoryDialog.getState().dialog;
  show(undefined);
  if (dialog?.kind === "confirm") {
    void takeBack(directionOf(dialog.undone), dialog.undone.id, true);
  }
}

/** Keep, Close or Esc. Copies the user keeps don't hold up the operations before them. */
export function dismissHistory(): void {
  const dialog = useHistoryDialog.getState().dialog;
  show(undefined);
  if (dialog?.kind === "confirm") {
    void commands.historyLeave(dialog.undone.id, dialog.undone.redo);
  }
}
