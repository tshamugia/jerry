import { Attribute } from "../../stores/entries";

/**
 * How a row looks in every view (design «States»): Details' rows, List's and Grid's items. Rows
 * stay plain markup with these classes, so the views draw selection, focus and hover alike.
 */

/** Selected: accent-tinted in the active pane, gray in the other one; otherwise the hover fill. */
export function fillClass(selected: boolean, activePane: boolean): string {
  return selected ? (activePane ? "bg-sel" : "bg-sel-inactive") : "hover:bg-hover";
}

/** The keyboard focus ring, drawn while the list has keyboard focus. */
export const FOCUS_RING =
  "group-focus-visible:-outline-offset-2 group-focus-visible:outline-2 group-focus-visible:outline-focus";

/** Hidden and system entries show only with "Show hidden" on, dimmed. */
export function dimClass(attributes: number): string {
  return (attributes & (Attribute.hidden | Attribute.system)) !== 0 ? "opacity-60" : "";
}

/** Jerry cut it (Ctrl+X) and the clipboard still holds it: half-transparent, unless renamed. */
export function cutClass(cut: boolean, editing: boolean): string {
  return cut && !editing ? "opacity-50" : "";
}
