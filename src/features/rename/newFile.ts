import { commands, type JerryError } from "../../ipc";
import type { Folder } from "../../stores/folder";
import { strings } from "../../strings";
import { selectionOf, shownRows } from "../selection/commands";
import { clickRow, indexOf, NO_MODIFIERS } from "../selection/model";
import { checkName, foldName, type NameProblem } from "./name";
import { takenNames, whenCreated } from "./rename";

/** A new file (PRD «შექმნა», #55): its name from what `NewFileDialog` has, and making it. */

/** The types offered by name; any other is typed as the name's extension. */
export const FILE_TYPES = ["txt", "md", "docx", "xlsx"] as const;
export type FileType = (typeof FILE_TYPES)[number];

/**
 * The extension typed at the end of `text`, if any: Latin letters and digits with a letter among
 * them, so "plan v1.2" and "შეხვედრა 12.დეკ" have none.
 */
export function typedExtension(text: string): string | undefined {
  return /\.([a-z0-9_+~-]*[a-z][a-z0-9_+~-]*)$/i.exec(text.trim())?.[1];
}

/** The type that `text` and the picked `type` make: none of the offered for another extension. */
export function typeOf(text: string, type: FileType): FileType | undefined {
  const typed = typedExtension(text)?.toLowerCase();
  return typed === undefined ? type : FILE_TYPES.find((each) => each === typed);
}

/**
 * The new file's name: `text` with the extension typed in it, or else with the picked type's. A dot
 * at its end asks for no extension at all, as in Windows' Save as.
 */
export function newFileName(text: string, type: FileType): string {
  const name = text.trim();
  if (name === "" || typedExtension(name) !== undefined) {
    return name;
  }
  return name.endsWith(".") ? name.replace(/\.+$/, "") : `${name}.${type}`;
}

/** The first of "New file", "New file (2)"… that is free in `folder` whatever type is picked. */
export function suggestedName(folder: Folder): string {
  const taken = takenNames(folder);
  const free = (stem: string) =>
    FILE_TYPES.every((type) => !taken.has(foldName(newFileName(stem, type))));
  let stem: string = strings.rename.newFile.name;
  for (let number = 2; !free(stem); number++) {
    stem = `${strings.rename.newFile.name} (${number})`;
  }
  return stem;
}

/** Why a new file in `folder` can't be named `name`, if it can't. */
export function newFileProblem(folder: Folder, name: string): NameProblem | undefined {
  return (
    checkName(name) ??
    (takenNames(folder).has(foldName(name)) ? { kind: "taken", name } : undefined)
  );
}

/**
 * Makes the file `name` in the folder `listing` shows; once the list has it, it is the only
 * selected row. Returns why it couldn't.
 */
export async function createFile(
  folder: Folder,
  listing: number,
  name: string,
): Promise<JerryError | undefined> {
  const from = folder.store.getState().entries.count;
  const result = await commands.createFile(listing, name);
  if (result.status === "error") {
    return result.error;
  }
  whenCreated(folder, listing, from, result.data, (id) => {
    const rows = shownRows(folder);
    const at = indexOf(rows, id);
    if (at !== undefined) {
      folder.setSelection(clickRow(selectionOf(folder.store.getState()), rows, at, NO_MODIFIERS));
      folder.reveal(id);
    }
  });
  return undefined;
}
