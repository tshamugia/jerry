import { type FormEvent, useId, useMemo, useState } from "react";
import type { JerryError } from "../../ipc";
import { closeOverlay, useOverlay } from "../../stores/overlay";
import { errorText, strings } from "../../strings";
import { Dialog } from "../../ui/Dialog";
import { DialogButton, DialogButtons } from "../../ui/DialogButton";
import { activeFolder } from "../selection/commands";
import { problemText } from "./name";
import {
  createFile,
  FILE_TYPES,
  type FileType,
  newFileName,
  newFileProblem,
  suggestedName,
  typedExtension,
  typeOf,
} from "./newFile";

const t = strings.rename.newFile;

/** The type picked last in this window, offered the next time. */
let lastType: FileType = "txt";

/**
 * New file (Ctrl+Alt+N): the name field has the focus with a free name in it, and the types are
 * under it. An extension typed in the name goes before the picked type, so any type can be made;
 * the line under them says what Enter makes, or why it can't.
 */
export function NewFileDialog() {
  const open = useOverlay((state) => state.overlay === "newFile");
  return (
    <Dialog open={open} onClose={closeOverlay} title={t.title} closeHint={t.close}>
      {open && <NewFileForm />}
    </Dialog>
  );
}

function NewFileForm() {
  // The active pane and its folder can't change while the dialog is open.
  const { folder, listing } = useMemo(() => {
    const folder = activeFolder();
    return { folder, listing: folder?.store.getState().listing };
  }, []);
  const [text, setText] = useState(() => (folder ? suggestedName(folder) : t.name));
  const [type, setType] = useState(lastType);
  const [error, setError] = useState<JerryError>();
  const [saving, setSaving] = useState(false);
  const id = useId();

  const name = newFileName(text, type);
  const problem = folder && newFileProblem(folder, name);
  const shown = typeOf(text, type);

  const pick = (picked: FileType) => {
    const typed = typedExtension(text);
    if (typed !== undefined) {
      setText(text.trim().slice(0, -typed.length - 1));
    }
    setType(picked);
    setError(undefined);
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!folder || listing === undefined || problem || saving) {
      return;
    }
    setSaving(true);
    const failed = await createFile(folder, listing, name);
    if (failed) {
      setSaving(false);
      setError(failed);
      return;
    }
    lastType = shown ?? type;
    // Esc may have closed it while the file was being made.
    if (useOverlay.getState().overlay === "newFile") {
      closeOverlay();
    }
  };

  return (
    <form onSubmit={(event) => void submit(event)} className="flex flex-col">
      <input
        type="text"
        value={text}
        onChange={(event) => {
          setText(event.target.value);
          setError(undefined);
        }}
        onFocus={(event) => event.currentTarget.select()}
        aria-label={t.field}
        aria-invalid={problem !== undefined || error !== undefined}
        aria-describedby={`${id}-status`}
        readOnly={saving}
        spellCheck={false}
        autoComplete="off"
        className="h-13 shrink-0 border-stroke border-b bg-transparent px-4 text-fg text-input outline-none"
      />
      <div className="flex flex-col gap-2.5 px-4 py-3">
        <div
          role="radiogroup"
          aria-label={t.types.label}
          // Picking with the mouse keeps the field's focus.
          onMouseDown={(event) => event.preventDefault()}
          className="flex flex-wrap gap-x-5 gap-y-2"
        >
          {FILE_TYPES.map((each) => (
            <label key={each} className="flex items-center gap-2">
              <input
                type="radio"
                name={id}
                checked={each === shown}
                onChange={() => pick(each)}
                className="accent-accent"
              />
              {t.types[each]}
            </label>
          ))}
        </div>
        <p className="text-fg-3 text-small">{t.anyType}</p>
        <output
          id={`${id}-status`}
          aria-live="polite"
          className={`break-words text-small ${problem || error ? "text-red" : "text-fg-2"}`}
        >
          {error
            ? `${errorText(error)} ${t.tryAgain}`
            : problem
              ? problemText(problem)
              : t.creates(name)}
        </output>
      </div>
      <DialogButtons>
        <DialogButton type="submit" primary disabled={problem !== undefined || saving}>
          {t.create}
        </DialogButton>
        <DialogButton onClick={closeOverlay}>{t.cancel}</DialogButton>
      </DialogButtons>
    </form>
  );
}
