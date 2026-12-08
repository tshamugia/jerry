import { useStore } from "zustand";
import { createStore, type StoreApi } from "zustand/vanilla";
import { wildcardMatcher } from "../features/filter/wildcard";
import { queryOf } from "../features/search/query";
import {
  commands,
  type JerryError,
  type ListingMessage,
  type ListingOpened,
  type ListingTarget,
  type Look,
  openListing,
  type SavedSearch,
  type SearchCounts,
  type SearchMessage,
  type SearchOpened,
  type Sort,
  type SortColumn,
  startSearch,
  type View,
} from "../ipc";
import { type ColumnLayout, DEFAULT_COLUMNS, withLocation, withoutLocation } from "./columns";
import { FolderEntries, laterRows, matchingRows, visibleRows } from "./entries";
import { useSettings } from "./settings";

/**
 * Where a folder view is: no folder yet, reading it (rows show as batches arrive), all in (and
 * live), or failed (reading it failed, or the folder went away).
 */
export type FolderStatus = "none" | "loading" | "ready" | "failed";

/** What a results tab searched for (#66): the search as the user put it, and where. */
export interface SearchSpec {
  search: SavedSearch;
  /** The folder searched from, as the core's token: with `search.wholeDrive`, its drive. */
  folder: number;
  /** That folder's name and its drive (`D:`, a share), as the search window offers them. */
  name: string;
  drive: string;
}

/** A results tab's search: what it looks for and how far it got. */
export interface SearchState extends SearchCounts {
  spec: SearchSpec;
  /** Searching, done, or stopped by the user (the results are what it found until then). */
  phase: "searching" | "done" | "stopped";
  /** How long it took, once it ended. */
  ms: number | undefined;
}

/** What a folder view hears from the core: a listing's messages, or a search's. */
export type FolderMessage = ListingMessage | SearchMessage;

/** The open listing or search, as the view drives it. */
interface Handle {
  sort: (sort: Sort) => Promise<unknown>;
  close: () => Promise<void>;
  /** A search's Stop. */
  stop?: () => Promise<void>;
}

export interface FolderState {
  status: FolderStatus;
  /** The folder as display text, once the core has answered. */
  path: string | undefined;
  /** Why it failed. */
  error: JerryError | undefined;
  /** The open listing's id (or search results', #66): entries' icons and subfolders need it. */
  listing: number | undefined;
  /** A results tab's search; undefined while the view shows a folder. */
  search: SearchState | undefined;
  /** The sort asked for last; the rows follow it once its order arrives. */
  sort: Sort;
  /** Changed in place: `version` changes with it. */
  entries: FolderEntries;
  /** Every entry's id in display order, hidden ones too; until the first order, arrival order. */
  order: Uint32Array | undefined;
  /** Changes whenever `entries` or `order` change. */
  version: number;
  /** Details, List or Grid (#68): the tab's, or with views remembered per folder, the folder's. */
  view: View;
  columns: ColumnLayout;
  /** The selected entries. A new set on every change (`src/features/selection/model.ts`). */
  selected: ReadonlySet<number>;
  /** Where Shift ranges start: the row last clicked or moved to without Shift. */
  anchor: number | undefined;
  /** The entry with the keyboard focus. */
  focused: number | undefined;
  /** The quick filter's pattern (`wildcardMatcher`); "" when off. Another folder clears it. */
  filter: string;
  /**
   * Where the list should scroll, once: set when a folder opened again (Back, Up, Refresh) has its
   * entries in; the list scrolls and calls `scrolled`.
   */
  scrollTo: ScrollTo | undefined;
}

/** A scroll the list should make: to a position, or until an entry is in view. */
export type ScrollTo = { kind: "top"; top: number } | { kind: "reveal"; id: number };

/**
 * What a folder opened again gets back once its entries are in, by name: entries keep their names
 * but get new ids in a new listing. Only if nothing was selected meanwhile.
 */
export interface Restore {
  /** The entry to focus: the folder Up came from, the entry focused when Back left. */
  focus?: string;
  /** The entries to select (Refresh); without them, the focused entry is selected. */
  selected?: readonly string[];
  /** Where the list was scrolled (Refresh); without it, the focused entry is scrolled to. */
  scrollTop?: number;
  /** The quick filter to keep (Refresh); another folder starts without one. */
  filter?: string;
}

/** What the list shows: its rows, and how many there would be without the filter. */
export interface ShownRows {
  /** Entry ids in display order. */
  rows: Uint32Array;
  /** The rows without the filter: "Showing 12 of 340". */
  total: number;
}

/** The selection part of a folder's state. */
export type Selection = Pick<FolderState, "selected" | "anchor" | "focused">;

const DEFAULT_SORT: Sort = { column: "name", descending: false, foldersFirst: true };

const sameSort = (a: Sort, b: Sort) =>
  a.column === b.column && a.descending === b.descending && a.foldersFirst === b.foldersFirst;

/**
 * A folder's view is remembered this long after the user's last change to its sort or columns,
 * so dragging a column's edge saves once. Leaving the folder saves it at once.
 */
export const REMEMBER_VIEW_MS = 500;

/** How a tab shows its folder: the view, the sort and the columns (Details). */
export type FolderLook = Pick<FolderState, "view" | "sort" | "columns">;

/** The view, sort and columns a look gives a tab; nothing for a tab that keeps its own. */
export function lookOf(look: Look): FolderLook | undefined {
  switch (look.kind) {
    case "tab":
      return undefined;
    case "default":
      return { view: look.view, sort: look.sort, columns: DEFAULT_COLUMNS };
    case "saved":
      return { view: look.view.view, sort: look.view.sort, columns: look.view.columns };
  }
}

/** The view a tab starts with until a folder gives it one: the "Default view" setting. */
function defaultView(): View {
  return useSettings.getState().settings?.defaultView ?? "details";
}

/** What a folder view shows before it has a folder, and right when it opens one. */
function emptyFolder() {
  return {
    path: undefined,
    error: undefined,
    listing: undefined,
    search: undefined,
    entries: new FolderEntries(),
    order: undefined,
    selected: new Set<number>(),
    anchor: undefined,
    focused: undefined,
    filter: "",
    scrollTo: undefined,
  };
}

/**
 * One tab's folder view: its live listing (`listing_open`), sort, columns, quick filter,
 * selection and scroll position. Messages from the core go into the store as they arrive: rows
 * show batch by batch, then in the core's order, and follow every change in the folder. Every
 * tab has one (`Tab.folder`, `src/stores/tabs.ts`). A folder it opens comes with its look (#42):
 * with views remembered per folder, the folder's own view, sort and columns (or the defaults),
 * which the user's changes update; otherwise the tab keeps its own from folder to folder.
 */
export class Folder {
  readonly store: StoreApi<FolderState>;
  /**
   * How far the list was scrolled, in px: down, or in the List view sideways. Not state: the list
   * writes it as it scrolls and reads it back when the tab shows again.
   */
  scrollTop = 0;
  private current: Handle | undefined;
  /** Counts opens, so messages and answers for an earlier folder are dropped. */
  private generation = 0;
  private target: ListingTarget | undefined;
  /** The folder shown, as the core's token, once it has answered. */
  private folder: number | undefined;
  /** The core hasn't answered the open yet: an order for the folder's own sort may come first. */
  private waiting = false;
  /** A sort was asked for since the open began: it wins over the folder's own. */
  private sortAsked = false;
  /** So was a view. */
  private viewAsked = false;
  /** The user changed the view of folder `folder`; it is remembered when `timer` fires. */
  private unsaved: { folder: number; timer: ReturnType<typeof setTimeout> } | undefined;
  private readonly listeners = new Set<(message: FolderMessage) => void>();
  private shownCache:
    | { key: readonly unknown[]; showHidden: boolean; shown: ShownRows }
    | undefined;
  /** What the folder opening now gets back once its entries are in. */
  private restore: Restore | undefined;

  /** `tab`: the core keeps one listing per tab; opening another folder closes the previous. */
  constructor(readonly tab: number) {
    this.store = createStore<FolderState>(() => ({
      ...emptyFolder(),
      status: "none",
      sort: DEFAULT_SORT,
      version: 0,
      view: defaultView(),
      columns: DEFAULT_COLUMNS,
    }));
  }

  /**
   * Opens `target` here, in place of the folder shown, and once its entries are in gives it back
   * what `restore` names. Resolves once the core has answered: with what it opened, or nothing if
   * it failed (the list shows why) or another open came after this one.
   */
  async open(target: ListingTarget, restore?: Restore): Promise<ListingOpened | undefined> {
    // The folder left keeps the view the user just gave it.
    this.rememberView();
    const previous = this.current;
    this.current = undefined;
    this.folder = undefined;
    const mine = ++this.generation;
    this.target = target;
    this.restore = restore;
    this.scrollTop = 0;
    this.waiting = true;
    this.sortAsked = false;
    this.viewAsked = false;
    const { sort: was, version, columns } = this.store.getState();
    // A folder has no Location column: a results tab going to a folder drops it.
    const sort: Sort = was.column === "location" ? { ...was, column: "name" } : was;
    this.store.setState({
      ...emptyFolder(),
      filter: restore?.filter ?? "",
      status: "loading",
      version: version + 1,
      sort,
      columns: withoutLocation(columns),
    });

    const result = await openListing(this.tab, target, sort, (message) =>
      this.receive(mine, message),
    );
    if (result.status === "error") {
      // The core didn't start the new listing, so the previous one is still open there.
      if (previous) {
        void previous.close();
      }
      if (mine === this.generation) {
        this.restore = undefined;
        this.waiting = false;
        this.store.setState({ status: "failed", error: result.error });
      }
      return undefined;
    }
    if (mine !== this.generation) {
      void result.data.close();
      return undefined;
    }
    this.waiting = false;
    this.current = result.data;
    this.folder = result.data.folder;
    // The folder's own look, unless the tab keeps its own; a sort or view asked for meanwhile wins.
    const look = lookOf(result.data.look);
    const started = look?.sort ?? sort;
    this.store.setState({
      listing: result.data.id,
      path: result.data.path,
      ...(look && {
        columns: look.columns,
        ...(this.sortAsked ? {} : { sort: look.sort }),
        ...(this.viewAsked ? {} : this.viewed(look.view)),
      }),
    });
    // A sort asked for before the core answered: the stream's order follows it from now on.
    const wanted = this.store.getState().sort;
    if (!sameSort(wanted, started)) {
      void result.data.sort(wanted);
    }
    const { id, path, name, folder, parent, crumbs } = result.data;
    return { id, path, name, folder, parent, crumbs, look: result.data.look };
  }

  /**
   * Opens the folder again, keeping the selection, the focus, the filter and the scroll position
   * by name: Ctrl+R, and Retry after an error.
   */
  refresh(): Promise<ListingOpened | SearchOpened | undefined> {
    const { listing, entries, selected, focused, filter, search } = this.store.getState();
    if (search) {
      return this.search(search.spec, filter);
    }
    if (listing === undefined) {
      return this.target ? this.open(this.target) : Promise.resolve(undefined);
    }
    const name = (id: number) => entries.names[id] ?? "";
    return this.open(
      { kind: "listing", listing },
      {
        selected: [...selected].map(name),
        focus: focused === undefined ? undefined : name(focused),
        scrollTop: this.scrollTop,
        filter,
      },
    );
  }

  /**
   * Searches as `spec` says, here in place of what the view shows (#66): the rows are the
   * results, shown as they are found, with a Location column. `filter` is the quick filter to
   * keep (a search run again). Resolves once the core has answered: with the folder searched, or
   * nothing if it failed (the list shows why) or another open came after this one.
   */
  async search(spec: SearchSpec, filter = ""): Promise<SearchOpened | undefined> {
    this.rememberView();
    const previous = this.current;
    this.current = undefined;
    this.folder = undefined;
    const mine = ++this.generation;
    this.target = undefined;
    this.restore = undefined;
    this.scrollTop = 0;
    this.waiting = false;
    this.sortAsked = false;
    this.viewAsked = false;
    const { sort, version, columns } = this.store.getState();
    this.store.setState({
      ...emptyFolder(),
      filter,
      status: "loading",
      version: version + 1,
      columns: withLocation(columns),
      search: { spec, phase: "searching", found: 0, checked: 0, skipped: 0, ms: undefined },
    });

    const showHidden = useSettings.getState().settings?.showHidden ?? false;
    const within = {
      kind: spec.search.wholeDrive ? "drive" : "folder",
      folder: spec.folder,
    } as const;
    const query = queryOf(spec.search, showHidden);
    const result = await startSearch(this.tab, within, query, sort, (message) =>
      this.receive(mine, message),
    );
    if (result.status === "error") {
      // The core didn't start the search, so what the tab showed is still open there.
      if (previous) {
        void previous.close();
      }
      if (mine === this.generation) {
        this.store.setState({ status: "failed", error: result.error });
      }
      return undefined;
    }
    if (mine !== this.generation) {
      void result.data.close();
      return undefined;
    }
    this.current = result.data;
    this.store.setState({ listing: result.data.id, path: result.data.path });
    // A sort asked for before the core answered.
    const wanted = this.store.getState().sort;
    if (!sameSort(wanted, sort)) {
      void result.data.sort(wanted);
    }
    const { id, path, name, folder, crumbs } = result.data;
    return { id, path, name, folder, crumbs };
  }

  /** Stop: the search ends with what it found so far, which stays and gets sorted. */
  stopSearch(): void {
    if (this.store.getState().search?.phase === "searching") {
      void this.current?.stop?.();
    }
  }

  /** Asks the list to scroll until entry `id` is in view: a new folder, a renamed entry. */
  reveal(id: number): void {
    this.store.setState({ scrollTo: { kind: "reveal", id } });
  }

  /** The list made the scroll `scrollTo` asked for. */
  scrolled(): void {
    if (this.store.getState().scrollTo !== undefined) {
      this.store.setState({ scrollTo: undefined });
    }
  }

  /**
   * Like a column header: a new column sorts ascending, the sorted one flips direction. The
   * folder remembers it (with views remembered per folder).
   */
  sortBy(column: SortColumn): void {
    const { sort } = this.store.getState();
    this.setSort({
      ...sort,
      column,
      descending: column === sort.column ? !sort.descending : false,
    });
    this.viewChanged();
  }

  /**
   * The context menu's Sort by: by `column`, in that direction. The folder remembers it, as it
   * does a header click.
   */
  sortTo(column: SortColumn, descending: boolean): void {
    const { sort } = this.store.getState();
    if (sort.column === column && sort.descending === descending) {
      return;
    }
    this.setSort({ ...sort, column, descending });
    this.viewChanged();
  }

  /** Follows the "Folders before files" setting. */
  setFoldersFirst(foldersFirst: boolean): void {
    const { sort } = this.store.getState();
    if (sort.foldersFirst !== foldersFirst) {
      this.setSort({ ...sort, foldersFirst });
    }
  }

  setSort(sort: Sort): void {
    this.sortAsked = true;
    this.store.setState({ sort });
    // Without a listing yet, `open` passes it on once the core answers.
    void this.current?.sort(sort);
  }

  /** The user's columns: shown, hidden, moved or resized. The folder remembers them. */
  setColumns(columns: ColumnLayout): void {
    this.store.setState({ columns });
    this.viewChanged();
  }

  /**
   * Shows the folder as `view` (Ctrl+Shift+1/2/3, the toolbar's switch). The folder remembers it,
   * as it does its sort.
   */
  setView(view: View): void {
    this.viewAsked = true;
    if (view !== this.store.getState().view) {
      this.store.setState(this.viewed(view));
      this.viewChanged();
    }
  }

  /**
   * Takes a look without remembering it for the folder: a new tab's from the one it opened from,
   * a restored tab's.
   */
  applyLook({ view, sort, columns }: FolderLook): void {
    this.setSort(sort);
    this.store.setState({ columns, ...this.viewed(view) });
  }

  /**
   * The state that shows `view`. Another view's scroll position means nothing there: the list
   * starts again from its focused entry, in the middle of the view, or from the top.
   */
  private viewed(view: View): Partial<FolderState> {
    const { view: was, focused } = this.store.getState();
    if (view === was) {
      return {};
    }
    this.scrollTop = 0;
    return {
      view,
      scrollTo: focused === undefined ? undefined : { kind: "reveal", id: focused },
    };
  }

  /** Puts in a new selection (`src/features/selection/model.ts` makes them). */
  setSelection(selection: Selection): void {
    const state = this.store.getState();
    if (
      selection.selected !== state.selected ||
      selection.anchor !== state.anchor ||
      selection.focused !== state.focused
    ) {
      // The user's own selection wins over one a reopened folder would get back.
      this.restore = undefined;
      this.store.setState(selection);
    }
  }

  /**
   * Drops the selection, anchor and focus on entries `rows` leaves out: hidden again, or filtered
   * out. Later operations never act on entries the list doesn't show.
   */
  keepShown(rows: Uint32Array): void {
    const { entries, selected, anchor, focused } = this.store.getState();
    if (selected.size === 0 && anchor === undefined && focused === undefined) {
      return;
    }
    const shown = new Uint8Array(entries.count);
    for (const id of rows) {
      shown[id] = 1;
    }
    const kept = (id: number | undefined) => (id !== undefined && shown[id] ? id : undefined);
    let dropped = false;
    for (const id of selected) {
      if (!shown[id]) {
        dropped = true;
        break;
      }
    }
    this.setSelection({
      selected: dropped ? new Set([...selected].filter((id) => shown[id])) : selected,
      anchor: kept(anchor),
      focused: kept(focused),
    });
  }

  /** Shows only the entries whose names match `filter` (`wildcardMatcher`); "" shows them all. */
  setFilter(filter: string): void {
    if (filter !== this.store.getState().filter) {
      this.store.setState({ filter });
      this.unselectFiltered();
    }
  }

  /**
   * The rows the list shows: `visibleRows` narrowed by the filter, none after a failure. The same
   * object until the folder, its filter or `showHidden` change, so the list, the filter field and
   * the status bar share one pass over the entries.
   */
  shown(showHidden: boolean): ShownRows {
    const { status, entries, order, version, filter, search } = this.store.getState();
    const key = [status, entries, order, version, filter, showHidden];
    const cached = this.shownCache;
    if (cached?.key.every((part, i) => part === key[i])) {
      return cached.shown;
    }
    // Results found after their last order show after it, unsorted, until the next one.
    const ordered = search && order ? laterRows(entries, order) : order;
    const all =
      status === "failed" ? new Uint32Array(0) : visibleRows(entries, ordered, showHidden);
    const rows = filter === "" ? all : matchingRows(entries, all, wildcardMatcher(filter));
    const shown = { rows, total: all.length };
    this.shownCache = { key, showHidden, shown };
    return shown;
  }

  /** Stops the listing: the view shows no folder. */
  close(): void {
    this.rememberView();
    this.folder = undefined;
    this.generation += 1;
    void this.current?.close();
    this.current = undefined;
    const { version } = this.store.getState();
    this.store.setState({ ...emptyFolder(), status: "none", version: version + 1 });
  }

  /** Calls `listener` with every message from the core, once the store has it. */
  listen(listener: (message: FolderMessage) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  /** The user changed the folder's view, sort or columns: remember them once the changes settle. */
  private viewChanged(): void {
    const folder = this.folder;
    if (folder === undefined) {
      return;
    }
    if (this.unsaved) {
      clearTimeout(this.unsaved.timer);
    }
    this.unsaved = { folder, timer: setTimeout(() => this.rememberView(), REMEMBER_VIEW_MS) };
  }

  /**
   * Remembers the view the user gave the folder shown, if one waits: the core keeps it while
   * views are remembered per folder.
   */
  private rememberView(): void {
    const unsaved = this.unsaved;
    if (!unsaved) {
      return;
    }
    clearTimeout(unsaved.timer);
    this.unsaved = undefined;
    const { view, sort, columns } = this.store.getState();
    void commands.folderViewSave(unsaved.folder, {
      view,
      sort,
      columns: {
        order: [...columns.order],
        hidden: [...columns.hidden],
        widths: { ...columns.widths },
      },
    });
  }

  private receive(mine: number, message: FolderMessage): void {
    if (mine !== this.generation) {
      return;
    }
    const state = this.store.getState();
    const version = state.version + 1;
    switch (message.kind) {
      case "batch":
        if ("folderIds" in message) {
          state.entries.appendResults(message);
        } else {
          state.entries.appendBatch(message);
        }
        this.store.setState({ version });
        break;
      case "progress":
        if (state.search) {
          const { found, checked, skipped } = message;
          this.store.setState({ search: { ...state.search, found, checked, skipped } });
        }
        break;
      case "order":
        // An order for an earlier sort can still be on its way.
        if (sameSort(message.sort, state.sort)) {
          this.store.setState({ order: message.ids, version });
        } else if (this.waiting && !this.sortAsked) {
          // The folder's own sort (its look), before the core's answer says so.
          this.store.setState({ sort: message.sort, order: message.ids, version });
        }
        break;
      case "diff": {
        if ("folderIds" in message) {
          state.entries.applyResultsDiff(message);
        } else {
          state.entries.applyDiff(message);
        }
        const gone = new Set(message.removed);
        if (gone.size === 0) {
          this.store.setState({ version });
          break;
        }
        // The order that follows leaves them out; until it comes, so does this one.
        const order = state.order?.filter((id) => !gone.has(id));
        // The removed ids are few; the selection can be the whole folder.
        let selected = state.selected;
        if (message.removed.some((id) => state.selected.has(id))) {
          const kept = new Set(state.selected);
          for (const id of gone) {
            kept.delete(id);
          }
          selected = kept;
        }
        const before = this.shownCache;
        const lost = (id: number | undefined) => id !== undefined && gone.has(id);
        this.store.setState({
          order,
          selected,
          anchor: lost(state.anchor) ? undefined : state.anchor,
          focused: lost(state.focused) ? undefined : state.focused,
          version,
        });
        // As in Explorer, the focus goes to the row that takes the removed one's place.
        if (lost(state.focused) && before) {
          const at = before.shown.rows.indexOf(state.focused ?? 0);
          const { rows } = this.shown(before.showHidden);
          const focused = at < 0 ? undefined : rows[Math.min(at, rows.length - 1)];
          this.store.setState({ focused, anchor: lost(state.anchor) ? focused : state.anchor });
        }
        break;
      }
      case "done":
        if ("stopped" in message && state.search) {
          const { found, checked, skipped, rustMs, stopped } = message;
          this.store.setState({
            status: "ready",
            search: {
              ...state.search,
              phase: stopped ? "stopped" : "done",
              found,
              checked,
              skipped,
              ms: rustMs,
            },
          });
        } else {
          this.store.setState({ status: "ready" });
        }
        this.giveBack();
        break;
      case "error":
        this.restore = undefined;
        this.store.setState({
          status: "failed",
          error: message.error,
          search: state.search && { ...state.search, phase: "done" },
        });
        break;
    }
    if (message.kind === "diff") {
      // A selected entry renamed (in Explorer, say) to a name the filter hides.
      this.unselectFiltered();
    }
    for (const listener of this.listeners) {
      listener(message);
    }
  }

  /**
   * Entries the filter hides leave the selection and lose the focus, so a file operation never
   * acts on files the list doesn't show.
   */
  private unselectFiltered(): void {
    const { filter, entries, selected, focused } = this.store.getState();
    if (filter === "") {
      return;
    }
    const matches = wildcardMatcher(filter);
    const shown = (id: number) => matches(entries.names[id] ?? "");
    const kept = [...selected].filter(shown);
    const keepFocus = focused === undefined || shown(focused);
    if (kept.length < selected.size || !keepFocus) {
      this.store.setState({
        selected: kept.length < selected.size ? new Set(kept) : selected,
        focused: keepFocus ? focused : undefined,
      });
    }
  }

  /**
   * The folder's entries are all in: gives back what `open` was asked to restore, by name. The
   * focused entry is selected too unless `selected` says otherwise, and the list scrolls to where
   * it was or to the focused entry. Names the folder no longer has are left out.
   */
  private giveBack(): void {
    const restore = this.restore;
    this.restore = undefined;
    if (!restore) {
      return;
    }
    const { entries } = this.store.getState();
    const wanted = new Set(restore.selected ?? []);
    if (restore.focus !== undefined) {
      wanted.add(restore.focus);
    }
    const ids = new Map<string, number>();
    for (let id = 0; id < entries.count && ids.size < wanted.size; id++) {
      const name = entries.names[id];
      if (name !== undefined && wanted.has(name) && !entries.removed.has(id)) {
        ids.set(name, id);
      }
    }
    const focused = restore.focus === undefined ? undefined : ids.get(restore.focus);
    const names = restore.selected ?? (restore.focus === undefined ? [] : [restore.focus]);
    const selected = new Set<number>();
    for (const name of names) {
      const id = ids.get(name);
      if (id !== undefined) selected.add(id);
    }
    const scrollTo: ScrollTo | undefined =
      restore.scrollTop !== undefined
        ? { kind: "top", top: restore.scrollTop }
        : focused !== undefined
          ? { kind: "reveal", id: focused }
          : undefined;
    this.store.setState({ selected, anchor: focused, focused, scrollTo });
  }
}

/** A slice of a folder's state; the component re-renders when it changes. */
export function useFolder<T>(folder: Folder, selector: (state: FolderState) => T): T {
  return useStore(folder.store, selector);
}
