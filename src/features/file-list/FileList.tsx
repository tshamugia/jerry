import { useVirtualizer } from "@tanstack/react-virtual";
import {
  type KeyboardEvent,
  type MouseEvent,
  memo,
  type PointerEvent,
  type ReactNode,
  type RefObject,
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { keyTarget } from "../../commands/dispatch";
import { lookup } from "../../commands/keymap";
import { isEnabled } from "../../commands/registry";
import { entryIconUrl, entryThumbUrl, IconKey, type View } from "../../ipc";
import { shownColumns } from "../../stores/columns";
import { type Folder, useFolder } from "../../stores/folder";
import { useKeymap } from "../../stores/keymap";
import { useSetting } from "../../stores/settings";
import type { Tab } from "../../stores/tabs";
import { type PaneSide, useWindow } from "../../stores/window";
import { errorText, strings } from "../../strings";
import { ContextMenu, openContextMenuAt } from "../../ui/ContextMenu";
import { useCutRows } from "../clipboard/clipboard";
import { openItems } from "../navigation/open";
import { nothingFocused } from "../navigation/panes";
import { sizeCellOf, useListingSizes } from "../properties/sizes";
import { beginRename, cancelRename, useRename } from "../rename/rename";
import { selectionOf } from "../selection/commands";
import {
  clickRow,
  indexOf,
  isMoveKey,
  moveTo,
  NO_MODIFIERS,
  type Page,
  rowForKey,
} from "../selection/model";
import { findByPrefix, TypeAhead } from "../selection/typeahead";
import { usePointerSelection } from "../selection/usePointerSelection";
import { ColumnHeader } from "./ColumnHeader";
import { columnWidths } from "./cells";
import { dragOut } from "./dragOut";
import { FileRow } from "./FileRow";
import { locationText } from "./format";
import { GridItem } from "./GridItem";
import { ListItem } from "./ListItem";
import { ListMenu, type ListMenuKind } from "./ListMenu";
import { boxOf, centerOffset, lineCount, pageOf, revealOffset } from "./layout";
import { useShownRows } from "./rows";
import { useLayout, useListColumn, useSizes, useViewport } from "./useLayout";

/** Rows rendered past each edge of the view in Details. */
const OVERSCAN = 8;
/** Lines rendered past each edge in Grid and List: a line there is many rows. */
const LINE_OVERSCAN = 2;
/** Icons are 16 px (design: «Icons»); Grid's are larger (`--jerry-grid-icon`). */
const ICON_PX = 16;
/** A folder that takes longer than this to read shows the loading bar. */
const LOADING_DELAY_MS = 200;
/**
 * A second click on a selected name renames it once this has passed without a third: Windows'
 * double-click time, as Explorer waits it out.
 */
const SLOW_CLICK_MS = 500;
/** From the keyboard, the item menu opens under the item, past its icon; the folder menu at the top. */
const ITEM_MENU_X_PX = 32;
const MENU_INSET_PX = 8;
/** The inline rename field (`RENAME_SCOPE`): a right click there isn't the list's. */
const RENAME_FIELD = '[data-command-scope="rename"]';

/**
 * A pane's file list, in the tab's view (#68): Details (a column header over rows), List (rows
 * in columns that scroll sideways) or Grid (cells with thumbnails). Each view mounts a list of
 * its own (`key`), so switching views starts from the focused entry.
 */
export const FileList = memo(function FileList({ tab, pane }: { tab: Tab; pane: PaneSide }) {
  const view = useFolder(tab.folder, (state) => state.view);
  return <ViewList key={view} view={view} tab={tab} pane={pane} />;
});

/**
 * The list in one view: virtualized with fixed sizes (rows of the density's height in Details
 * and List, 124 px cells in Grid), so 100 000 entries scroll at 60 fps. Rows show as the folder's
 * batches arrive and follow every change in it. Selection works as in Explorer in every view,
 * with the mouse (`usePointerSelection`; dragging a selected item takes the selection out of
 * Jerry, `dragOut`) and, while the list has the focus, with the arrows, Home, End, PageUp and
 * PageDown (Shift selects a range, Ctrl moves only the focus; in Grid ←→ step and ↑↓ go a line,
 * in List ←→ go a column) and by typing the first letters of a name. A double click (or a single
 * one, by the "click to open" setting) opens the row: a folder in the tab, a file in its program;
 * a middle click opens a folder in a new tab. A slow second click on the name of the one selected
 * row renames it, as F2 does (the field stays in the list while it scrolls). The list shows
 * `tab`'s folder and keeps its scroll position for when the tab shows again; the pane mounts one
 * per tab shown (`key`).
 */
function ViewList({ view, tab, pane }: { view: View; tab: Tab; pane: PaneSide }) {
  const { folder } = tab;
  const status = useFolder(folder, (state) => state.status);
  const error = useFolder(folder, (state) => state.error);
  const entries = useFolder(folder, (state) => state.entries);
  const filter = useFolder(folder, (state) => state.filter);
  const listing = useFolder(folder, (state) => state.listing);
  const searching = useFolder(folder, (state) => state.search !== undefined);
  const root = useFolder(folder, (state) => (state.search ? state.path : undefined));
  const sort = useFolder(folder, (state) => state.sort);
  const columnLayout = useFolder(folder, (state) => state.columns);
  const selected = useFolder(folder, (state) => state.selected);
  const focused = useFolder(folder, (state) => state.focused);
  const cutRows = useCutRows(listing, status === "ready");
  const calculated = useListingSizes(listing);
  const activePane = useWindow((state) => state.activePane === pane);
  const showExtensions = useSetting("showExtensions") ?? true;
  const foldersFirst = useSetting("foldersFirst") ?? true;
  const dateFormat = useSetting("dateFormat") ?? "DD.MM.YYYY";
  const clickToOpen = useSetting("clickToOpen") ?? "double";
  const density = useSetting("density") ?? "comfortable";
  const details = view === "details";

  useEffect(() => folder.setFoldersFirst(foldersFirst), [folder, foldersFirst]);

  // Selection (#30) works on these rows, so it never reaches entries the filter hides.
  const { rows, total } = useShownRows(folder);
  // Rows hidden again or filtered out leave the selection.
  useEffect(() => folder.keepShown(rows), [folder, rows]);

  const columns = useMemo(() => shownColumns(columnLayout), [columnLayout]);
  // The same array while only widths change, so dragging an edge repaints no row.
  // biome-ignore lint/correctness/useExhaustiveDependencies: compared by content.
  const stableColumns = useMemo(() => columns, [columns.join()]);

  const scroller = useRef<HTMLDivElement>(null);
  const body = useRef<HTMLDivElement>(null);
  const sizes = useSizes(density);
  const viewport = useViewport(scroller, body);
  const listColumn = useListColumn(view === "list", rows, entries.names, sizes, viewport, scroller);
  const layout = useLayout(view, sizes, viewport, listColumn);
  const { horizontal } = layout;
  /** From the scroll element's start to the first row's, along the scroll axis. */
  const margin = (horizontal ? viewport?.left : viewport?.top) ?? 0;
  const offsetOf = (element: HTMLElement) => (horizontal ? element.scrollLeft : element.scrollTop);
  const scrollTo = (element: HTMLElement, offset: number) => {
    if (horizontal) element.scrollLeft = offset;
    else element.scrollTop = offset;
  };
  /** How much of the rows shows along the scroll axis: under the header, past the padding. */
  const lengthOf = (element: HTMLElement) =>
    (horizontal ? element.clientWidth : element.clientHeight) - margin;

  // A tab shown again scrolls back to where it was, before the virtualizer reads the position.
  // biome-ignore lint/correctness/useExhaustiveDependencies: a view keeps its axis while it is mounted.
  useLayoutEffect(() => {
    if (scroller.current) {
      scrollTo(scroller.current, folder.scrollTop);
    }
  }, [folder]);
  useKeyboardHandOver(scroller, pane);

  const virtualizer = useVirtualizer({
    count: lineCount(layout, rows.length),
    horizontal,
    getScrollElement: () => scroller.current,
    estimateSize: () => layout.lineSize,
    overscan: details ? OVERSCAN : LINE_OVERSCAN,
    scrollMargin: margin,
    initialOffset: () => folder.scrollTop,
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: measures again for the new line size.
  useEffect(() => virtualizer.measure(), [virtualizer, layout.lineSize]);
  // Another folder starts at the top; the folder the list mounted with keeps the tab's place.
  const shownEntries = useRef(entries);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a view keeps its axis while it is mounted.
  useEffect(() => {
    if (shownEntries.current !== entries && scroller.current) {
      scrollTo(scroller.current, 0);
    }
    shownEntries.current = entries;
  }, [entries]);
  const slow = useDelayed(status === "loading", LOADING_DELAY_MS);

  const pointer = usePointerSelection({
    folder,
    rows,
    layout,
    scroller,
    body,
    margin,
    onDragOut: () => void dragOut(folder, rows),
  });
  const typeAhead = useMemo(() => new TypeAhead(), []);
  const rowIds = useId();

  // The entry being renamed here, and where it is among the rows.
  const editing = useRename((state) =>
    state.editing?.folder === folder ? state.editing.id : undefined,
  );
  const editingAt = useMemo(
    () => (editing === undefined ? undefined : indexOf(rows, editing)),
    [rows, editing],
  );
  useRenameEnd(scroller, editing, editingAt);
  const slowClick = useSlowClick(folder, activePane, clickToOpen === "double");

  /** The lines wholly in view: under the header, inside the padding. */
  const page = (): Page => {
    const element = scroller.current;
    return element ? pageOf(layout, offsetOf(element), lengthOf(element)) : { first: 0, last: 0 };
  };
  /** Scrolls row `index` into view, as little as it takes. */
  const reveal = (index: number) => {
    const element = scroller.current;
    if (element) {
      scrollTo(element, revealOffset(layout, index, offsetOf(element), lengthOf(element)));
    }
  };
  /** Scrolls row `index` to the middle of the view, unless it is in view already. */
  const center = (index: number) => {
    const element = scroller.current;
    if (element) {
      scrollTo(element, centerOffset(layout, index, offsetOf(element), lengthOf(element)));
    }
  };
  // A folder opened again (Back, Up, Refresh) scrolls to where it was, or to its focused entry;
  // so does another view, once the list knows its size.
  const scrollAsked = useFolder(folder, (state) => state.scrollTo);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `center` reads the latest sizes.
  useLayoutEffect(() => {
    const element = scroller.current;
    if (!scrollAsked || !element || !viewport) {
      return;
    }
    if (scrollAsked.kind === "top") {
      scrollTo(element, scrollAsked.top);
    } else {
      const at = indexOf(rows, scrollAsked.id);
      if (at !== undefined) center(at);
    }
    folder.scrolled();
  }, [folder, scrollAsked, rows, viewport]);

  // The context menu: on the selected items, or on the folder (empty space). Shift+F10 and the
  // Menu key open it at the focused item, as in Explorer, not where the browser would.
  const [menu, setMenu] = useState<ListMenuKind>("items");
  const fromKeyboard = useRef(false);
  const contextMenu = (event: MouseEvent) => {
    const target = event.target as Element;
    if (event.defaultPrevented) {
      return; // The column header's own menu.
    }
    if (target.closest(RENAME_FIELD)) {
      event.preventDefault(); // The rename field: no menu of the list's.
      return;
    }
    const keyboard = fromKeyboard.current;
    fromKeyboard.current = false;
    const onItem = keyboard
      ? folder.store.getState().selected.size > 0
      : target.closest("[data-id]") !== null;
    setMenu(onItem ? "items" : "folder");
  };
  const menuFromKeyboard = () => {
    const element = scroller.current;
    if (!element) {
      return;
    }
    const { selected, focused } = folder.store.getState();
    const anchor =
      focused !== undefined && selected.has(focused)
        ? focused
        : rows.find((id) => selected.has(id));
    const at = indexOf(rows, anchor);
    const box = element.getBoundingClientRect();
    let x = box.left + MENU_INSET_PX;
    let y = box.top + (viewport?.top ?? 0) + MENU_INSET_PX;
    if (at !== undefined) {
      reveal(at);
      const item = boxOf(layout, at);
      const left = (viewport?.left ?? 0) + item.left - element.scrollLeft;
      x = box.left + Math.max(0, left) + ITEM_MENU_X_PX;
      y = box.top + (viewport?.top ?? 0) + item.top + item.height - element.scrollTop;
    }
    fromKeyboard.current = true;
    openContextMenuAt(element, x, y);
  };

  const keyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    slowClick.cancel();
    // The list's own keys work while it has the focus, not a header button in it.
    if (
      event.defaultPrevented ||
      event.nativeEvent.isComposing ||
      event.target !== scroller.current
    ) {
      return;
    }
    if (isMenuKey(event)) {
      event.preventDefault();
      typeAhead.reset();
      menuFromKeyboard();
      return;
    }
    const selection = selectionOf(folder.store.getState());
    const at = indexOf(rows, selection.focused);
    // Navigation keys by `key`: they are the same on every layout, and the numpad's arrows
    // (NumLock off) come as `key` "ArrowDown" with `code` "Numpad2".
    if (isMoveKey(event.key, layout) && !event.altKey && !event.metaKey) {
      event.preventDefault();
      typeAhead.reset();
      const to = rowForKey(event.key, at, rows.length, page(), layout);
      if (to !== undefined) {
        const modifiers = { ctrl: event.ctrlKey, shift: event.shiftKey };
        folder.setSelection(moveTo(selection, rows, to, modifiers));
        reveal(to);
      }
      return;
    }
    // Type-to-select takes typed characters, by `key`: on the Georgian layout they are Georgian.
    const now = performance.now();
    const typed = [...event.key].length === 1 && !event.ctrlKey && !event.altKey && !event.metaKey;
    const space = event.key === " ";
    if (!typed || (space ? !typeAhead.active(now) : isShortcut(event))) {
      return;
    }
    event.preventDefault();
    const { prefix, after } = typeAhead.type(event.key, now);
    const start = at === undefined ? 0 : after ? at + 1 : at;
    const found = findByPrefix(rows, entries.names, prefix, rows.length ? start % rows.length : 0);
    if (found !== undefined) {
      folder.setSelection(clickRow(selection, rows, found, NO_MODIFIERS));
      reveal(found);
    }
  };

  const rowAt = (event: MouseEvent) => {
    const row = (event.target as Element).closest<HTMLElement>("[data-id]");
    return row ? Number(row.dataset.id) : undefined;
  };
  const click = (event: MouseEvent) => {
    const id = rowAt(event);
    if (pointer.wasDrag(event) || id === undefined || event.ctrlKey || event.shiftKey) {
      slowClick.cancel();
      return;
    }
    if (clickToOpen === "single") {
      openItems(pane, tab, [id]);
    } else {
      slowClick.clicked(id, event.detail);
    }
  };
  const doubleClick = (event: MouseEvent) => {
    slowClick.cancel();
    const id = rowAt(event);
    if (id !== undefined && clickToOpen === "double") {
      openItems(pane, tab, [id]);
    }
  };
  // A middle click on a folder opens it in a new tab, in the background, as a browser's link.
  const auxClick = (event: MouseEvent) => {
    const id = rowAt(event);
    if (event.button === 1 && id !== undefined && entries.isFolder(id)) {
      openItems(pane, tab, [id], { newTab: true });
    }
  };

  const name = pane === "left" ? strings.frame.leftPane : strings.frame.rightPane;
  const message =
    status === "failed" && error ? (
      <>
        <p>{errorText(error)}</p>
        <button
          type="button"
          onClick={() => void folder.refresh()}
          className="pointer-events-auto h-8 rounded-ctrl border border-ctrl-border bg-ctrl px-3 text-fg hover:bg-hover"
        >
          {strings.fileList.retry}
        </button>
      </>
    ) : rows.length > 0 ? null : filter !== "" && total > 0 ? (
      strings.fileList.noMatch
    ) : status === "ready" ? (
      searching ? (
        strings.search.nothingFound
      ) : (
        strings.fileList.empty
      )
    ) : slow ? (
      searching ? (
        strings.search.nothingYet
      ) : (
        strings.fileList.loading
      )
    ) : null;

  // The rows of the lines the virtualizer shows; the row being renamed stays, scrolled out of
  // view or not, so its field keeps the typing.
  const shown: number[] = [];
  for (const line of virtualizer.getVirtualItems()) {
    const first = line.index * layout.perLine;
    for (let index = first; index < Math.min(first + layout.perLine, rows.length); index++) {
      shown.push(index);
    }
  }
  if (editingAt !== undefined && !shown.includes(editingAt)) {
    shown.push(editingAt);
  }
  const focusShown = shown.some((index) => rows[index] === focused);
  const { rect } = pointer;

  /** What every view draws for row `index`. */
  const rowProps = (index: number) => {
    const id = rows[index] ?? 0;
    return {
      id,
      idPrefix: rowIds,
      index,
      name: entries.names[id] ?? "",
      attributes: entries.attributes[id] ?? 0,
      showExtensions,
      selected: selected.has(id),
      focused: focused === id,
      activePane,
      editing: editing === id,
      cut: cutRows.has(id),
    };
  };
  const iconOf = (id: number, px: number) => {
    const key = entries.iconKeys[id] ?? IconKey.file;
    const modified = entries.modified[id] ?? 0;
    return key === IconKey.own && listing === undefined
      ? undefined
      : entryIconUrl({ listing: listing ?? 0, id, key, modified }, px);
  };

  let items: ReactNode;
  if (details) {
    items = shown.map((index) => {
      const row = rowProps(index);
      const { id } = row;
      const location = entries.location(id);
      const counted = calculated?.get(id);
      const sizeCell = counted && sizeCellOf(counted);
      return (
        <FileRow
          key={id}
          {...row}
          top={boxOf(layout, index).top}
          columns={stableColumns}
          location={location}
          locationShown={
            location === undefined || root === undefined ? location : locationText(location, root)
          }
          size={entries.sizes[id] ?? 0}
          calculatedSize={sizeCell ? sizeCell.text : undefined}
          calculatedTitle={sizeCell ? sizeCell.title : undefined}
          modified={entries.modified[id] ?? 0}
          created={entries.created[id] ?? 0}
          icon={iconOf(id, ICON_PX)}
          dateFormat={dateFormat}
        />
      );
    });
  } else {
    items = shown.map((index) => {
      const row = rowProps(index);
      const { id } = row;
      const box = boxOf(layout, index);
      const place = { count: rows.length, left: box.left, top: box.top, width: box.width };
      return view === "grid" ? (
        <GridItem
          key={id}
          {...row}
          {...place}
          height={box.height}
          icon={iconOf(id, sizes.gridIcon)}
          thumb={
            listing === undefined
              ? undefined
              : entryThumbUrl(
                  {
                    listing,
                    id,
                    modified: entries.modified[id] ?? 0,
                    attributes: row.attributes,
                  },
                  sizes.gridThumb,
                )
          }
        />
      ) : (
        <ListItem key={id} {...row} {...place} icon={iconOf(id, ICON_PX)} />
      );
    });
  }
  const marquee = rect && (
    <div
      data-marquee
      className="pointer-events-none absolute border border-accent bg-marquee"
      style={rect}
    />
  );
  const size = virtualizer.getTotalSize();

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <ContextMenu
        label={menu === "items" ? strings.fileList.menu.items : strings.fileList.menu.folder}
        menu={<ListMenu kind={menu} folder={folder} />}
      >
        {/* biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useAriaPropsSupportedByRole: a grid in Details, a listbox in List and Grid; Biome can't read a role chosen at run time. */}
        <div
          ref={scroller}
          role={details ? "grid" : "listbox"}
          aria-label={strings.fileList.files(name)}
          aria-rowcount={details ? rows.length + 1 : undefined}
          aria-colcount={details ? stableColumns.length : undefined}
          aria-multiselectable
          aria-activedescendant={focusShown ? `${rowIds}${focused}` : undefined}
          aria-busy={status === "loading"}
          tabIndex={0}
          data-file-list={pane}
          data-view={view}
          className={`group relative min-h-0 flex-1 ${SCROLL[view]} ${focused === undefined ? "" : "focus-visible:outline-none"}`}
          style={details ? columnWidths(columnLayout) : undefined}
          onKeyDown={keyDown}
          onClick={click}
          onDoubleClick={doubleClick}
          onAuxClick={auxClick}
          onContextMenu={contextMenu}
          // No autoscroll on a middle press: it opens a folder in a new tab.
          onMouseDown={(event) => event.button === 1 && event.preventDefault()}
          {...pointer.handlers}
          onPointerDown={(event) => {
            slowClick.pressed(event);
            pointer.handlers.onPointerDown(event);
          }}
          onScroll={() => {
            folder.scrollTop = scroller.current ? offsetOf(scroller.current) : 0;
            pointer.handlers.onScroll();
          }}
        >
          {details ? (
            <div className="flex min-h-full w-max min-w-full flex-col">
              <ColumnHeader
                folder={folder}
                layout={columnLayout}
                columns={stableColumns}
                sort={sort}
                loading={slow}
              />
              <div ref={body} className="relative mt-1 shrink-0" style={{ height: size }}>
                {items}
                {marquee}
              </div>
            </div>
          ) : view === "grid" ? (
            <div className="min-h-full px-grid-pad-x py-grid-pad-y">
              <div ref={body} className="relative" style={{ height: size }}>
                {items}
                {marquee}
              </div>
            </div>
          ) : (
            <div className="flex h-full w-max min-w-full p-1">
              <div
                ref={body}
                className="relative shrink-0"
                style={{ width: size, height: layout.perLine * layout.across }}
              >
                {items}
                {marquee}
              </div>
            </div>
          )}
        </div>
      </ContextMenu>
      {!details && slow && <LoadingBar />}
      {message && (
        // Over the list, under its header, as wide as the pane even when the columns are wider.
        <div
          className={`pointer-events-none absolute inset-x-0 flex flex-col items-center gap-3 px-4 pt-6 text-center text-fg-2 ${details ? "top-col-header" : "top-0"}`}
        >
          {message}
        </div>
      )}
    </div>
  );
}

/** How each view's list scrolls: Details both ways (wide columns), Grid down, List sideways. */
const SCROLL: Record<View, string> = {
  details: "overflow-auto",
  grid: "overflow-x-hidden overflow-y-auto",
  list: "overflow-x-auto overflow-y-hidden",
};

/** List and Grid have no column header: the loading bar runs along the list's top edge. */
function LoadingBar() {
  return (
    <div className="pointer-events-none absolute inset-x-0 top-0 h-0.5 overflow-hidden">
      <div className="h-full w-1/3 animate-loading bg-accent motion-reduce:animate-none" />
    </div>
  );
}

/** Panes whose list had the keyboard when it unmounted: the next one there (another tab's) takes it. */
const handOver = new Set<PaneSide>();

/**
 * Hands the keyboard from a pane's list to the list that replaces it: switching tabs with the
 * keyboard (Ctrl+Tab) or the view (Ctrl+Shift+2) keeps typing in the list. A list mounting
 * otherwise takes nothing.
 */
function useKeyboardHandOver(scroller: RefObject<HTMLDivElement | null>, pane: PaneSide): void {
  useLayoutEffect(() => {
    const view = scroller.current;
    // Only if the keyboard went nowhere meanwhile: back to two panes, it stays where it is.
    if (view && handOver.delete(pane) && nothingFocused()) {
      view.focus({ preventScroll: true });
    }
    // Before the list leaves the page, while it still has the focus.
    return () => {
      if (view && view === document.activeElement) {
        handOver.add(pane);
      }
    };
  }, [scroller, pane]);
}

/**
 * The end of a rename here gives the keyboard back to the list if the field had it, and an entry
 * the list no longer shows (filtered out, hidden) stops being renamed.
 */
function useRenameEnd(
  scroller: RefObject<HTMLDivElement | null>,
  editing: number | undefined,
  at: number | undefined,
): void {
  useEffect(() => {
    if (editing !== undefined && at === undefined) {
      cancelRename();
    }
  }, [editing, at]);
  const was = useRef<number | undefined>(undefined);
  useLayoutEffect(() => {
    const ended = was.current !== undefined && editing === undefined;
    was.current = editing;
    if (ended && nothingFocused()) {
      scroller.current?.focus({ preventScroll: true });
    }
  }, [scroller, editing]);
}

/**
 * Explorer's slow double click: a press on the name of the one selected row, which has the focus,
 * in the active pane, then no second click within `SLOW_CLICK_MS`, renames it. Keys, a double
 * click or another press call it off.
 */
function useSlowClick(folder: Folder, activePane: boolean, enabled: boolean) {
  const armed = useRef<number | undefined>(undefined);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const cancel = useCallback(() => {
    clearTimeout(timer.current);
    timer.current = undefined;
  }, []);
  useEffect(() => cancel, [cancel]);
  const alone = (id: number) => {
    const { selected, focused } = folder.store.getState();
    return focused === id && selected.size === 1 && selected.has(id);
  };
  return {
    cancel,
    pressed(event: PointerEvent) {
      cancel();
      armed.current = undefined;
      const target = event.target as Element;
      const row = target.closest<HTMLElement>("[data-id]");
      const plain = event.button === 0 && !event.ctrlKey && !event.shiftKey && !event.altKey;
      if (enabled && activePane && plain && row && target.closest("[data-name]")) {
        const id = Number(row.dataset.id);
        armed.current = alone(id) ? id : undefined;
      }
    },
    clicked(id: number, clicks: number) {
      const was = armed.current;
      armed.current = undefined;
      if (was === id && clicks === 1) {
        timer.current = setTimeout(() => {
          timer.current = undefined;
          if (alone(id)) beginRename(folder, id);
        }, SLOW_CLICK_MS);
      }
    },
  };
}

/** Shift+F10 or the Menu key: the context menu, from the keyboard. */
function isMenuKey(event: KeyboardEvent): boolean {
  if (event.ctrlKey || event.altKey || event.metaKey) {
    return false;
  }
  return event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey);
}

/** Whether a key press runs a command where it lands ("?" opens the shortcut table). */
function isShortcut(event: KeyboardEvent): boolean {
  const command = lookup(useKeymap.getState().keymap, event.nativeEvent, keyTarget(event.target));
  return command !== undefined && isEnabled(command);
}

/** `on`, once it has stayed on for `ms`; off at once. */
function useDelayed(on: boolean, ms: number): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!on) {
      setLate(false);
      return;
    }
    const timer = setTimeout(() => setLate(true), ms);
    return () => clearTimeout(timer);
  }, [on, ms]);
  return on && late;
}
