import { useId, useState } from "react";
import { errorText, strings } from "../../strings";
import { Dialog } from "../../ui/Dialog";
import { DialogButton, DialogButtons } from "../../ui/DialogButton";
import {
  confirmTransfer,
  dismissTransfer,
  retryTransfer,
  subjectOf,
  type TransferDialogState,
  type TransferRequest,
  type TransferTarget,
  useTransferDialog,
} from "./start";

const t = strings.copying;

/**
 * F5's and F6's question before the transfer is queued, and what couldn't start. Enter or the
 * focused control answers, Esc cancels. The focus starts on the first control: Copy or Move, or
 * the box a move that takes a system folder with it needs ticked first (data safety rule 6). Copy
 * to's own window is `TransferToDialog`.
 */
export function StartDialog() {
  const dialog = useTransferDialog((state) => state.dialog);
  const shown = dialog?.kind === "confirm" || dialog?.kind === "failed" ? dialog : undefined;
  return (
    <Dialog
      open={shown !== undefined}
      onClose={dismissTransfer}
      title={shown ? titleOf(shown) : ""}
      closeHint={t.closeHint}
    >
      {shown?.kind === "confirm" && (
        <Confirm
          key={`${shown.request.listing}:${shown.request.ids.join(",")}`}
          request={shown.request}
          target={shown.target}
        />
      )}
      {shown?.kind === "failed" && (
        <div className="flex flex-col">
          <p className="break-words px-4 py-3.5">{errorText(shown.error)}</p>
          <DialogButtons>
            <DialogButton primary onClick={retryTransfer}>
              {t.retry}
            </DialogButton>
            <DialogButton onClick={dismissTransfer}>{t.close}</DialogButton>
          </DialogButtons>
        </div>
      )}
    </Dialog>
  );
}

function titleOf(dialog: Exclude<TransferDialogState, { kind: "choose" }>): string {
  if (dialog.kind === "failed") {
    return t.failed[dialog.action];
  }
  const { kind } = dialog.request;
  return dialog.toOtherPane ? t.confirm.title(kind) : t.confirm.titleTo(kind);
}

function Confirm({ request, target }: { request: TransferRequest; target: TransferTarget }) {
  const [agreed, setAgreed] = useState(false);
  const agreeId = useId();
  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-1 px-4 py-3.5">
        <p className="break-words">
          {t.confirm.question(request.kind, subjectOf(request), target.name)}
        </p>
        <p className="break-all text-fg-2 text-small">{t.confirm.into(target.path)}</p>
        {request.system && (
          <div className="mt-2 flex flex-col gap-2">
            <p className="text-red text-small">{t.system.warning(request.ids.length)}</p>
            <label htmlFor={agreeId} className="flex items-center gap-2 text-small">
              <input
                id={agreeId}
                type="checkbox"
                checked={agreed}
                onChange={(event) => setAgreed(event.target.checked)}
                className="accent-accent"
              />
              {t.system.agree}
            </label>
          </div>
        )}
      </div>
      <DialogButtons>
        <DialogButton
          primary
          disabled={request.system && !agreed}
          onClick={() => void confirmTransfer(agreed)}
        >
          {t.confirm.confirm(request.kind)}
        </DialogButton>
        <DialogButton onClick={dismissTransfer}>{t.confirm.cancel}</DialogButton>
      </DialogButtons>
    </div>
  );
}
