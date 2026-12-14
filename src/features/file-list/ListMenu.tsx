import type { ReactNode } from "react";
import { type Keymap, shortcutsOf } from "../../commands/keymap";
import {
  type Command,
  type CommandId,
  commandById,
  isBuilt,
  isEnabled,
  runCommand,
} from "../../commands/registry";
import type { ClipboardContent } from "../../ipc";
import { DEFAULT_COLUMNS, RESULT_COLUMNS } from "../../stores/columns";
import { type Folder, useFolder } from "../../stores/folder";
import { useKeymap } from "../../stores/keymap";
import { openOverlay } from "../../stores/overlay";
import { useSetting } from "../../stores/settings";
import { useWindow } from "../../stores/window";
import { strings } from "../../strings";
import {
  MenuCheckbox,
  MenuItem,
  type MenuModifiers,
  MenuRadio,
  MenuRadioGroup,
  MenuSeparator,
  MenuSub,
} from "../../ui/ContextMenu";
import { pasteEntries, useClipboardContent } from "../clipboard/clipboard";
import { startDelete } from "../delete/flow";
import { focusList } from "../filter/focus";
import { chosenItems } from "../navigation/open";
import { openInTerminal } from "../navigation/shell";
import { canStopCalculating } from "../properties/sizes";
import { shownRows } from "../selection/commands";
import { addFavorite } from "../sidebar/favorites";
import { VIEW_COMMANDS, VIEWS } from "./view";

const t = strings.fileList.menu;

/** Which menu: on the selected items, or on the folder itself (a right click on empty space). */
export type ListMenuKind = "items" | "folder";

/** A registry command in the menu, with its title and shortcut from there. */
interface Entry {
  id: CommandId;
  /** Instead of the command's title. */
  title?: string;
  /** Instead of the command's own handler: the menu's items, not the keyboard's. */
  run?: (modifiers: MenuModifiers) => void;
  /** Off for now, on top of the command's own `enabled`. */
  off?: boolean;
  /** Whether it can run, in place of the command's own `enabled`: the menu's target differs. */
  enabled?: boolean;
  /** Opens a field: runs once the menu has closed (`MenuItem`'s `afterClose`). */
  afterClose?: boolean;
  /** Shown, grayed out, before it is built: the place of "Windows options…" (v1.0). */
  reserved?: boolean;
}

type Item = Entry | { sub: "view" | "sortBy" };

/**
 * The file list's context menu (PRD «Context menu»): Jerry's own, short, from the command
 * registry, every command with its shortcut. On items: open, the clipboard, rename, duplicate and
 * delete, copy path and name, favorites, terminal and Explorer. On the folder: new folder and file,
 * paste, view, sort, refresh and terminal. Commands not built yet (Quick Look) stay out until they
 * are; "Windows options…" keeps its place at the end (v1.0). The items act on the active pane,
 * which the right click made the list's.
 */
export function ListMenu({ kind, folder }: { kind: ListMenuKind; folder: Folder }) {
  const keymap = useKeymap((state) => state.keymap);
  const clipboard = useClipboardContent();
  // Search results (#66) have no folder of their own: no new folder, paste or terminal there.
  const results = useFolder(folder, (state) => state.search !== undefined);
  const groups = (
    kind === "items" ? itemGroups(folder, clipboard, results) : folderGroups(clipboard, results)
  )
    .map((group) => group.filter(shown))
    .filter((group) => group.length > 0);
  return groups.map((group, at) => (
    <MenuGroup key={group.map(itemKey).join()} first={at === 0}>
      {group.map((item) =>
        "sub" in item ? (
          item.sub === "view" ? (
            <ViewMenu key="view" keymap={keymap} folder={folder} />
          ) : (
            <SortMenu key="sortBy" folder={folder} />
          )
        ) : (
          <CommandItem key={item.id} entry={item} keymap={keymap} />
        ),
      )}
    </MenuGroup>
  ));
}

function MenuGroup({ first, children }: { first: boolean; children: ReactNode }) {
  return (
    <>
      {!first && <MenuSeparator />}
      {children}
    </>
  );
}

/**
 * The menu on items: the chosen rows of the active pane (the selected ones). In search results,
 * Open file location too, and Paste only into a folder among them.
 */
function itemGroups(
  folder: Folder,
  clipboard: ClipboardContent | null,
  results: boolean,
): Item[][] {
  const ids = chosenItems(folder, shownRows(folder));
  const { entries } = folder.store.getState();
  const folders = ids.filter((id) => entries.isFolder(id));
  const [only] = ids;
  // A folder alone takes Paste and Add to favorites; Open in Terminal opens in it too.
  const oneFolder = ids.length === 1 && folders.length === 1 ? only : undefined;
  return [
    [
      { id: "open" },
      ...(folders.length > 0 && folders.length === ids.length
        ? [{ id: "openInNewTab" } as const]
        : []),
      ...(results ? [{ id: "openFileLocation" } as const] : []),
      { id: "quickLook" },
    ],
    [
      { id: "cut" },
      { id: "copy" },
      {
        ...paste(clipboard),
        ...(results ? { enabled: oneFolder !== undefined } : {}),
        run: () => void pasteEntries(oneFolder ?? null),
      },
    ],
    [
      { id: "rename", afterClose: true },
      { id: "duplicate" },
      // Shift+Delete, as in Explorer: for good, after its question.
      { id: "recycle", title: t.delete, run: ({ shift }) => void startDelete(shift) },
    ],
    [
      { id: "copyPath" },
      { id: "copyName" },
      ...(oneFolder === undefined
        ? []
        : [{ id: "addFavorite", run: () => void addFavorite(oneFolder) } as const]),
    ],
    [
      { id: "openInTerminal" },
      { id: "showInExplorer" },
      // Calculate size on folders, Stop while one of them is counted (#74).
      ...(folders.length === 0
        ? []
        : [{ id: canStopCalculating() ? "stopCalculateSize" : "calculateSize" } as const]),
      { id: "properties" },
    ],
    [{ id: "windowsOptions", reserved: true }],
  ];
}

/** Paste, named after what it makes of an image or text; off when there is nothing to paste. */
function paste(clipboard: ClipboardContent | null): Entry {
  const title = clipboard === "text" || clipboard === "image" ? t.pasteAs[clipboard] : undefined;
  return { id: "paste", title, off: clipboard === null };
}

/** The menu on the folder the list shows (a right click on empty space); search results have none. */
function folderGroups(clipboard: ClipboardContent | null, results: boolean): Item[][] {
  if (results) {
    return [[{ sub: "view" }, { sub: "sortBy" }, { id: "refresh" }]];
  }
  return [
    [{ id: "newFolder" }, { id: "newFile", afterClose: true, run: openNewFile }],
    [paste(clipboard)],
    [{ sub: "view" }, { sub: "sortBy" }, { id: "refresh" }],
    [{ id: "openInTerminal", run: () => void openInTerminal(true) }],
    [{ id: "windowsOptions", reserved: true }],
  ];
}

/** New file's window gives the focus back where it was: to the list, as the menu is gone by then. */
function openNewFile(): void {
  focusList(useWindow.getState().activePane);
  openOverlay("newFile");
}

/** Whether the item shows: a command that is built, or keeps its place. */
function shown(item: Item): boolean {
  if ("sub" in item) {
    return true;
  }
  const command = commandById(item.id);
  return command !== undefined && (isBuilt(command) || item.reserved === true);
}

function itemKey(item: Item): string {
  return "sub" in item ? item.sub : item.id;
}

function CommandItem({ entry, keymap }: { entry: Entry; keymap: Keymap<Command> }) {
  const command = commandById(entry.id);
  if (!command) {
    return null;
  }
  const enabled =
    (entry.enabled === undefined ? isEnabled(command) : entry.enabled && isBuilt(command)) &&
    entry.off !== true;
  return (
    <MenuItem
      shortcut={shortcutsOf(keymap, entry.id)[0]}
      disabled={!enabled}
      afterClose={entry.afterClose}
      onSelect={(modifiers) => (entry.run ? entry.run(modifiers) : runCommand(command))}
    >
      {entry.title ?? strings.commands[entry.id]}
    </MenuItem>
  );
}

/** View: the list's layout (Details, List, Grid), hidden files and row density. */
function ViewMenu({ keymap, folder }: { keymap: Keymap<Command>; folder: Folder }) {
  const showHidden = useSetting("showHidden") ?? false;
  const density = useSetting("density") ?? "comfortable";
  const shown = useFolder(folder, (state) => state.view);
  const shortcut = (id: CommandId) => shortcutsOf(keymap, id)[0];
  const toggle = (id: CommandId) => {
    const command = commandById(id);
    if (command) runCommand(command);
  };
  return (
    <MenuSub label={t.view}>
      <MenuRadioGroup
        value={shown}
        onValueChange={(value) => {
          const view = VIEWS.find((each) => each === value);
          if (view) folder.setView(view);
        }}
      >
        {VIEWS.map((view) => (
          <MenuRadio key={view} value={view} shortcut={shortcut(VIEW_COMMANDS[view])}>
            {strings.commands[VIEW_COMMANDS[view]]}
          </MenuRadio>
        ))}
      </MenuRadioGroup>
      <MenuSeparator />
      <MenuCheckbox
        checked={showHidden}
        shortcut={shortcut("toggleHidden")}
        onCheckedChange={() => toggle("toggleHidden")}
      >
        {t.hiddenFiles}
      </MenuCheckbox>
      <MenuCheckbox
        checked={density === "compact"}
        shortcut={shortcut("toggleDensity")}
        onCheckedChange={() => toggle("toggleDensity")}
      >
        {t.compactRows}
      </MenuCheckbox>
    </MenuSub>
  );
}

/** Sort by: a column, then the direction; the folder remembers it, as a header click. */
function SortMenu({ folder }: { folder: Folder }) {
  const sort = useFolder(folder, (state) => state.sort);
  const results = useFolder(folder, (state) => state.search !== undefined);
  const columns = (results ? RESULT_COLUMNS : DEFAULT_COLUMNS).order;
  return (
    <MenuSub label={t.sortBy}>
      <MenuRadioGroup
        value={sort.column}
        onValueChange={(value) => {
          const column = columns.find((each) => each === value);
          if (column) folder.sortTo(column, sort.descending);
        }}
      >
        {columns.map((column) => (
          <MenuRadio key={column} value={column}>
            {strings.fileList.columns[column]}
          </MenuRadio>
        ))}
      </MenuRadioGroup>
      <MenuSeparator />
      <MenuRadioGroup
        value={sort.descending ? "descending" : "ascending"}
        onValueChange={(value) => folder.sortTo(sort.column, value === "descending")}
      >
        <MenuRadio value="ascending">{t.ascending}</MenuRadio>
        <MenuRadio value="descending">{t.descending}</MenuRadio>
      </MenuRadioGroup>
    </MenuSub>
  );
}
