import { type ReactNode, useCallback, useState } from "react";
import { entryIconUrl, entryThumbUrl } from "../../ipc";
import type { FolderEntries } from "../../stores/entries";
import { type FolderState, useFolder } from "../../stores/folder";
import { useShortcut } from "../../stores/keymap";
import { useSetting } from "../../stores/settings";
import { type Tab, useActiveTab } from "../../stores/tabs";
import { type PaneSide, useWindow } from "../../stores/window";
import { strings } from "../../strings";
import { DialogButton } from "../../ui/DialogButton";
import { IconButton } from "../../ui/IconButton";
import { CloudIcon, DropIcon, OpenIcon, PreviewPaneIcon } from "../../ui/icons";
import { Thumbnail } from "../../ui/Thumbnail";
import { focusListSoon } from "../filter/focus";
import { openItems } from "../navigation/open";
import { togglePreview } from "./commands";
import { usePreviewFile, usePreviewProperties, useSettled } from "./hooks";
import { metadataRows, type PreviewEntry, typeLine, withDetails } from "./metadata";
import { FileViewer } from "./viewers/FileViewer";
import { type FileDetails, viewerFor } from "./viewers/viewers";

const t = strings.preview;

/** The file's icon in the well while its thumbnail loads, or when it has none (`size-16`). */
const WELL_ICON_PX = 64;
/** The icon next to the file's name (`size-8`). */
const NAME_ICON_PX = 32;
/**
 * The box the thumbnail fits in: the well (`h-preview-well`, 196 px) inside its border and
 * padding, as wide as the panel less its own padding.
 */
const WELL_BOX_HEIGHT = 196 - 2 - 2 * 10;
const WELL_INSET = 2 * 16 + 2 + 2 * 10;
/** Thumbnail sizes step by this much, so a drag of the panel's edge doesn't ask for each pixel. */
const THUMB_STEP = 64;
/** The well: the stage the viewers show the file in. */
const WELL = "h-preview-well rounded-well border border-stroke bg-preview-well";

/**
 * The preview panel (#69, PRD «Preview პანელი»): the active pane's selected file, shown by the
 * viewer for its type (`viewers/`) or as its thumbnail (`thumb://`), Open, and its details from
 * the listing, the Shell and the viewer. It follows the selection: the name shows at once, and
 * the file is read (thumbnail, Shell properties, the file itself) once the selection has stayed
 * put for a moment (`useSettled`).
 *
 * Loaded on its own (`Frame`, `lazy`), after the first frame: nothing of it is on the start path.
 * The viewers come in chunks of their own too.
 *
 * `extra`: dev builds put the dev panel at its foot.
 */
export default function PreviewPanel({ extra }: { extra?: ReactNode }) {
  const pane = useWindow((state) => state.activePane);
  const tab = useActiveTab(pane);
  if (!tab) {
    return <PanelBody pane={pane} count={0} extra={extra} />;
  }
  return <FolderPreview key={`${pane}-${tab.id}`} pane={pane} tab={tab} extra={extra} />;
}

/** The entry the panel shows: the focused one if it is selected, else the first selected. */
function previewTarget(state: Pick<FolderState, "selected" | "focused">) {
  const { selected, focused } = state;
  if (focused !== undefined && selected.has(focused)) {
    return focused;
  }
  return selected.values().next().value;
}

function FolderPreview({ pane, tab, extra }: { pane: PaneSide; tab: Tab; extra: ReactNode }) {
  const { folder } = tab;
  const listing = useFolder(folder, (state) => state.listing);
  const target = useFolder(folder, previewTarget);
  const count = useFolder(folder, (state) => state.selected.size);
  const path = useFolder(folder, (state) => state.path);
  const entries = useFolder(folder, (state) => state.entries);
  // Entries change in place: a renamed or rewritten file shows its new name, size and dates.
  useFolder(folder, (state) => state.version);

  const shown =
    listing !== undefined && target !== undefined && !entries.removed.has(target)
      ? target
      : undefined;
  const key = shown === undefined ? "" : `${listing}:${shown}`;
  const ready = useSettled(key) === key;
  const url = usePreviewFile(
    listing,
    shown,
    shown === undefined ? "" : versionOf(entries, shown),
    ready,
  );

  const open = shown === undefined ? undefined : () => openItems(pane, tab, [shown]);
  return (
    <PanelBody pane={pane} count={count} onOpen={open} extra={extra}>
      {listing !== undefined && shown !== undefined && open ? (
        <FilePreview
          listing={listing}
          id={shown}
          entries={entries}
          location={entries.location(shown) ?? path}
          ready={ready}
          url={url}
          onOpen={open}
        />
      ) : undefined}
    </PanelBody>
  );
}

/**
 * Stands for the content of file `id` and where it is: another one means the file was saved
 * again, renamed, or went to or came from the cloud. A folder's content is never served.
 */
function versionOf(entries: FolderEntries, id: number): string {
  return entries.isFolder(id)
    ? ""
    : [entries.modified[id], entries.sizes[id], entries.isCloudOnly(id), entries.names[id]].join(
        ":",
      );
}

function PanelBody({
  pane,
  count,
  onOpen,
  extra,
  children,
}: {
  pane: PaneSide;
  count: number;
  onOpen?: () => void;
  extra: ReactNode;
  children?: ReactNode;
}) {
  const openLabel = strings.withShortcut(t.openDefault, useShortcut("open"));
  const hideLabel = strings.withShortcut(t.hide, useShortcut("togglePreview"));
  return (
    <>
      <div className="flex h-11 shrink-0 items-center justify-between gap-2 pr-2 pl-4">
        <span className="min-w-0 truncate font-semibold text-fg-2 text-small">
          {strings.frame.preview}
          {count > 1 && <span className="font-normal text-fg-3">{` ${t.ofSelected(count)}`}</span>}
        </span>
        <span className="flex gap-0.5">
          <IconButton
            label={openLabel}
            disabled={!onOpen}
            onClick={onOpen}
            className="size-toolbar-btn rounded-ctrl text-fg-2"
          >
            <OpenIcon />
          </IconButton>
          <IconButton
            label={hideLabel}
            onClick={() => {
              togglePreview();
              focusListSoon(pane);
            }}
            className="size-toolbar-btn rounded-ctrl text-fg-2"
          >
            <PreviewPaneIcon />
          </IconButton>
        </span>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto pb-4">
        {children ?? <p className="px-4 text-fg-3 text-small">{t.nothing}</p>}
        {extra && <div className="mt-6 px-3">{extra}</div>}
      </div>
    </>
  );
}

interface FileProps {
  listing: number;
  id: number;
  entries: FolderEntries;
  location: string | undefined;
  /** The selection has settled on it: read the file. */
  ready: boolean;
  /** Where the core serves the file, once it does. */
  url: string | undefined;
  onOpen: () => void;
}

function FilePreview({ listing, id, entries, location, ready, url, onOpen }: FileProps) {
  const dateFormat = useSetting("dateFormat") ?? "DD.MM.YYYY";
  const width = useSetting("previewWidth") ?? 0;
  const folder = entries.isFolder(id);
  const attributes = entries.attributes[id] ?? 0;
  const modified = entries.modified[id] ?? 0;
  const cloudOnly = !folder && entries.isCloudOnly(id);
  const entry: PreviewEntry = {
    name: entries.names[id] ?? "",
    folder,
    size: entries.sizes[id] ?? 0,
    created: entries.created[id] ?? 0,
    modified,
    location,
  };
  // By URL: what a viewer found in one file is never said of another.
  const [found, setFound] = useState<{ url: string | undefined; details: FileDetails }>();
  const onDetails = useCallback((details: FileDetails) => setFound({ url, details }), [url]);
  const properties = usePreviewProperties(listing, id, modified, attributes, ready && !folder);
  const shell = withDetails(properties, found && found.url === url ? found.details : undefined);
  const icon = { listing, id, key: entries.iconKeys[id] ?? 0, modified };
  const thumb = ready
    ? entryThumbUrl({ listing, id, modified, attributes }, thumbBox(width))
    : undefined;

  return (
    <>
      <div className="flex flex-col gap-2 px-4">
        <FileViewer
          viewer={viewerFor({ name: entry.name, folder, cloudOnly })}
          url={url}
          name={entry.name}
          stage={WELL}
          cover={
            <Thumbnail
              src={thumb}
              icon={entryIconUrl(icon, WELL_ICON_PX)}
              className="min-h-0 w-full flex-1"
              iconClassName="size-16"
            />
          }
          note={
            cloudOnly && (
              <p className="flex items-center gap-1.5 text-fg-2 text-small">
                <CloudIcon />
                {t.cloudOnly}
              </p>
            )
          }
          onDetails={onDetails}
        />
        <div className="flex items-start gap-2.5 pt-0.5">
          <img
            src={entryIconUrl(icon, NAME_ICON_PX)}
            alt=""
            draggable={false}
            className="size-8 shrink-0"
          />
          <div className="flex min-w-0 flex-col gap-0.5">
            <span className="break-words font-semibold text-title leading-snug">{entry.name}</span>
            <span className="text-fg-2 text-small">{typeLine(entry, shell)}</span>
          </div>
        </div>
        <div className="flex gap-2">
          <DialogButton primary className="flex-1" onClick={onOpen}>
            {t.open}
          </DialogButton>
          <DialogButton
            disabled
            title={t.openWithLater}
            className="inline-flex flex-1 items-center justify-center gap-1.5"
          >
            {t.openWith}
            <DropIcon />
          </DialogButton>
        </div>
      </div>
      <div className="mx-4 mt-3.5 mb-1.5 h-px bg-stroke" />
      <dl
        aria-label={t.metadata}
        className="grid grid-cols-[var(--spacing-preview-label)_minmax(0,1fr)] gap-x-2 gap-y-1.75 px-4 text-small"
      >
        {metadataRows(entry, shell, dateFormat).map((row) => (
          <div key={row.label} className="contents">
            <dt className="text-fg-2">{row.label}</dt>
            <dd className="break-words">{row.value}</dd>
          </div>
        ))}
      </dl>
    </>
  );
}

/**
 * The CSS size to ask the thumbnail for: the well's longer side at panel width `width`, in steps.
 * The thumbnail fits a square of that size, so it fills the well either way it lies.
 */
function thumbBox(width: number): number {
  const box = Math.max(width - WELL_INSET, WELL_BOX_HEIGHT);
  return Math.ceil(box / THUMB_STEP) * THUMB_STEP;
}
