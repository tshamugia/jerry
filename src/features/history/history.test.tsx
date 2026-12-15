import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, test } from "vitest";
import { useCommandKeys } from "../../commands/dispatch";
import type { HistoryLabel, HistoryState, Undone, UndoResult, UndoSkip } from "../../ipc";
import { batchMessage, doneMessage, fakeListings, orderMessage } from "../../ipc/listing.testing";
import { resetTabs } from "../../stores/tabs";
import { paneFolder, paneTabs } from "../../stores/tabs.testing";
import { useToasts } from "../../stores/toasts";
import { useWindow } from "../../stores/window";
import { Toasts } from "../../ui/Toasts";
import { PaneList } from "../file-list/PaneList";
import { HistoryDialog } from "./HistoryDialog";
import { syncHistory, undoneToast, useHistory, useHistoryDialog } from "./history";

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 600,
  });
});

let stop = () => {};
beforeEach(() => {
  paneTabs();
});
afterEach(() => {
  stop();
  resetTabs();
  useWindow.setState({ activePane: "left" });
  useHistory.setState({ generation: -1, undo: null, redo: null });
  useHistoryDialog.setState({ dialog: undefined });
  useToasts.setState({ toasts: [] });
});

const label = (id: number): HistoryLabel => ({ id, kind: "move", files: 5, folders: 0 });

function undone(overrides: Partial<Undone> = {}): Undone {
  return {
    id: 1,
    redo: false,
    kind: "move",
    files: 5,
    folders: 0,
    skipped: 0,
    skips: [],
    noRecycleBin: 0,
    ...overrides,
  };
}

const changed: UndoSkip = {
  path: String.raw`D:\Archive\ნახაზი.dwg`,
  reason: { kind: "changed" },
};
const inUse: UndoSkip = {
  path: String.raw`D:\Archive\plan.dwg`,
  reason: {
    kind: "failed",
    error: {
      code: "InUse",
      params: { app: "AutoCAD" },
      path: String.raw`D:\Archive\plan.dwg`,
    },
  },
};
const noBin: UndoSkip = {
  path: String.raw`\\NAS\Work\ნახაზი.dwg`,
  reason: { kind: "noRecycleBin" },
};

describe("the toast", () => {
  test("names the operation and what it was done to", () => {
    const title = (overrides: Partial<Undone>) => undoneToast(undone(overrides))?.title;
    expect(undoneToast(undone())).toEqual({ tone: "success", title: "Undone: move of 5 files" });
    expect(title({ files: 1204, folders: 3, redo: true })).toBe("Redone: move of 1,204 files");
    expect(title({ kind: "copy", files: 0, folders: 1 })).toBe("Undone: copy of 1 folder");
    expect(title({ kind: "rename", files: 1 })).toBe("Undone: rename of 1 file");
    expect(title({ kind: "delete", files: 2, folders: 1 })).toBe("Undone: deletion of 3 items");
    expect(title({ kind: "newFolder", files: 0, folders: 1 })).toBe("Undone: new folder");
    expect(title({ kind: "newFile", files: 1 })).toBe("Undone: new file");
    expect(title({ kind: "newShortcut", files: 1 })).toBe("Undone: new shortcut");
    expect(title({ kind: "newShortcut", files: 3 })).toBe("Undone: 3 new shortcuts");
    expect(title({ kind: "attributes", files: 2 })).toBe("Undone: attribute change of 2 files");
  });

  test("says what stayed as it was, and why", () => {
    const one = undoneToast(undone({ files: 4, skipped: 1, skips: [changed] }));
    expect(one).toMatchObject({
      tone: "success",
      title: "Undone: move of 4 files",
      detail: "ნახაზი.dwg: It has changed since.",
      action: { label: "Details" },
    });
    expect(undoneToast(undone({ skipped: 1, skips: [inUse] }))?.detail).toBe(
      "“plan.dwg” is open in AutoCAD. Close it there and try again.",
    );
    expect(undoneToast(undone({ files: 0, skipped: 2, skips: [changed, inUse] }))).toMatchObject({
      tone: "error",
      title: "Couldn't undo the move",
      detail: "2 items were left as they are",
    });
  });

  test("leaves what has no Recycle Bin to the question", () => {
    const skips = [noBin];
    expect(undoneToast(undone({ files: 0, skipped: 1, noRecycleBin: 1, skips }))).toBeUndefined();
    expect(undoneToast(undone({ files: 2, skipped: 1, noRecycleBin: 1, skips }))).toEqual({
      tone: "success",
      title: "Undone: move of 2 files",
    });
  });
});

interface Call {
  cmd: string;
  id: number | null;
  forGood: boolean;
}

/** The left pane's list over a core with `state`, which answers Undo and Redo with `answer`. */
async function shown(
  state: Partial<HistoryState>,
  answer: (call: Call) => UndoResult | Promise<UndoResult>,
) {
  const { calls } = fakeListings({
    messages: () => [
      batchMessage(0, [{ name: "ნახაზი.dwg", size: 10 }]),
      orderMessage([0]),
      doneMessage(1, 1, 1),
    ],
    other: (cmd, args) => {
      switch (cmd) {
        case "history_state":
          return { generation: 1, undo: null, redo: null, ...state };
        case "undo":
        case "redo":
          return answer({ cmd, id: args.id as number | null, forGood: args.forGood as boolean });
        default:
          return null;
      }
    },
    events: true,
  });
  stop = syncHistory();
  render(<Window />);
  const folder = paneFolder("left");
  await act(() => folder.open({ kind: "path", path: String.raw`C:\Work` }));
  await waitFor(() => expect(folder.store.getState().status).toBe("ready"));
  await waitFor(() => expect(useHistory.getState().generation).toBe(1));
  const sent = () =>
    calls
      .filter(({ cmd }) => cmd === "undo" || cmd === "redo" || cmd === "history_leave")
      .map(({ cmd, args }) => ({ cmd, ...args }));
  return { sent };
}

function Window() {
  useCommandKeys();
  return (
    <>
      <PaneList pane="left" />
      <HistoryDialog />
      <Toasts />
    </>
  );
}

const press = (code: string) =>
  fireEvent.keyDown(screen.getByRole("grid", { name: "Left pane files" }), {
    code,
    ctrlKey: true,
  });

const done = (overrides: Partial<Undone> = {}): UndoResult => ({
  kind: "done",
  undone: undone(overrides),
});

test("Ctrl+Z takes back the last operation and Ctrl+Y does it again", async () => {
  const { sent } = await shown({ undo: label(1), redo: label(2) }, ({ cmd }) =>
    done({ redo: cmd === "redo" }),
  );
  press("KeyZ");
  await screen.findByText("Undone: move of 5 files");
  press("KeyY");
  await screen.findByText("Redone: move of 5 files");
  expect(sent()).toEqual([
    { cmd: "undo", id: null, forGood: false },
    { cmd: "redo", id: null, forGood: false },
  ]);
});

test("with nothing to take back the keys do nothing", async () => {
  const { sent } = await shown({}, () => ({ kind: "nothing" }));
  press("KeyZ");
  press("KeyY");
  expect(sent()).toEqual([]);

  await act(() => emit("history:changed", { generation: 2, undo: label(1), redo: null }));
  await act(() => emit("history:changed", { generation: 1, undo: null, redo: null }));
  press("KeyZ");
  await waitFor(() => expect(sent()).toHaveLength(1));
});

test("a key held down runs one at a time, and stops with it", async () => {
  let finish = () => {};
  const { sent } = await shown(
    { undo: label(1) },
    () =>
      new Promise((resolve) => {
        finish = () => resolve(done());
      }),
  );
  for (let n = 0; n < 5; n++) {
    press("KeyZ");
  }
  await waitFor(() => expect(sent()).toHaveLength(1));
  await act(async () => finish());
  await waitFor(() => expect(sent()).toHaveLength(2));
  await act(async () => finish());
  await waitFor(() => expect(useToasts.getState().toasts).toHaveLength(2));
  expect(sent()).toHaveLength(2);
});

test("Details lists what stayed, and Try again takes the operation once more", async () => {
  const { sent } = await shown({ undo: label(7) }, () =>
    done({ id: 7, files: 3, skipped: 2, skips: [changed, inUse] }),
  );
  press("KeyZ");
  fireEvent.click(await screen.findByRole("button", { name: "Details" }));
  const dialog = await screen.findByRole("dialog", { name: "Not everything was undone" });
  expect(dialog).toHaveTextContent("2 items were left as they are.");
  expect(dialog).toHaveTextContent("ნახაზი.dwg It has changed since.");
  expect(dialog).toHaveTextContent("“plan.dwg” is open in AutoCAD.");

  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(sent()).toHaveLength(2));
  expect(sent()[1]).toEqual({ cmd: "undo", id: 7, forGood: false });
});

test("there is no Try again for what will stay", async () => {
  await shown({ undo: label(1) }, () => done({ files: 0, skipped: 1, skips: [changed] }));
  press("KeyZ");
  fireEvent.click(await screen.findByRole("button", { name: "Details" }));
  await screen.findByRole("dialog");
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
});

const noBinHere = { id: 4, kind: "copy", files: 0, skipped: 1, noRecycleBin: 1 } as const;

test("copies with no Recycle Bin are deleted only when the user says so", async () => {
  const { sent } = await shown({ undo: label(4) }, ({ forGood }) =>
    forGood ? done({ id: 4, kind: "copy", files: 1 }) : done({ ...noBinHere, skips: [noBin] }),
  );
  press("KeyZ");
  await screen.findByText("“ნახაზი.dwg” can't go to the Recycle Bin. Delete it permanently?");
  expect(useToasts.getState().toasts).toEqual([]);
  // Enter right after Ctrl+Z keeps them.
  expect(screen.getByRole("button", { name: "Keep it" })).toHaveFocus();
  fireEvent.click(screen.getByRole("button", { name: "Delete permanently" }));
  await screen.findByText("Undone: copy of 1 file");
  expect(sent()).toEqual([
    { cmd: "undo", id: null, forGood: false },
    { cmd: "undo", id: 4, forGood: true },
  ]);
});

test("kept copies don't hold up the operations before them", async () => {
  const { sent } = await shown({ undo: label(4) }, () => done({ ...noBinHere, skips: [noBin] }));
  press("KeyZ");
  fireEvent.click(await screen.findByRole("button", { name: "Keep it" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent()).toEqual([
    { cmd: "undo", id: null, forGood: false },
    { cmd: "history_leave", id: 4, redo: false },
  ]);
});

test("one that went through the transfer queue is told once it is done", async () => {
  const answers: UndoResult[] = [{ kind: "queued" }, { kind: "busy" }];
  await shown({ undo: label(1) }, () => answers.shift() ?? { kind: "nothing" });
  press("KeyZ");
  press("KeyZ");
  await screen.findByText("Still undoing the last step");
  expect(useToasts.getState().toasts).toHaveLength(1);
  await act(() => emit("history:undone", undone({ files: 214 })));
  await screen.findByText("Undone: move of 214 files");
});
