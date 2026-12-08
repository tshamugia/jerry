// biome-ignore-all lint/a11y/useSemanticElements: a virtualized ARIA listbox; cells are absolutely positioned divs, which option elements can't be.
// biome-ignore-all lint/a11y/useFocusableInteractive: the listbox holds the keyboard focus and marks the focused cell, as the WAI-ARIA listbox pattern does.
import { memo } from "react";
import { Attribute } from "../../stores/entries";
import { Thumbnail } from "../../ui/Thumbnail";
import { RenameField } from "../rename/RenameField";
import { nameText } from "./format";
import type { ItemProps } from "./ListItem";
import { cutClass, dimClass, FOCUS_RING, fillClass } from "./look";

/**
 * One cell of the Grid view (design «Grid view»): a 92×70 area with the file's thumbnail, or its
 * large type icon where it has none (folders, types Windows makes no thumbnail of), over up to
 * two lines of its name, centered. The whole cell is the item (`data-item`), as in Explorer's
 * icon views: a marquee starts in the gaps between cells. Memoized: it repaints only when its own
 * entry or state changes.
 */
export const GridItem = memo(function GridItem(
  props: ItemProps & {
    /** The cell's height (the design's 124 px). */
    height: number;
    /** `thumb://` URL; none for a folder. */
    thumb: string | undefined;
  },
) {
  const { id, idPrefix, index, count, left, top, width, height, name, attributes } = props;
  const { icon, thumb, showExtensions, selected, focused, activePane, editing, cut } = props;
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
      data-item
      // The rename hint can reach over the cells below.
      className={`absolute top-0 left-0 flex flex-col items-center gap-1.5 rounded-ctrl p-1.5 ${fillClass(selected, activePane)} ${focused ? FOCUS_RING : ""} ${editing ? "z-1" : ""}`}
      style={{ transform: `translate(${left}px, ${top}px)`, width, height }}
    >
      {icon ? (
        <Thumbnail
          src={thumb}
          icon={icon}
          className={`h-grid-thumb w-grid-thumb shrink-0 ${look}`}
          iconClassName="size-grid-icon"
        />
      ) : (
        <span className="h-grid-thumb w-grid-thumb shrink-0" />
      )}
      {editing ? (
        <span className="flex w-full">
          <RenameField folder={folder} />
        </span>
      ) : (
        <span
          data-name
          elementtiming="row"
          className={`line-clamp-2 w-full text-center text-small leading-4 wrap-break-word ${look}`}
        >
          {nameText(name, folder, showExtensions)}
        </span>
      )}
    </div>
  );
});
