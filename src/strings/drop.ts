/** Dropping files on Jerry (#59): the text by the cursor, the right button's menu. English (PRD). */

import type { DropTexts } from "../ipc";

const integer = new Intl.NumberFormat("en-US");

export const dropStrings = {
  /**
   * What Windows says by the cursor for each action; it puts the folder's name for `%1`. One file
   * goes without a count, as in Explorer: "Move to Drawings", "Move 5 items to Drawings".
   */
  texts: (items: number): DropTexts => {
    const what = items === 1 ? "" : `${integer.format(items)} items `;
    return {
      copy: `Copy ${what}to %1`,
      move: `Move ${what}to %1`,
      link:
        items === 1 ? "Create shortcut in %1" : `Create ${integer.format(items)} shortcuts in %1`,
    };
  },
  /** Asked after a drop with the right button. */
  menu: {
    label: "Drop",
    copy: "Copy here",
    move: "Move here",
    cancel: "Cancel",
  },
  failed: "Couldn't drop the files",
} as const;
