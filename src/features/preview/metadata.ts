import type { PreviewProperties } from "../../ipc";
import { sizeText, strings } from "../../strings";
import { dateText, typeName } from "../file-list/format";
import type { FileDetails } from "./viewers/viewers";

const t = strings.preview;

/** What the listing has of the entry in preview. */
export interface PreviewEntry {
  name: string;
  folder: boolean;
  /** Bytes; none for a folder. */
  size: number;
  /** Ms since the Unix epoch, as the listing batch has them. */
  created: number;
  modified: number;
  /** The folder it is in, as display text. */
  location: string | undefined;
}

/** A line of the panel's details: its label and its value. */
export interface MetadataRow {
  label: string;
  value: string;
}

const NO_PROPERTIES: PreviewProperties = {
  typeText: null,
  width: null,
  height: null,
  pages: null,
  title: null,
  authors: [],
  tags: [],
};

/**
 * The Shell properties, with what the viewer found in the file itself where the Shell has
 * nothing: Windows reads a PDF's page count, title and author only with a PDF program's property
 * handler installed.
 */
export function withDetails(
  shell: PreviewProperties | undefined,
  found: FileDetails | undefined,
): PreviewProperties | undefined {
  if (!found) {
    return shell;
  }
  const known = shell ?? NO_PROPERTIES;
  const sized = known.width !== null && known.height !== null;
  return {
    ...known,
    width: sized ? known.width : (found.width ?? null),
    height: sized ? known.height : (found.height ?? null),
    pages: known.pages ?? found.pages ?? null,
    title: known.title ?? found.title ?? null,
    authors: known.authors.length > 0 || !found.author ? known.authors : [found.author],
  };
}

/**
 * The line under the file's name: Windows' name for its type once the Shell properties are in
 * (`typeText`, "PDF Document"), the file list's until then, and a file's size.
 */
export function typeLine(entry: PreviewEntry, shell: PreviewProperties | undefined): string {
  const type = shell?.typeText ?? typeName(entry.name, entry.folder);
  return t.typeAndSize(type, entry.folder ? undefined : sizeText(entry.size));
}

/**
 * The panel's details, in the design's order: what the listing has (size, dates, location) and
 * what the Shell properties add (dimensions, pages, title, author, the file's own Tags). Rows
 * with nothing to say are left out.
 */
export function metadataRows(
  entry: PreviewEntry,
  shell: PreviewProperties | undefined,
  dateFormat: string,
): MetadataRow[] {
  const rows: MetadataRow[] = [];
  const add = (label: string, value: string | undefined) => {
    if (value !== undefined && value !== "") {
      rows.push({ label, value });
    }
  };
  if (!entry.folder) {
    add(t.size, t.sizeWithBytes(sizeText(entry.size), entry.size));
  }
  if (shell?.width != null && shell.height != null) {
    add(t.dimensions, t.pixels(shell.width, shell.height));
  }
  if (shell?.pages != null) {
    add(t.pages, t.pageCount(shell.pages));
  }
  add(t.title, shell?.title ?? undefined);
  add(t.author, t.list(shell?.authors ?? []));
  add(t.created, dateText(entry.created, dateFormat));
  add(t.modified, dateText(entry.modified, dateFormat));
  add(t.location, entry.location);
  add(t.tags, t.list(shell?.tags ?? []));
  return rows;
}
