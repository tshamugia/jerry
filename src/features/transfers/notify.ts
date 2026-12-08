import {
  commands,
  events,
  subscribe,
  type TransferEnded,
  type TransferJob,
  type TransferList,
} from "../../ipc";
import { useTransfers } from "../../stores/transfers";
import { errorText, strings } from "../../strings";
import { summaryDetail, summaryTitle } from "./panel";
import { lastName } from "./UnfinishedNotice";

const t = strings.transfers;

/** What Windows' notification about a transfer says. */
export interface Notification {
  title: string;
  body: string;
}

/**
 * Windows' notification as `job` ends with `ended` (#62): "Copy finished", "211 files copied to
 * Archive"; with failed items, or if it couldn't start, what the panel's summary says. None for a
 * cancelled job.
 */
export function endedNotification(
  ended: TransferEnded,
  job: TransferJob,
): Notification | undefined {
  const { kind } = ended.state;
  if (kind === "done" && ended.failed.length === 0) {
    return {
      title: t.notification.finished(job.kind),
      body: t.notification.done(job.kind, ended.files, ended.folders, lastName(job.destination)),
    };
  }
  if (kind === "done" || kind === "failed") {
    return { title: summaryTitle(ended, job), body: summaryDetail(ended, job) };
  }
  return undefined;
}

/** Windows' notification as `job` stops on an error and waits: "Copy stopped", and the error. */
export function stoppedNotification(job: TransferJob): Notification | undefined {
  return job.state.kind === "waiting"
    ? { title: t.notification.stopped(job.kind), body: errorText(job.state.error) }
    : undefined;
}

/** The jobs of `list` that wait after an error and didn't in `before`. */
export function newlyStopped(before: TransferList, list: TransferList): TransferJob[] {
  const waiting = new Set(
    before.jobs.filter((job) => job.state.kind === "waiting").map((job) => job.id),
  );
  return list.jobs.filter((job) => job.state.kind === "waiting" && !waiting.has(job.id));
}

/**
 * Asks the core for Windows' notification about each transfer this window hears end or stop,
 * until the returned function is called. The core shows one only when it is due, no Jerry window
 * is in front and "Notify when done" is on; every window asks, and the first one is shown.
 */
export function syncTransferNotifications(): () => void {
  const stopEnded = subscribe(events.transferEnded, (ended) => {
    // The core tells of a job's end before it lists the job as ended: it is still listed.
    const job = useTransfers.getState().list.jobs.find((each) => each.id === ended.id);
    const text = job && endedNotification(ended, job);
    if (text) {
      void commands.transferToast(ended.id, "ended", text.title, text.body);
    }
  });
  const stopStops = useTransfers.subscribe((state, before) => {
    if (state.list === before.list) {
      return;
    }
    for (const job of newlyStopped(before.list, state.list)) {
      const text = stoppedNotification(job);
      if (text) {
        void commands.transferToast(job.id, "stopped", text.title, text.body);
      }
    }
  });
  return () => {
    stopEnded();
    stopStops();
  };
}
