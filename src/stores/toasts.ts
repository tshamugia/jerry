import { create } from "zustand";

/** What a toast tells: a note (an "i"), something done (a green check), or a failure (a red "!"). */
export type ToastTone = "info" | "success" | "error";

/** A toast's action, after its title in accent: "Copied 12 files · Undo". */
export interface ToastAction {
  label: string;
  /** Runs once; the toast goes. */
  run: () => void;
}

/** A short note in the window's corner: what Jerry did, on its own or as asked, and why. */
export interface Toast {
  id: number;
  /** One line, bold. */
  title: string;
  /** A second line, such as a path. */
  detail?: string;
  /** The second line's tooltip, where the line shortens something (a path cut to its end). */
  detailHint?: string;
  /** "info" unless said. */
  tone?: ToastTone;
  /** Undo (#56) and the like. None: the title stands alone. */
  action?: ToastAction;
}

/** Toasts shown at once; an older one goes when a newer comes. */
export const MAX_TOASTS = 3;

/** How long a toast shows unless dismissed. */
export const TOAST_MS = 10_000;

interface ToastsState {
  /** Oldest first. */
  toasts: readonly Toast[];
}

/** This window's toasts. */
export const useToasts = create<ToastsState>(() => ({ toasts: [] }));

let lastId = 0;

/** Shows a toast for `TOAST_MS`, or until dismissed. Returns its id. */
export function showToast(toast: Omit<Toast, "id">): number {
  const id = ++lastId;
  useToasts.setState((state) => ({
    toasts: [...state.toasts, { ...toast, id }].slice(-MAX_TOASTS),
  }));
  setTimeout(() => dismissToast(id), TOAST_MS);
  return id;
}

export function dismissToast(id: number): void {
  useToasts.setState((state) => {
    const toasts = state.toasts.filter((toast) => toast.id !== id);
    return toasts.length === state.toasts.length ? state : { toasts };
  });
}

/** Runs toast `id`'s action, once, and dismisses it. */
export function runToastAction(id: number): void {
  const toast = useToasts.getState().toasts.find((each) => each.id === id);
  dismissToast(id);
  toast?.action?.run();
}
