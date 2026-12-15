import { events, subscribe, type TransferEnded, type TransferJob } from "../../ipc";
import { showToast, type Toast } from "../../stores/toasts";
import { useTransfers } from "../../stores/transfers";
import { strings } from "../../strings";
import { offered, undoAction } from "../history/history";

const t = strings.transfers.toast;

/** Folders of a destination the toast names, from its end: "OneDrive › PROJECTS › BMW › 04_Issued". */
const ROUTE_PARTS = 4;

/**
 * The toast for a job that ended (#53, design: «Toast»): "Copied 12 files", and "to …" where it
 * went, with Undo for what it did. Only for a job that did everything asked of it: one with failed
 * items leaves a summary in the panel, one cancelled or that couldn't start says nothing here. A
 * job that puts items back for an Undo has that Undo's toast (`features/history`).
 */
export function finishedToast(
  ended: TransferEnded,
  job: TransferJob | undefined,
): Omit<Toast, "id"> | undefined {
  if (!job || job.undoing || ended.state.kind !== "done" || ended.failed.length > 0) {
    return undefined;
  }
  const where = t.to(route(job.destination));
  const action = undoAction(ended.history);
  return {
    tone: "success",
    title: t.title(job.kind, ended.files, ended.folders),
    detail: ended.skipped > 0 ? `${where} · ${t.skipped(ended.skipped)}` : where,
    detailHint: job.destination,
    ...(action && { action }),
  };
}

/**
 * The end of a display path as the design shows a destination: its last folders, joined by "›"
 * (`C:\Users\TS\OneDrive\PROJECTS\BMW\04_Issued` → "OneDrive › PROJECTS › BMW › 04_Issued").
 */
export function route(path: string): string {
  const parts = path.split("\\").filter((part) => part !== "");
  return (parts.length > 0 ? parts : [path]).slice(-ROUTE_PARTS).join(" › ");
}

/**
 * Shows a toast for each job this window hears finish well, until the returned function is
 * called. Every window hears every end, as it does for the panel's summaries.
 */
export function syncTransferToasts(): () => void {
  return subscribe(events.transferEnded, (ended) => {
    // The core tells of a job's end before it lists the job as ended: it is still listed.
    const job = useTransfers.getState().list.jobs.find((each) => each.id === ended.id);
    const toast = finishedToast(ended, job);
    if (toast) {
      const shown = showToast(toast);
      if (ended.history !== null) {
        offered(ended.history, shown);
      }
    }
  });
}
