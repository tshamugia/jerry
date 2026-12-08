import { type ReactNode, useEffect, useId, useRef, useState } from "react";
import { type AttributesFailure, type EntryDetails, entryIconUrl, IconKey } from "../../ipc";
import { useSetting } from "../../stores/settings";
import { errorText, strings } from "../../strings";
import { Dialog } from "../../ui/Dialog";
import { DialogButton, DialogButtons } from "../../ui/DialogButton";
import { dateText, typeName } from "../file-list/format";
import {
  applyProperties,
  closeProperties,
  type PropertiesDialogState,
  type PropertiesRequest,
  usePropertiesDialog,
} from "./flow";
import { type Calculated, calculateSizes, stopSizes, useListingSizes } from "./sizes";

const t = strings.properties;

/** `FILE_ATTRIBUTE_*` the dialog reads. */
const READ_ONLY = 0x1;
const HIDDEN = 0x2;
const DIRECTORY = 0x10;

/** The item's icon, as the preview shows it (design: «Preview panel»). */
const ICON_PX = 32;

/** Failures listed by name; the rest are counted. */
const LISTED = 50;

/** An attribute on all the items, on none, or on some. */
type Tri = boolean | "mixed";

/**
 * Properties (Alt+Enter): the palette's dialog with the chosen items' details in a label column,
 * as the preview lists metadata, and Read-only and Hidden as checkboxes. OK (Enter) changes what
 * was changed; Esc and Cancel change nothing.
 */
export function PropertiesDialog() {
  const dialog = usePropertiesDialog((state) => state.dialog);
  return (
    <Dialog
      open={dialog !== undefined}
      onClose={closeProperties}
      title={dialog ? titleOf(dialog.request) : ""}
      closeHint={t.close}
    >
      {dialog && <Body key={dialog.request.ids.join(",")} dialog={dialog} />}
    </Dialog>
  );
}

function titleOf({ folder, ids }: PropertiesRequest): string {
  const [only] = ids;
  const name = only === undefined ? undefined : folder.store.getState().entries.names[only];
  return t.title(ids.length, name);
}

function Body({ dialog }: { dialog: PropertiesDialogState }) {
  switch (dialog.kind) {
    case "reading":
      return (
        <Closing>
          <p className="text-fg-2">{t.reading}</p>
        </Closing>
      );
    case "failed":
      return (
        <Closing>
          <p>{errorText(dialog.error)}</p>
        </Closing>
      );
    case "read":
      return <Details request={dialog.request} details={dialog.details} />;
    case "notChanged":
      return <NotChanged request={dialog.request} failures={dialog.failures} />;
  }
}

/** Text and a Close button. */
function Closing({ children }: { children: ReactNode }) {
  return (
    <div className="flex flex-col">
      <div className="px-4 py-3.5">{children}</div>
      <DialogButtons>
        <DialogButton onClick={closeProperties}>{t.cancel}</DialogButton>
      </DialogButtons>
    </div>
  );
}

const isFolder = (item: EntryDetails) => (item.attributes & DIRECTORY) !== 0;

/** Whether `bit` is on every item, none, or some; `undefined` without items. */
function triOf(items: readonly EntryDetails[], bit: number): Tri | undefined {
  if (items.length === 0) return undefined;
  const on = items.filter((item) => (item.attributes & bit) !== 0).length;
  return on === 0 ? false : on === items.length ? true : "mixed";
}

/** The folder a path is in, as text: up to its last `\`, which a drive root keeps. */
function parentOf(path: string): string {
  const cut = path.lastIndexOf("\\");
  if (cut < 0) return path;
  const parent = path.slice(0, cut);
  return parent.endsWith(":") ? `${parent}\\` : parent;
}

const nameOf = (path: string) => path.slice(path.lastIndexOf("\\") + 1);

/** What the folders among `details` hold together, and how far their counts are. */
function folderTotals(folders: readonly EntryDetails[], sizes: ReadonlyMap<number, Calculated>) {
  const total = { bytes: 0, files: 0, folders: 0, skipped: 0 };
  let counting = false;
  let missing = false;
  const errors: { name: string; text: string }[] = [];
  for (const item of folders) {
    const calculated = sizes.get(item.entry);
    if (calculated === undefined) {
      missing = true;
      continue;
    }
    if (calculated.error) {
      errors.push({ name: nameOf(item.path), text: errorText(calculated.error) });
      continue;
    }
    counting ||= !calculated.done;
    total.bytes += calculated.size.bytes;
    total.files += calculated.size.files;
    total.folders += calculated.size.folders;
    total.skipped += calculated.size.skipped;
  }
  return { total, counting, missing, errors };
}

function Details({ request, details }: { request: PropertiesRequest; details: EntryDetails[] }) {
  const { folder, listing } = request;
  const sizes = useListingSizes(listing) ?? new Map<number, Calculated>();
  const dateFormat = useSetting("dateFormat") ?? "DD.MM.YYYY";
  const files = details.filter((item) => !isFolder(item));
  const folders = details.filter(isFolder);
  const folderIds = folders.map((item) => item.entry);
  const { total, counting, missing, errors } = folderTotals(folders, sizes);
  const bytes = files.reduce((sum, item) => sum + item.size, 0) + total.bytes;
  const [only] = details;
  const single = details.length === 1 ? only : undefined;

  const readOnlyAt = triOf(files, READ_ONLY);
  const hiddenAt = triOf(details, HIDDEN);
  const [readOnly, setReadOnly] = useState(readOnlyAt);
  const [hidden, setHidden] = useState(hiddenAt);
  const ok = useRef<HTMLButtonElement>(null);
  useEffect(() => ok.current?.focus({ preventScroll: true }), []);

  const apply = () =>
    void applyProperties({
      readOnly: readOnly !== readOnlyAt && typeof readOnly === "boolean" ? readOnly : null,
      hidden: hidden !== hiddenAt && typeof hidden === "boolean" ? hidden : null,
    });

  const parents = new Set(details.map((item) => parentOf(item.path)));
  const [location] = parents;
  const icon =
    single &&
    entryIconUrl(
      {
        listing,
        id: single.entry,
        key: folder.store.getState().entries.iconKeys[single.entry] ?? IconKey.file,
        modified: single.modified,
      },
      ICON_PX,
    );

  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-1.5 px-4 py-3.5">
        {single && (
          <div className="mb-2 flex items-center gap-3">
            {icon && <img src={icon} alt="" className="size-8 shrink-0" />}
            <div className="flex min-w-0 flex-col">
              <span className="break-words font-semibold">{nameOf(single.path)}</span>
            </div>
          </div>
        )}
        <Row label={t.labels.type}>
          {single
            ? typeName(nameOf(single.path), isFolder(single))
            : t.kinds(files.length, folders.length)}
        </Row>
        <Row label={t.labels.location}>
          <span className="break-all">
            {parents.size === 1 && location !== undefined ? location : t.variousFolders}
          </span>
        </Row>
        <Row label={t.labels.size}>
          <SizeValue
            bytes={bytes}
            counting={counting}
            missing={missing}
            onStop={() => stopSizes(listing, folderIds)}
            onCalculate={() => calculateSizes(folder, folderIds)}
          />
          {total.skipped > 0 && <p className="text-fg-2 text-small">{t.skipped(total.skipped)}</p>}
          {errors.map((error) => (
            <p key={error.name} className="break-words text-red text-small">
              {error.name}: {error.text}
            </p>
          ))}
        </Row>
        {folders.length > 0 && !missing && (
          <Row label={t.labels.contains}>
            {t.contains(files.length + total.files, total.folders + (single ? 0 : folders.length))}
          </Row>
        )}
        {single && (
          <>
            <Row label={t.labels.created}>{dateText(single.created, dateFormat)}</Row>
            <Row label={t.labels.modified}>{dateText(single.modified, dateFormat)}</Row>
          </>
        )}
        <Row label={t.labels.attributes}>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-1">
            <Check
              label={t.readOnly}
              value={readOnly}
              disabled={readOnlyAt === undefined}
              hint={readOnlyAt === undefined ? t.filesOnly : undefined}
              onChange={() => setReadOnly(readOnly !== true)}
              onEnter={apply}
            />
            <Check
              label={t.hidden}
              value={hidden}
              onChange={() => setHidden(hidden !== true)}
              onEnter={apply}
            />
          </div>
        </Row>
      </div>
      <DialogButtons>
        <DialogButton ref={ok} primary onClick={apply}>
          {t.ok}
        </DialogButton>
        <DialogButton onClick={closeProperties}>{t.cancel}</DialogButton>
      </DialogButtons>
    </div>
  );
}

/** A label and its value, as the preview's metadata list (84 px label column). */
function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex gap-3 text-small">
      <span className="w-21 shrink-0 text-fg-2">{label}</span>
      <div className="flex min-w-0 flex-1 flex-col gap-0.5 tabular-nums">{children}</div>
    </div>
  );
}

function SizeValue({
  bytes,
  counting,
  missing,
  onStop,
  onCalculate,
}: {
  bytes: number;
  counting: boolean;
  missing: boolean;
  onStop: () => void;
  onCalculate: () => void;
}) {
  // As the results tab's Stop (design: «Results tab»).
  const button = "h-6 shrink-0 rounded-kbd border border-ctrl-border px-2 text-fg hover:bg-hover";
  if (counting) {
    return (
      <span className="flex items-center gap-2">
        {t.counting(bytes)}
        <button type="button" className={button} onClick={onStop}>
          {t.stop}
        </button>
      </span>
    );
  }
  if (missing) {
    return (
      <span className="flex items-center gap-2">
        {t.notCounted}
        <button type="button" className={button} onClick={onCalculate}>
          {t.calculate}
        </button>
      </span>
    );
  }
  return <span>{t.size(bytes)}</span>;
}

/**
 * A checkbox that can show "some of them" (indeterminate). Enter on it is the dialog's OK, as in
 * Windows' dialogs; Space toggles it.
 */
function Check({
  label,
  value,
  disabled = false,
  hint,
  onChange,
  onEnter,
}: {
  label: string;
  value: Tri | undefined;
  disabled?: boolean;
  hint?: string;
  onChange: () => void;
  onEnter: () => void;
}) {
  const id = useId();
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (box.current) box.current.indeterminate = value === "mixed";
  }, [value]);
  return (
    <label
      htmlFor={id}
      title={hint}
      className={`flex items-center gap-2 ${disabled ? "text-disabled" : ""}`}
    >
      <input
        ref={box}
        id={id}
        type="checkbox"
        checked={value === true}
        disabled={disabled}
        onChange={onChange}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            onEnter();
          }
        }}
        className="accent-accent"
      />
      {label}
    </label>
  );
}

function NotChanged({
  request,
  failures,
}: {
  request: PropertiesRequest;
  failures: AttributesFailure[];
}) {
  const { names } = request.folder.store.getState().entries;
  const listed = failures.slice(0, LISTED);
  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-2 px-4 py-3.5">
        <p>{t.failed(failures.length)}</p>
        <ul className="flex max-h-60 flex-col gap-1.5 overflow-y-auto text-small">
          {listed.map((failure) => (
            <li key={failure.entry} className="break-words">
              <span className="font-semibold">{names[failure.entry] ?? ""}</span>{" "}
              <span className="text-fg-2">{errorText(failure.error)}</span>
            </li>
          ))}
        </ul>
        {failures.length > listed.length && (
          <p className="text-fg-2 text-small">{t.more(failures.length - listed.length)}</p>
        )}
      </div>
      <DialogButtons>
        <DialogButton primary onClick={closeProperties}>
          {t.dismiss}
        </DialogButton>
      </DialogButtons>
    </div>
  );
}
