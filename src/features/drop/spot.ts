import type { DropPlace } from "../../ipc";
import { activeTab } from "../../stores/tabs";
import type { PaneSide } from "../../stores/window";

/** Somewhere files can be dropped: a folder, by what the core finds it with. */
export interface DropSpot {
  place: DropPlace;
  /** The folder's name, for the text by the cursor. */
  name: string;
  /** What lights up while a drop there would do something. */
  element: Element;
}

const ATTRIBUTE = "data-drop";

/**
 * The props that make an element a place to drop files on: a tab, a breadcrumb segment, a sidebar
 * item. The lists need none: `spotAt` asks their rows.
 */
export function dropOn(place: DropPlace, name: string): { [ATTRIBUTE]: string } {
  return { [ATTRIBUTE]: JSON.stringify({ place, name }) };
}

/**
 * What is at a point of the page (CSS px) that files can be dropped on. In a list that is the
 * folder under the cursor, or else (a file, the empty space, the column header) the folder the
 * list shows; search results have none of their own.
 */
export function spotAt(x: number, y: number): DropSpot | undefined {
  const hit = document.elementFromPoint(x, y);
  const element = hit?.closest(`[${ATTRIBUTE}], [data-file-list]`);
  if (!hit || !element) {
    return undefined;
  }
  const own = element.getAttribute(ATTRIBUTE);
  return own === null
    ? listSpot(element, hit)
    : { ...(JSON.parse(own) as Pick<DropSpot, "place" | "name">), element };
}

function listSpot(list: Element, hit: Element): DropSpot | undefined {
  const tab = activeTab(list.getAttribute("data-file-list") as PaneSide);
  const state = tab?.folder.store.getState();
  if (!tab || state?.listing === undefined) {
    return undefined;
  }
  const { listing, entries } = state;
  const row = hit.closest("[data-id]");
  const entry = Number(row?.getAttribute("data-id") ?? Number.NaN);
  if (row && entries.isFolder(entry)) {
    const name = entries.names[entry] ?? "";
    return { place: { kind: "entry", listing, entry }, name, element: row };
  }
  if (state.search || state.status === "failed") {
    return undefined;
  }
  return { place: { kind: "listing", listing }, name: tab.current()?.name ?? "", element: list };
}
