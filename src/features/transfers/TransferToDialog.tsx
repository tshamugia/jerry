import {
  type KeyboardEvent,
  type ReactNode,
  type RefObject,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { commands } from "../../ipc";
import { activeTab } from "../../stores/tabs";
import { useWindow } from "../../stores/window";
import { strings } from "../../strings";
import { Dialog } from "../../ui/Dialog";
import { DualPaneIcon, FolderIcon, RecentIcon } from "../../ui/icons";
import { Kbd } from "../../ui/Kbd";
import { addressError } from "../navigation/address";
import { useFavorites } from "../sidebar/favorites";
import {
  chooseTarget,
  dismissTransfer,
  otherPaneTarget,
  subjectOf,
  type TransferRequest,
  type TransferTarget,
  useTransferDialog,
} from "./start";

const t = strings.copying.choose;

/**
 * Copy to (Shift+F5) and Move to (Shift+F6), PRD «ორპანელიანი რეჟიმი»: where the chosen rows go.
 * The other pane's folder, the favorites and the recent folders are on top; typing narrows them by
 * name or path and offers the typed path itself, which the core resolves as the address bar does
 * (`%VARIABLES%`, `Downloads`, a share, relative to the folder shown). ↑↓ pick a row, Enter or a
 * click takes it, Esc closes.
 */
export function TransferToDialog() {
  const dialog = useTransferDialog((state) => state.dialog);
  const request = dialog?.kind === "choose" ? dialog.request : undefined;
  const input = useRef<HTMLInputElement>(null);
  return (
    <Dialog
      open={request !== undefined}
      onClose={dismissTransfer}
      title={request ? t.title(request.kind, subjectOf(request)) : ""}
      closeHint={strings.copying.closeHint}
      initialFocus={input}
    >
      {request && <ChooseForm request={request} input={input} />}
    </Dialog>
  );
}

/** A folder to pick: where it comes from, what it shows, and its destination once known. */
interface Place {
  key: string;
  group: "typed" | "otherPane" | "favorites" | "recent";
  name: string;
  path: string;
  /** The other pane's open listing; the rest ask the core for a folder token. */
  target?: TransferTarget;
}

const ICONS: Record<Place["group"], ReactNode> = {
  typed: <FolderIcon />,
  otherPane: <DualPaneIcon />,
  favorites: <FolderIcon />,
  recent: <RecentIcon />,
};

/** Text that reads as a path, not a name to look for: its row is the one Enter takes. */
const looksLikePath = (text: string) => /[\\/:]/.test(text);

/** The last part of a typed path, for the question a system folder's move asks. */
function lastPart(text: string): string {
  const parts = text.split(/[\\/]+/).filter((part) => part !== "");
  return parts.at(-1) ?? text;
}

function ChooseForm({
  request,
  input,
}: {
  request: TransferRequest;
  input: RefObject<HTMLInputElement | null>;
}) {
  // Neither the panes nor the folder shown change while the window is open.
  const [{ other, from }] = useState(() => ({
    other: otherPaneTarget(),
    from: activeTab(useWindow.getState().activePane)?.current()?.folder ?? null,
  }));
  const favorites = useFavorites((state) => state.favorites);
  const recent = useFavorites((state) => state.recent);
  const [text, setText] = useState("");
  const [highlight, setHighlight] = useState<number>();
  const [error, setError] = useState<string>();
  const busy = useRef(false);
  const listId = useId();

  const places = useMemo(() => {
    const seen = new Set<string>();
    const list: Place[] = [];
    const add = (place: Place) => {
      const key = place.path.toLowerCase();
      if (!seen.has(key)) {
        seen.add(key);
        list.push(place);
      }
    };
    if (other) {
      add({ key: "other", group: "otherPane", name: other.name, path: other.path, target: other });
    }
    for (const favorite of favorites) {
      add({ key: `f${favorite.id}`, group: "favorites", name: favorite.name, path: favorite.path });
    }
    for (const folder of recent) {
      add({ key: `r${folder.path}`, group: "recent", name: folder.name, path: folder.path });
    }
    return list;
  }, [other, favorites, recent]);

  const typed = text.trim();
  const rows = useMemo(() => {
    if (typed === "") {
      return places;
    }
    const needle = typed.toLowerCase();
    const matches = places.filter(
      (place) =>
        place.name.toLowerCase().includes(needle) || place.path.toLowerCase().includes(needle),
    );
    const own: Place = { key: "typed", group: "typed", name: typed, path: typed };
    return [own, ...matches];
  }, [places, typed]);
  // Typed text that reads as a path, or that names nothing listed, goes to its own row.
  const fallback = typed !== "" && !looksLikePath(typed) && rows.length > 1 ? 1 : 0;
  const at = Math.min(highlight ?? fallback, rows.length - 1);
  const picked = rows[at];

  const take = async (place: Place | undefined) => {
    if (!place || busy.current) {
      return;
    }
    if (place.target) {
      await chooseTarget(place.target);
      return;
    }
    busy.current = true;
    setError(undefined);
    const typedRow = place.group === "typed";
    const result = await commands.resolvePath(place.path, typedRow ? from : null);
    busy.current = false;
    if (result.status === "error") {
      setError(addressError(result.error, place.path));
      return;
    }
    if (result.data.select !== null) {
      setError(t.notFolder(place.path));
      return;
    }
    await chooseTarget({
      destination: { kind: "folder", folder: result.data.folder },
      name: typedRow ? lastPart(place.path) : place.name,
      path: place.path,
    });
  };

  const keyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) {
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      void take(picked);
    } else if (event.key === "ArrowDown" && rows.length > 0) {
      event.preventDefault();
      setHighlight(Math.min(at + 1, rows.length - 1));
    } else if (event.key === "ArrowUp" && rows.length > 0) {
      event.preventDefault();
      setHighlight(Math.max(at - 1, 0));
    }
  };

  return (
    <div className="flex flex-col">
      <label className="flex h-13 items-center gap-2.5 border-stroke border-b px-4 text-fg-2">
        <FolderIcon />
        <input
          ref={input}
          type="text"
          value={text}
          onChange={(event) => {
            setText(event.target.value);
            setHighlight(undefined);
            setError(undefined);
          }}
          onKeyDown={keyDown}
          aria-label={t.field}
          aria-autocomplete="list"
          aria-controls={rows.length > 0 ? listId : undefined}
          aria-activedescendant={picked ? `${listId}-${at}` : undefined}
          aria-invalid={error !== undefined}
          placeholder={t.placeholder}
          spellCheck={false}
          autoComplete="off"
          className="min-w-0 flex-1 bg-transparent text-fg text-input outline-none placeholder:text-fg-3"
        />
      </label>
      {error && (
        <p role="alert" className="border-stroke border-b px-4 py-2.5 text-red text-small">
          {error}
        </p>
      )}
      {rows.length > 0 && (
        <div
          id={listId}
          role="listbox"
          aria-label={t.field}
          // Picking with the mouse keeps the field's focus.
          onMouseDown={(event) => event.preventDefault()}
          className="flex flex-col px-1.5 pb-1.5"
        >
          {rows.map((place, index) => {
            const heading = index === 0 || rows[index - 1]?.group !== place.group;
            return (
              <PlaceRow
                key={place.key}
                id={`${listId}-${index}`}
                place={place}
                heading={heading ? t[place.group] : undefined}
                picked={index === at}
                onPick={() => void take(place)}
              />
            );
          })}
        </div>
      )}
      <footer className="flex h-9 shrink-0 items-center gap-4 border-stroke border-t px-4 text-caption text-fg-3">
        <span className="flex items-center gap-1.5">
          <Kbd>↵</Kbd> {t.hints.here(request.kind)}
        </span>
        {rows.length > 1 && (
          <span className="flex items-center gap-1.5">
            <Kbd>↑↓</Kbd> {t.hints.folders}
          </span>
        )}
        <span className="flex items-center gap-1.5">
          <Kbd>Esc</Kbd> {t.hints.close}
        </span>
      </footer>
    </div>
  );
}

function PlaceRow({
  id,
  place,
  heading,
  picked,
  onPick,
}: {
  id: string;
  place: Place;
  heading: string | undefined;
  picked: boolean;
  onPick: () => void;
}) {
  return (
    <>
      {heading !== undefined && (
        <p role="presentation" className="px-2.5 pt-2.5 pb-1 text-caption text-fg-3">
          {heading}
        </p>
      )}
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: the field's ↑↓ and Enter pick it (aria-activedescendant). */}
      <div
        id={id}
        role="option"
        tabIndex={-1}
        aria-selected={picked}
        onClick={onPick}
        className={`relative flex h-palette-row cursor-default items-center gap-2.5 rounded-ctrl pr-2.5 pl-2.5 ${picked ? "bg-sel" : "hover:bg-hover"}`}
      >
        {picked && (
          <span className="absolute top-1/2 left-0 h-4 w-0.75 -translate-y-1/2 rounded-bar bg-accent" />
        )}
        <span className="text-fg-3">{ICONS[place.group]}</span>
        <span className="min-w-0 truncate font-semibold">{place.name}</span>
        {place.path !== place.name && (
          <span className="min-w-0 flex-1 truncate text-fg-3 text-small">{place.path}</span>
        )}
      </div>
    </>
  );
}
