// biome-ignore-all lint/a11y/useSemanticElements: a virtualized ARIA listbox; items are absolutely positioned divs, which option elements can't be.
// biome-ignore-all lint/a11y/useFocusableInteractive: the listbox holds the keyboard focus and marks the focused item, as the WAI-ARIA listbox pattern does.
import { memo } from "react";
import { Attribute } from "../../stores/entries";
import { RenameField } from "../rename/RenameField";
import { nameText } from "./format";
import { cutClass, dimClass, FOCUS_RING, fillClass } from "./look";

/** What the List and Grid views draw for an entry. */
export interface ItemProps {
  id: number;
  /** The list's prefix for item element ids, which `aria-activedescendant` points at. */
  idPrefix: string;
  /** Position among the rows, from 0, and how many there are. */
  index: number;
  count: number;
  /** The item's box, in CSS px from the first item's top left (`boxOf`). */
  left: number;
  top: number;
  width: number;
  name: string;
  attributes: number;
  /** `icon://` URL; none while the entry's own icon needs a listing id that hasn't come yet. */
  icon: string | undefined;
  showExtensions: boolean;
  selected: boolean;
  /** Draws the keyboard focus ring while the list has keyboard focus. */
  focused: boolean;
  /** Selected items are accent-tinted in the active pane, gray in the other one. */
  activePane: boolean;
  /** The name shows as the inline rename field (F2). */
  editing: boolean;
  /** Jerry cut it (Ctrl+X) and the clipboard still holds it: drawn half-transparent. */
  cut: boolean;
}

/**
 * One item of the List view: the density's row height, a 16 px icon and the name, in a column
 * of the list. Memoized: it repaints only when its own entry or state changes. As in Details,
 * the icon and the name are the item itself (`data-item`); the rest of its place in the column
 * is where a marquee can start.
 */
export const ListItem = memo(function ListItem(props: ItemProps) {
  const { id, idPrefix, index, count, left, top, width, name, attributes, icon } = props;
  const { showExtensions, selected, focused, activePane, editing, cut } = props;
  const folder = (attributes & Attribute.directory) !== 0;
  const look = `${cutClass(cut, editing)} ${dimClass(attributes)}`;
  return (
    <div
      id={`${idPrefix}${id}`}
      role="option"
      aria-selected={selected}
      aria-setsize={count}
      aria-posinset={index + 1}
      data-id={id}
      // The rename hint can reach over the items below.
      className={`absolute top-0 left-0 flex h-row items-center gap-2 rounded-ctrl px-2 ${fillClass(selected, activePane)} ${focused ? FOCUS_RING : ""} ${editing ? "z-1" : "overflow-hidden"}`}
      style={{ transform: `translate(${left}px, ${top}px)`, width }}
    >
      {icon ? (
        <img src={icon} alt="" draggable={false} data-item className={`size-4 shrink-0 ${look}`} />
      ) : (
        <span data-item className="size-4 shrink-0" />
      )}
      {editing ? (
        <RenameField folder={folder} />
      ) : (
        <span data-item data-name elementtiming="row" className={`truncate ${look}`}>
          {nameText(name, folder, showExtensions)}
        </span>
      )}
    </div>
  );
});
