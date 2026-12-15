import type { ReactNode } from "react";
import { dismissToast, runToastAction, type ToastTone, useToasts } from "../stores/toasts";
import { strings } from "../strings";
import { CloseIcon, DoneIcon, ErrorIcon, InfoIcon } from "./icons";

/**
 * The window's toasts (design: «Toast»): 336 px cards in the bottom right corner, 16 px from the
 * right and 96 px from the bottom, or above the transfer panel when it is taller (its queue is
 * open), the newest lowest. Each has an icon by its tone (a green check for something done), a
 * bold line with its action after it in accent ("Copied 12 files · Undo"), a second line and a
 * dismiss button. Screen readers hear them as they come; failures at once. `children` are cards
 * that stay until they are answered, above the toasts.
 */
export function Toasts({ children }: { children?: ReactNode }) {
  const toasts = useToasts((state) => state.toasts);
  return (
    <div className="pointer-events-none fixed right-4 bottom-toasts z-50 flex w-toast flex-col gap-2">
      {children}
      {toasts.map((toast) => (
        <div
          key={toast.id}
          role={toast.tone === "error" ? "alert" : "status"}
          className="pointer-events-auto flex items-center gap-3 rounded-flyout border border-flyout-border bg-flyout py-3 pr-2 pl-3.5 shadow-flyout"
        >
          <ToneIcon tone={toast.tone ?? "info"} />
          <div className="flex min-w-0 flex-1 flex-col gap-px">
            {/* A long title gives way to its action. */}
            <span className="flex min-w-0 whitespace-pre">
              <span className="truncate font-semibold" title={toast.title}>
                {toast.title}
              </span>
              {toast.action && (
                <>
                  {" · "}
                  <button
                    type="button"
                    onClick={() => runToastAction(toast.id)}
                    className="shrink-0 rounded-ctrl font-semibold text-accent-text hover:underline"
                  >
                    {toast.action.label}
                  </button>
                </>
              )}
            </span>
            {toast.detail && (
              <span
                className="truncate text-small text-fg-2"
                title={toast.detailHint ?? toast.detail}
              >
                {toast.detail}
              </span>
            )}
          </div>
          <button
            type="button"
            aria-label={strings.session.dismiss}
            onClick={() => dismissToast(toast.id)}
            className="inline-flex size-7 shrink-0 items-center justify-center rounded-ctrl text-fg-2 hover:bg-hover"
          >
            <CloseIcon />
          </button>
        </div>
      ))}
    </div>
  );
}

function ToneIcon({ tone }: { tone: ToastTone }) {
  switch (tone) {
    case "success":
      return (
        <span className="shrink-0">
          <DoneIcon />
        </span>
      );
    case "error":
      return (
        <span className="shrink-0 text-red">
          <ErrorIcon />
        </span>
      );
    case "info":
      return (
        <span className="shrink-0 text-fg-2">
          <InfoIcon />
        </span>
      );
  }
}
