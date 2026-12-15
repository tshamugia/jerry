import { type Ref, useRef } from "react";
import type { Undone } from "../../ipc";
import { strings } from "../../strings";
import { fileName } from "../../strings/errors";
import { skipText } from "../../strings/history";
import { Dialog } from "../../ui/Dialog";
import { DialogButton, DialogButtons } from "../../ui/DialogButton";
import {
  canRetry,
  deleteForGood,
  dismissHistory,
  type HistoryDialogState,
  retryUndo,
  useHistoryDialog,
} from "./history";

const t = strings.history.list;
const noBin = strings.deleting.noRecycleBin;

/**
 * What Undo and Redo ask and explain (`history.ts`): whether to delete for good the copies the
 * Recycle Bin can't take, and, from the toast's Details, what stayed as it was and why. The
 * question starts on Keep: who pressed Ctrl+Z didn't ask for a permanent delete.
 */
export function HistoryDialog() {
  const dialog = useHistoryDialog((state) => state.dialog);
  const keep = useRef<HTMLButtonElement>(null);
  return (
    <Dialog
      open={dialog !== undefined}
      onClose={dismissHistory}
      title={dialog ? titleOf(dialog) : ""}
      closeHint={t.close}
      initialFocus={keep}
    >
      {dialog?.kind === "confirm" && <Confirm undone={dialog.undone} keep={keep} />}
      {dialog?.kind === "skipped" && <Skipped undone={dialog.undone} />}
    </Dialog>
  );
}

function titleOf(dialog: HistoryDialogState): string {
  return dialog.kind === "skipped" ? t.title(dialog.undone.redo) : noBin.title;
}

function Confirm({ undone, keep }: { undone: Undone; keep: Ref<HTMLButtonElement> }) {
  const count = undone.noRecycleBin;
  const first = undone.skips.find((skip) => skip.reason.kind === "noRecycleBin");
  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-2 px-4 py-3.5">
        <p className="break-words">
          {noBin.question({ count, name: first && fileName(first.path) })}
        </p>
        <p className="text-fg-2 text-small">{noBin.why}</p>
        <p className="text-fg-2 text-small">{strings.deleting.noUndo}</p>
      </div>
      <DialogButtons>
        <DialogButton primary onClick={deleteForGood}>
          {noBin.confirm}
        </DialogButton>
        <DialogButton ref={keep} onClick={dismissHistory}>
          {noBin.keep(count)}
        </DialogButton>
      </DialogButtons>
    </div>
  );
}

function Skipped({ undone }: { undone: Undone }) {
  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-2 px-4 py-3.5">
        <p>{t.summary(undone.skipped)}</p>
        <ul className="flex max-h-60 flex-col gap-1.5 overflow-y-auto text-small">
          {undone.skips.map((skip) => (
            <li key={`${skip.reason.kind}:${skip.path}`} className="break-words" title={skip.path}>
              <span className="font-semibold">{fileName(skip.path)}</span>{" "}
              <span className="text-fg-2">{skipText(skip.reason)}</span>
            </li>
          ))}
        </ul>
        {undone.skipped > undone.skips.length && (
          <p className="text-fg-2 text-small">{t.more(undone.skipped - undone.skips.length)}</p>
        )}
      </div>
      <DialogButtons>
        {canRetry(undone) && (
          <DialogButton primary onClick={retryUndo}>
            {t.retry}
          </DialogButton>
        )}
        <DialogButton primary={!canRetry(undone)} onClick={dismissHistory}>
          {t.dismiss}
        </DialogButton>
      </DialogButtons>
    </div>
  );
}
