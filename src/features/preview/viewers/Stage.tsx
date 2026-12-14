import type { ReactNode } from "react";
import { IconButton } from "../../../ui/IconButton";
import { LoadingBar, useDelayed } from "../../../ui/LoadingBar";

/** How long a file may take before its loading shows. */
const LOADING_DELAY_MS = 200;

/**
 * The box a file shows in. `cover` (its thumbnail) fills it until the file itself does, or for
 * good when nothing can show it, with `note` under it saying why; `children` is the file, under
 * the cover while there is one. `className` sizes the box and gives its look.
 */
export function Stage({
  className,
  cover,
  note,
  loading = false,
  children,
}: {
  className: string;
  cover?: ReactNode;
  note?: ReactNode;
  loading?: boolean;
  children?: ReactNode;
}) {
  const slow = useDelayed(loading, LOADING_DELAY_MS);
  return (
    <div className={`relative overflow-hidden ${className}`} aria-busy={loading}>
      {children}
      {cover && (
        <div className="absolute inset-0 flex flex-col items-center justify-center gap-2 p-2.5">
          {cover}
          {note}
        </div>
      )}
      {slow && <LoadingBar />}
    </div>
  );
}

/** A viewer's buttons, centered under the stage (the design's page pager). */
export function ViewerControls({ children }: { children?: ReactNode }) {
  return (
    <div className="flex h-viewer-btn shrink-0 items-center justify-center gap-1 text-fg-2 text-small tabular-nums">
      {children}
    </div>
  );
}

export function ViewerButton({
  label,
  disabled,
  onClick,
  children,
}: {
  label: string;
  disabled: boolean;
  onClick: () => void;
  children: ReactNode;
}) {
  return (
    <IconButton
      label={label}
      disabled={disabled}
      onClick={onClick}
      className="size-viewer-btn rounded-ctrl"
    >
      {children}
    </IconButton>
  );
}
