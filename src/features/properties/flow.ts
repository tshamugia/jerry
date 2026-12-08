import { create } from "zustand";
import {
  type AttributeChange,
  type AttributesFailure,
  commands,
  type EntryDetails,
  type JerryError,
} from "../../ipc";
import type { Folder } from "../../stores/folder";
import { chosenItems } from "../navigation/open";
import { activeFolder, shownRows } from "../selection/commands";
import { calculateSizes, sizeOf, stopJob } from "./sizes";

/**
 * Properties (Alt+Enter, PRD «ნახვა და ინფორმაცია»): the chosen items' size, what folders hold,
 * dates, full path and attributes, read in Rust when the dialog opens (`properties_read`). The
 * folders among them are counted as Calculate size counts them, so their sizes show in the list
 * too; closing the dialog stops a count it started. Read-only and Hidden change on OK
 * (`attributes_set`), only on the chosen items.
 */

export interface PropertiesRequest {
  folder: Folder;
  listing: number;
  /** Entry ids, in display order. */
  ids: number[];
}

export type PropertiesDialogState = {
  request: PropertiesRequest;
  /** The count of the folders this dialog started, if it did. */
  job: number | undefined;
} & (
  | { kind: "reading" }
  | { kind: "read"; details: EntryDetails[] }
  | { kind: "failed"; error: JerryError }
  | { kind: "notChanged"; details: EntryDetails[]; failures: AttributesFailure[] }
);

/** The Properties dialog this window shows, if any. */
export const usePropertiesDialog = create<{ dialog: PropertiesDialogState | undefined }>(() => ({
  dialog: undefined,
}));

/** The rows Properties shows: the selected rows of the active pane's list, else the focused one. */
function chosen(): PropertiesRequest | undefined {
  const folder = activeFolder();
  const listing = folder?.store.getState().listing;
  if (!folder || listing === undefined) return undefined;
  const ids = chosenItems(folder, shownRows(folder));
  return ids.length > 0 ? { folder, listing, ids } : undefined;
}

/** Whether Properties has items to show in the active pane. */
export function canShowProperties(): boolean {
  return chosen() !== undefined;
}

/** Opens Properties on the active pane's chosen items. */
export async function showProperties(): Promise<void> {
  const request = chosen();
  if (!request) return;
  // Folders counted before keep their size; the rest are counted now.
  const uncounted = request.ids.filter((id) => {
    const calculated = sizeOf(request.listing, id);
    return calculated?.done !== true || calculated.error !== null;
  });
  const job = calculateSizes(request.folder, uncounted);
  usePropertiesDialog.setState({ dialog: { request, job, kind: "reading" } });
  const result = await commands.propertiesRead(request.listing, request.ids);
  const current = usePropertiesDialog.getState().dialog;
  // Closed, or opened on something else, meanwhile.
  if (current?.request !== request) return;
  usePropertiesDialog.setState({
    dialog:
      result.status === "ok"
        ? { request, job, kind: "read", details: result.data }
        : { request, job, kind: "failed", error: result.error },
  });
}

/** Closes Properties without changing anything; a count it started and that still runs stops. */
export function closeProperties(): void {
  const dialog = usePropertiesDialog.getState().dialog;
  if (dialog?.job !== undefined) stopJob(dialog.request.listing, dialog.job);
  usePropertiesDialog.setState({ dialog: undefined });
}

/**
 * OK: changes Read-only and Hidden as `change` says, then closes. Items whose attributes
 * couldn't change stay listed in the dialog, with why.
 */
export async function applyProperties(change: AttributeChange): Promise<void> {
  const dialog = usePropertiesDialog.getState().dialog;
  if (!dialog) return;
  if ((change.readOnly === null && change.hidden === null) || dialog.kind !== "read") {
    closeProperties();
    return;
  }
  const { request } = dialog;
  const result = await commands.attributesSet(request.listing, request.ids, change);
  if (usePropertiesDialog.getState().dialog?.request !== request) return;
  const failures =
    result.status === "ok"
      ? result.data.failed
      : request.ids.map((entry) => ({ entry, error: result.error }));
  if (failures.length === 0) {
    closeProperties();
    return;
  }
  usePropertiesDialog.setState({
    dialog: { request, job: dialog.job, kind: "notChanged", details: dialog.details, failures },
  });
}
