import type { CommandId } from "../../commands/registry";
import type { View } from "../../ipc";
import { focusedTab } from "../navigation/commands";

/** The views in the order the toolbar's switch and the menus show them (Ctrl+Shift+1/2/3). */
export const VIEWS = ["details", "list", "grid"] as const satisfies readonly View[];

/** Each view's command: its title, shortcut and handler come from the registry. */
export const VIEW_COMMANDS = {
  details: "detailsView",
  list: "listView",
  grid: "gridView",
} as const satisfies Record<View, CommandId>;

/** Ctrl+Shift+1/2/3: the active pane's tab shows its folder as `view`. */
export function showView(view: View): () => void {
  return () => focusedTab()?.folder.setView(view);
}
