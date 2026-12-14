import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, test } from "vitest";
import { useCommandKeys } from "../../commands/dispatch";
import type { JerryError } from "../../ipc";
import {
  batchMessage,
  type Call,
  diffMessage,
  doneMessage,
  fakeListings,
  orderMessage,
  type TestEntry,
} from "../../ipc/listing.testing";
import { useSettings } from "../../stores/settings";
import { defaultSettings } from "../../stores/settings.testing";
import { resetTabs } from "../../stores/tabs";
import { paneFolder, paneTabs } from "../../stores/tabs.testing";
import { useToasts } from "../../stores/toasts";
import { useWindow } from "../../stores/window";
import { PaneList } from "../file-list/PaneList";
import { cancelRename } from "../rename/rename";
import { ClipboardDialog } from "./ClipboardDialog";
import { pasteEntries, syncClipboard, useClipboard } from "./clipboard";

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 600,
  });
});
beforeEach(() => {
  paneTabs();
});
afterEach(() => {
  cancelRename();
  useToasts.setState({ toasts: [] });
  resetTabs();
  useSettings.setState({ settings: undefined });
  useWindow.setState({ activePane: "left" });
  useClipboard.setState({ cut: false, version: 0, failed: undefined });
});

function Window() {
  useCommandKeys();
  return (
    <>
      <PaneList pane="left" />
      <ClipboardDialog />
    </>
  );
}

/**
 * The left pane shows ნახაზი.dwg (0), b.txt (2) and c.txt (3); desktop.ini (1) is hidden. The fake
 * core answers the clipboard commands with `answer`, null by default. `more` follows them.
 */
async function shown(
  answer: (cmd: string, args: Record<string, unknown>) => unknown = () => null,
  more: TestEntry[] = [],
) {
  useSettings.setState({ settings: defaultSettings });
  const { calls, send } = fakeListings({
    messages: () => [
      batchMessage(0, [
        { name: "ნახაზი.dwg", size: 10 },
        { name: "desktop.ini", attributes: 0x2 | 0x4 },
        { name: "b.txt" },
        { name: "c.txt" },
        ...more,
      ]),
      orderMessage([0, 1, 2, 3, ...more.map((_, at) => at + 4)]),
      doneMessage(4 + more.length, 1, 1),
    ],
    other: answer,
  });
  render(<Window />);
  const folder = paneFolder("left");
  await act(() => folder.open({ kind: "path", path: String.raw`C:\Work` }));
  await waitFor(() => expect(folder.store.getState().status).toBe("ready"));
  return { folder, calls, send };
}

const press = (code: string, init: { ctrlKey?: boolean; shiftKey?: boolean; altKey?: boolean }) =>
  fireEvent.keyDown(screen.getByRole("grid", { name: "Left pane files" }), { code, ...init });

const sent = (calls: Call[], cmd: string) =>
  calls.filter((call) => call.cmd === cmd).map((call) => call.args);

const row = (name: string) => {
  const cell = screen.getByText(name);
  const found = cell.closest('[role="row"]');
  if (!(found instanceof HTMLElement)) throw new Error(`no row for ${name}`);
  return found;
};

test("Ctrl+C and Ctrl+X put the shown selected rows on the clipboard, in display order", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([3, 1, 0]), anchor: 0, focused: 3 });

  press("KeyC", { ctrlKey: true });
  press("KeyX", { ctrlKey: true });

  await waitFor(() =>
    expect(sent(calls, "clipboard_copy")).toEqual([
      { listing: 1, entries: [0, 3], cut: false },
      { listing: 1, entries: [0, 3], cut: true },
    ]),
  );
});

test("without a selection they act on the focused row, and with nothing chosen not at all", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set(), anchor: 2, focused: 2 });
  press("KeyC", { ctrlKey: true });
  await waitFor(() =>
    expect(sent(calls, "clipboard_copy")).toEqual([{ listing: 1, entries: [2], cut: false }]),
  );

  folder.setSelection({ selected: new Set(), anchor: undefined, focused: undefined });
  press("KeyX", { ctrlKey: true });
  press("KeyC", { ctrlKey: true, shiftKey: true });
  await act(async () => {});
  expect(sent(calls, "clipboard_copy")).toHaveLength(1);
  expect(sent(calls, "clipboard_copy_text")).toEqual([]);
});

test("Ctrl+V pastes into the pane's folder, whatever is selected", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([2]), anchor: 2, focused: 2 });

  press("KeyV", { ctrlKey: true });

  await waitFor(() => expect(sent(calls, "clipboard_paste")).toEqual([{ listing: 1, into: null }]));
});

test("without files Ctrl+V saves the clipboard's image or text as a file and opens its name", async () => {
  const { folder, calls, send } = await shown((cmd) =>
    cmd === "paste_as_file" ? "Pasted image.png" : null,
  );
  press("KeyV", { ctrlKey: true });

  await waitFor(() =>
    expect(sent(calls, "paste_as_file")).toEqual([
      {
        listing: 1,
        into: null,
        names: { image: "Pasted image.png", text: "Pasted text.txt" },
      },
    ]),
  );
  act(() => {
    send(diffMessage([4], [], [{ name: "Pasted image.png" }]));
    send(orderMessage([0, 1, 2, 3, 4]));
  });
  const field = await screen.findByRole<HTMLInputElement>("textbox", { name: "Name" });
  expect(field.value).toBe("Pasted image.png");
  expect([field.selectionStart, field.selectionEnd]).toEqual([0, "Pasted image".length]);
  expect(folder.store.getState().selected).toEqual(new Set([4]));
});

test("files on the clipboard are pasted, never saved as a new file", async () => {
  const { calls } = await shown((cmd) => (cmd === "clipboard_paste" ? 7 : null));
  press("KeyV", { ctrlKey: true });
  await waitFor(() => expect(sent(calls, "clipboard_paste")).toHaveLength(1));
  await act(async () => {});
  expect(sent(calls, "paste_as_file")).toEqual([]);
});

test("a file made in a subfolder is told in a toast; one that can't be made says why", async () => {
  let denied = true;
  const { calls } = await shown(
    (cmd) => {
      if (cmd !== "paste_as_file") return null;
      if (!denied) return "Pasted text (2).txt";
      denied = false;
      return Promise.reject({ code: "AccessDenied", path: String.raw`C:\Work\არქივი` });
    },
    [{ name: "არქივი", attributes: 0x10 }],
  );

  await act(() => pasteEntries(4));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByText("Couldn't paste")).toBeTruthy();
  fireEvent.click(within(dialog).getByRole("button", { name: "Retry" }));

  await waitFor(() =>
    expect(useToasts.getState().toasts).toMatchObject([
      { tone: "success", title: "Created “Pasted text (2).txt”", detail: "in არქივი" },
    ]),
  );
  expect(sent(calls, "paste_as_file").map((args) => args.into)).toEqual([4, 4]);
});

test("Ctrl+Shift+C copies the paths and Ctrl+Alt+C the names", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([0, 2]), anchor: 0, focused: 2 });

  press("KeyC", { ctrlKey: true, shiftKey: true });
  press("KeyC", { ctrlKey: true, altKey: true });

  await waitFor(() =>
    expect(sent(calls, "clipboard_copy_text")).toEqual([
      { listing: 1, entries: [0, 2], text: "path" },
      { listing: 1, entries: [0, 2], text: "name" },
    ]),
  );
});

test("a failed copy says why; Retry runs it again", async () => {
  const gone: JerryError = { code: "NotFound", path: String.raw`C:\Work\b.txt` } as JerryError;
  let fail = true;
  const { folder, calls } = await shown((cmd) => {
    if (cmd === "clipboard_copy" && fail) {
      fail = false;
      return Promise.reject(gone);
    }
    return null;
  });
  folder.setSelection({ selected: new Set([2]), anchor: 2, focused: 2 });

  press("KeyC", { ctrlKey: true });

  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByText("Couldn't copy")).toBeTruthy();
  fireEvent.click(within(dialog).getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(sent(calls, "clipboard_copy")).toHaveLength(2));
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Jerry's cut shows dimmed until the clipboard holds something else", async () => {
  await shown((cmd) => (cmd === "clipboard_cut_entries" ? [2] : null));
  expect(row("b.txt").innerHTML).not.toContain("opacity-50");

  act(() => useClipboard.setState({ cut: true, version: 1 }));
  await waitFor(() => expect(row("b.txt").innerHTML).toContain("opacity-50"));
  expect(row("c.txt").innerHTML).not.toContain("opacity-50");

  act(() => useClipboard.setState({ cut: false, version: 2 }));
  await waitFor(() => expect(row("b.txt").innerHTML).not.toContain("opacity-50"));
});

test("clipboard:changed reaches the store", async () => {
  mockIPC(() => null, { shouldMockEvents: true });
  const stop = syncClipboard();
  try {
    await waitFor(async () => {
      await emit("clipboard:changed", { cut: true });
      expect(useClipboard.getState().cut).toBe(true);
    });
    const { version } = useClipboard.getState();
    await emit("clipboard:changed", { cut: false });
    expect(useClipboard.getState()).toMatchObject({ cut: false, version: version + 1 });
  } finally {
    stop();
  }
});
