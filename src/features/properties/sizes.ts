import { create } from "zustand";
import { commands, type EntrySize, type JerryError, type Size, stream } from "../../ipc";
import type { Folder } from "../../stores/folder";
import { errorText, sizeText, strings } from "../../strings";
import { chosenItems } from "../navigation/open";
import { activeFolder, shownRows } from "../selection/commands";

/**
 * Calculate size (PRD «დალაგება და სვეტები»): a folder's size on request, counted in Rust on the
 * search's walker (`calculate_size`) while the UI goes on. The count so far shows in the Size
 * column and in Properties; Stop calculating size (or closing Properties, for a count it started)
 * cancels it. Sizes belong to a listing: they go when the pane shows another folder.
 */

/** An entry's size: still counting (`done` false), counted, or why the entry couldn't be read. */
export interface Calculated {
  size: Size;
  done: boolean;
  error: JerryError | null;
}

type ListingSizes = ReadonlyMap<number, Calculated>;

interface SizesState {
  /** By listing, then entry. */
  sizes: ReadonlyMap<number, ListingSizes>;
}

/** The sizes calculated in this window. */
export const useSizes = create<SizesState>(() => ({ sizes: new Map() }));

const NOTHING: Size = { bytes: 0, files: 0, folders: 0, skipped: 0 };

/** The counts running, by listing, then by job number: the entries each counts. */
const running = new Map<number, Map<number, readonly number[]>>();
let lastJob = 0;

/** Listings whose folder is watched for showing another listing. */
const watched = new Set<number>();

/** The sizes of `listing`'s entries, as the list and Properties show them. */
export function useListingSizes(listing: number | undefined): ListingSizes | undefined {
  return useSizes((state) => (listing === undefined ? undefined : state.sizes.get(listing)));
}

export function sizeOf(listing: number, id: number): Calculated | undefined {
  return useSizes.getState().sizes.get(listing)?.get(id);
}

/** Changes `listing`'s sizes with `update` (on a copy). */
function change(listing: number, update: (sizes: Map<number, Calculated>) => void): void {
  useSizes.setState((state) => {
    const next = new Map(state.sizes);
    const sizes = new Map(next.get(listing));
    update(sizes);
    if (sizes.size === 0) {
      next.delete(listing);
    } else {
      next.set(listing, sizes);
    }
    return { sizes: next };
  });
}

/** Whether entry `id` of `listing` is being counted now. */
export function isCounting(listing: number, id: number): boolean {
  for (const ids of running.get(listing)?.values() ?? []) {
    if (ids.includes(id)) return true;
  }
  return false;
}

/**
 * Starts counting the folders among `ids` in `folder`'s listing that aren't being counted now (a
 * size counted before is counted again). Returns the job's number, or `undefined` when there is
 * nothing to count.
 */
export function calculateSizes(folder: Folder, ids: readonly number[]): number | undefined {
  const { listing, entries } = folder.store.getState();
  if (listing === undefined) return undefined;
  const folders = ids.filter((id) => entries.isFolder(id) && !isCounting(listing, id));
  if (folders.length === 0) return undefined;

  lastJob += 1;
  const job = lastJob;
  const jobs = running.get(listing) ?? new Map<number, readonly number[]>();
  jobs.set(job, folders);
  running.set(listing, jobs);
  watch(folder, listing);
  change(listing, (sizes) => {
    for (const id of folders) sizes.set(id, { size: NOTHING, done: false, error: null });
  });

  const progress = stream<EntrySize[]>((report) => {
    // A report that comes after the end (or a stop) is old.
    if (!running.get(listing)?.has(job)) return;
    change(listing, (sizes) => {
      for (const { entry, size } of report) sizes.set(entry, { size, done: false, error: null });
    });
  });
  void commands.calculateSize(listing, job, folders, progress).then((result) => {
    end(listing, job);
    change(listing, (sizes) => {
      if (result.status === "ok") {
        for (const { entry, size, error } of result.data) {
          sizes.set(entry, { size, done: true, error });
        }
      } else {
        // Stopped, or the job failed: no size rather than a wrong one.
        for (const id of folders) {
          if (sizes.get(id)?.done === false) sizes.delete(id);
        }
      }
    });
  });
  return job;
}

function end(listing: number, job: number): void {
  const jobs = running.get(listing);
  jobs?.delete(job);
  if (jobs?.size === 0) running.delete(listing);
}

/** Stops count `job` of `listing`; what it counted so far goes. */
export function stopJob(listing: number, job: number): void {
  if (running.get(listing)?.has(job)) {
    void commands.calculateSizeCancel(listing, job);
  }
}

/** Stops every count of `listing` that counts one of `ids`. */
export function stopSizes(listing: number, ids: readonly number[]): void {
  for (const [job, counting] of running.get(listing) ?? []) {
    if (counting.some((id) => ids.includes(id))) stopJob(listing, job);
  }
}

/**
 * Once `folder` shows another listing (another folder, a refresh, a search), `listing`'s counts
 * stop and its sizes go: its entry ids mean nothing any more.
 */
function watch(folder: Folder, listing: number): void {
  if (watched.has(listing)) return;
  watched.add(listing);
  const unsubscribe = folder.store.subscribe((state) => {
    if (state.listing === listing) return;
    unsubscribe();
    watched.delete(listing);
    for (const job of running.get(listing)?.keys() ?? []) stopJob(listing, job);
    useSizes.setState((current) => {
      const next = new Map(current.sizes);
      next.delete(listing);
      return { sizes: next };
    });
  });
}

/** The folders among the active pane's chosen rows. */
function chosenFolders(): { folder: Folder; listing: number; ids: number[] } | undefined {
  const folder = activeFolder();
  const listing = folder?.store.getState().listing;
  if (!folder || listing === undefined) return undefined;
  const { entries } = folder.store.getState();
  const ids = chosenItems(folder, shownRows(folder)).filter((id) => entries.isFolder(id));
  return ids.length > 0 ? { folder, listing, ids } : undefined;
}

/** Whether Calculate size has a folder to count in the active pane. */
export function canCalculateSize(): boolean {
  const chosen = chosenFolders();
  return chosen?.ids.some((id) => !isCounting(chosen.listing, id)) === true;
}

/** Calculate size on the active pane's chosen folders. */
export function calculateChosenSizes(): void {
  const chosen = chosenFolders();
  if (chosen) calculateSizes(chosen.folder, chosen.ids);
}

/** Whether a chosen folder of the active pane is being counted. */
export function canStopCalculating(): boolean {
  const chosen = chosenFolders();
  return chosen?.ids.some((id) => isCounting(chosen.listing, id)) === true;
}

/** Stop calculating size: the counts of the active pane's chosen folders. */
export function stopChosenSizes(): void {
  const chosen = chosenFolders();
  if (chosen) stopSizes(chosen.listing, chosen.ids);
}

/** What a folder's Size cell shows for its calculated size, with its tooltip. */
export function sizeCellOf(calculated: Calculated | undefined): {
  text: string;
  title: string | undefined;
} {
  const t = strings.properties.column;
  if (calculated === undefined) return { text: "", title: undefined };
  const { size, done, error } = calculated;
  if (error) return { text: "—", title: errorText(error) };
  if (!done) {
    return size.bytes === 0 && size.files === 0
      ? { text: "…", title: t.counting }
      : { text: `${sizeText(size.bytes)}…`, title: t.countingSoFar(size.bytes) };
  }
  return {
    text: sizeText(size.bytes),
    title: size.skipped > 0 ? t.skipped(size.skipped) : undefined,
  };
}

/** Tests only: forgets every count and size. */
export function resetSizes(): void {
  running.clear();
  watched.clear();
  lastJob = 0;
  useSizes.setState({ sizes: new Map() });
}
