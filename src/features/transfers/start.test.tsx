import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, test } from "vitest";
import { useCommandKeys } from "../../commands/dispatch";
import type { JerryError } from "../../ipc";
import {
  batchMessage,
  type Call,
  doneMessage,
  fakeListings,
  orderMessage,
} from "../../ipc/listing.testing";
import { useSettings } from "../../stores/settings";
import { defaultSettings } from "../../stores/settings.testing";
import { resetTabs, type Tab } from "../../stores/tabs";
import { paneFolder, paneTabs } from "../../stores/tabs.testing";
import { useWindow } from "../../stores/window";
import { PaneList } from "../file-list/PaneList";
import { useFavorites } from "../sidebar/favorites";
import { StartDialog } from "./StartDialog";
import { useTransferDialog } from "./start";
import { TransferToDialog } from "./TransferToDialog";

let tabs: Record<"left" | "right", Tab>;

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 600,
  });
});
beforeEach(() => {
  tabs = paneTabs();
});
afterEach(() => {
  resetTabs();
  useSettings.setState({ settings: undefined });
  useWindow.setState({ activePane: "left" });
  useTransferDialog.setState({ dialog: undefined });
  useFavorites.setState({ favorites: [], recent: [] });
});

function Window() {
  useCommandKeys();
  return (
    <>
      <PaneList pane="left" />
      <PaneList pane="right" />
      <TransferToDialog />
      <StartDialog />
    </>
  );
}

interface Core {
  system?: boolean;
  /** What `resolve_path` answers for a text: a folder token, a file, or an error. */
  resolve?: (text: string) => number | { file: string } | JerryError;
  enqueued?: () => number | JerryError;
  duplicated?: () => number[] | JerryError;
}

const isError = (value: unknown): value is JerryError =>
  typeof value === "object" && value !== null && "code" in value;

/**
 * The left pane shows C:\Work with ნახაზი.dwg (0), b.txt (1) and c.txt (2); the right one
 * D:\Archive, empty. The fake core answers the transfer commands from `core`.
 */
async function shown(core: Core = {}, settings = {}) {
  useSettings.setState({ settings: { ...defaultSettings, ...settings } });
  const { calls } = fakeListings({
    messages: (target) =>
      target.kind === "path" && target.path === String.raw`D:\Archive`
        ? [orderMessage([]), doneMessage(0, 0, 0)]
        : [
            batchMessage(0, [
              { name: "ნახაზი.dwg", size: 10 },
              { name: "b.txt" },
              { name: "c.txt" },
            ]),
            orderMessage([0, 1, 2]),
            doneMessage(3, 0, 0),
          ],
    opened: (target) =>
      target.kind === "path" && target.path === String.raw`D:\Archive`
        ? {
            path: String.raw`D:\Archive`,
            name: "Archive",
            crumbs: [{ name: "Archive", folder: 102 }],
          }
        : {},
    other: (cmd, args) => {
      switch (cmd) {
        case "delete_check":
          return { system: core.system ?? false };
        case "resolve_path": {
          const answer = core.resolve?.(args.text as string) ?? 300;
          if (isError(answer)) return Promise.reject(answer);
          return typeof answer === "number"
            ? { folder: answer, select: null }
            : { folder: 301, select: answer.file };
        }
        case "transfer_enqueue": {
          const answer = core.enqueued?.() ?? 7;
          return isError(answer) ? Promise.reject(answer) : answer;
        }
        case "transfer_duplicate": {
          const answer = core.duplicated?.() ?? [8];
          return isError(answer) ? Promise.reject(answer) : answer;
        }
        default:
          return null;
      }
    },
  });
  render(<Window />);
  await act(() => tabs.left.open({ kind: "path", path: String.raw`C:\Work` }));
  await act(() => tabs.right.open({ kind: "path", path: String.raw`D:\Archive` }));
  const folder = paneFolder("left");
  await waitFor(() => expect(folder.store.getState().status).toBe("ready"));
  await waitFor(() => expect(paneFolder("right").store.getState().status).toBe("ready"));
  useWindow.setState({ activePane: "left" });
  return { folder, calls };
}

const press = (code: string, init: { shiftKey?: boolean; ctrlKey?: boolean } = {}) =>
  fireEvent.keyDown(screen.getByRole("grid", { name: "Left pane files" }), { code, ...init });

const sent = (calls: Call[], cmd: string) =>
  calls.filter((call) => call.cmd === cmd).map((call) => call.args);

const gone: JerryError = { code: "NotFound", path: null };

test("F5 asks, then copies the selection into the other pane's folder", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F5");

  const dialog = await screen.findByRole("dialog", { name: "Copy to other pane" });
  expect(within(dialog).getByText("Copy “ნახაზი.dwg” to Archive?")).toBeInTheDocument();
  expect(within(dialog).getByText(String.raw`Into D:\Archive`)).toBeInTheDocument();
  // A copy doesn't ask about system folders.
  expect(sent(calls, "delete_check")).toEqual([]);
  expect(within(dialog).getByRole("button", { name: "Copy" })).toHaveFocus();
  fireEvent.click(within(dialog).getByRole("button", { name: "Copy" }));

  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      {
        kind: "copy",
        listing: 1,
        entries: [0],
        destination: { kind: "listing", listing: 2 },
        system: false,
      },
    ]),
  );
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("F6 moves several rows; Cancel queues nothing", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([2, 1]), anchor: 1, focused: 2 });

  press("F6");
  const dialog = await screen.findByRole("dialog", { name: "Move to other pane" });
  expect(within(dialog).getByText("Move 2 items to Archive?")).toBeInTheDocument();
  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent(calls, "transfer_enqueue")).toEqual([]);

  press("F6");
  fireEvent.click(await screen.findByRole("button", { name: "Move" }));
  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      {
        kind: "move",
        listing: 1,
        entries: [1, 2],
        destination: { kind: "listing", listing: 2 },
        system: false,
      },
    ]),
  );
  // Each F6 asks the core about system folders.
  expect(sent(calls, "delete_check")).toEqual([
    { listing: 1, entries: [1, 2] },
    { listing: 1, entries: [1, 2] },
  ]);
});

test("moving a system folder needs its box ticked first", async () => {
  const { folder, calls } = await shown({ system: true });
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F6");
  const move = await screen.findByRole("button", { name: "Move" });
  expect(move).toBeDisabled();
  expect(screen.getByText(/Moving it can stop Windows/)).toBeInTheDocument();
  fireEvent.click(screen.getByRole("checkbox", { name: /Move the system folder anyway/ }));
  expect(move).toBeEnabled();
  fireEvent.click(move);

  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      expect.objectContaining({ kind: "move", system: true }),
    ]),
  );
});

test("with one pane F5 does nothing", async () => {
  const { folder, calls } = await shown({}, { dualPane: false });
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F5");

  await act(() => Promise.resolve());
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(sent(calls, "transfer_enqueue")).toEqual([]);
});

test("a failed start says why and retries", async () => {
  let fails = true;
  const { folder, calls } = await shown({
    enqueued: () => (fails ? { code: "AccessDenied", path: String.raw`D:\Archive` } : 7),
  });
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F5");
  fireEvent.click(await screen.findByRole("button", { name: "Copy" }));
  const failed = await screen.findByRole("dialog", { name: "Couldn't copy" });
  fails = false;
  fireEvent.click(within(failed).getByRole("button", { name: "Retry" }));

  await waitFor(() => expect(sent(calls, "transfer_enqueue")).toHaveLength(2));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

test("Shift+F5 lists the other pane, favorites and recent folders; Enter takes the first", async () => {
  const { folder, calls } = await shown();
  useFavorites.setState({
    favorites: [
      { id: 4, path: String.raw`E:\Projects`, name: "Projects", renamed: false, group: null },
    ],
    recent: [
      { path: String.raw`C:\Users\me\Downloads`, name: "Downloads" },
      // Already listed: the other pane's folder.
      { path: String.raw`D:\Archive`, name: "Archive" },
    ],
  });
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F5", { shiftKey: true });

  const dialog = await screen.findByRole("dialog", { name: "Copy “ნახაზი.dwg” to…" });
  const options = within(dialog).getAllByRole("option");
  expect(options.map((option) => option.textContent)).toEqual([
    String.raw`ArchiveD:\Archive`,
    String.raw`ProjectsE:\Projects`,
    String.raw`DownloadsC:\Users\me\Downloads`,
  ]);
  expect(options[0]).toHaveAttribute("aria-selected", "true");
  for (const group of ["Other pane", "Favorites", "Recent folders"]) {
    expect(within(dialog).getByText(group)).toBeInTheDocument();
  }

  fireEvent.keyDown(within(dialog).getByRole("textbox"), { key: "Enter" });

  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      expect.objectContaining({ kind: "copy", destination: { kind: "listing", listing: 2 } }),
    ]),
  );
  expect(sent(calls, "resolve_path")).toEqual([]);
});

test("Move to: typing narrows the folders, and a favorite goes by the core's token", async () => {
  const { folder, calls } = await shown({ resolve: () => 300 });
  useFavorites.setState({
    favorites: [
      { id: 4, path: String.raw`E:\Projects`, name: "Projects", renamed: false, group: null },
    ],
    recent: [{ path: String.raw`C:\Users\me\Downloads`, name: "Downloads" }],
  });
  folder.setSelection({ selected: new Set([1]), anchor: 1, focused: 1 });

  press("F6", { shiftKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Move “b.txt” to…" });
  const field = within(dialog).getByRole("textbox", { name: "Destination folder" });
  expect(field).toHaveFocus();

  fireEvent.change(field, { target: { value: "proj" } });
  const options = within(dialog).getAllByRole("option");
  // The typed text first, then what matches; a name, not a path: the match is picked.
  expect(options.map((option) => option.textContent)).toEqual([
    "proj",
    String.raw`ProjectsE:\Projects`,
  ]);
  expect(options[1]).toHaveAttribute("aria-selected", "true");
  fireEvent.keyDown(field, { key: "Enter" });

  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      {
        kind: "move",
        listing: 1,
        entries: [1],
        destination: { kind: "folder", folder: 300 },
        system: false,
      },
    ]),
  );
  expect(sent(calls, "resolve_path")).toEqual([{ text: String.raw`E:\Projects`, from: null }]);
});

test("Copy to: a typed path is resolved from the folder shown; what isn't there is said", async () => {
  const { folder, calls } = await shown({
    resolve: (text) =>
      text === String.raw`..\Nowhere` ? gone : text === "notes.txt" ? { file: "notes.txt" } : 310,
  });
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F5", { shiftKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Copy “ნახაზი.dwg” to…" });
  const field = within(dialog).getByRole("textbox");

  fireEvent.change(field, { target: { value: String.raw`..\Nowhere` } });
  expect(within(dialog).getAllByRole("option")[0]).toHaveAttribute("aria-selected", "true");
  fireEvent.keyDown(field, { key: "Enter" });
  expect(await within(dialog).findByRole("alert")).toHaveTextContent(
    String.raw`Jerry can't find “..\Nowhere”.`,
  );

  fireEvent.change(field, { target: { value: "notes.txt" } });
  expect(within(dialog).queryByRole("alert")).toBeNull();
  fireEvent.keyDown(field, { key: "Enter" });
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("“notes.txt” is a file.");

  fireEvent.change(field, { target: { value: String.raw`D:\New` } });
  fireEvent.keyDown(field, { key: "Enter" });
  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      expect.objectContaining({ destination: { kind: "folder", folder: 310 } }),
    ]),
  );
  // Relative to the left pane's folder (token 101).
  expect(sent(calls, "resolve_path").map((args) => args.from)).toEqual([101, 101, 101]);
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("Move to with a system folder still asks before it is queued", async () => {
  const { folder, calls } = await shown({ system: true, resolve: () => 320 });
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("F6", { shiftKey: true });
  const field = await screen.findByRole("textbox", { name: "Destination folder" });
  fireEvent.change(field, { target: { value: String.raw`D:\Old\Backup` } });
  fireEvent.keyDown(field, { key: "Enter" });

  const confirm = await screen.findByRole("dialog", { name: "Move to" });
  expect(within(confirm).getByText("Move “ნახაზი.dwg” to Backup?")).toBeInTheDocument();
  expect(sent(calls, "transfer_enqueue")).toEqual([]);
  fireEvent.click(within(confirm).getByRole("checkbox"));
  fireEvent.click(within(confirm).getByRole("button", { name: "Move" }));
  await waitFor(() =>
    expect(sent(calls, "transfer_enqueue")).toEqual([
      expect.objectContaining({ destination: { kind: "folder", folder: 320 }, system: true }),
    ]),
  );
});

test("Ctrl+D duplicates the chosen rows; a failure offers Retry", async () => {
  let fails = true;
  const { folder, calls } = await shown({ duplicated: () => (fails ? gone : [8, 9]) });
  folder.setSelection({ selected: new Set([2, 0]), anchor: 0, focused: 2 });

  press("KeyD", { ctrlKey: true });

  const failed = await screen.findByRole("dialog", { name: "Couldn't duplicate" });
  expect(sent(calls, "transfer_duplicate")).toEqual([{ listing: 1, entries: [0, 2] }]);
  fails = false;
  fireEvent.click(within(failed).getByRole("button", { name: "Retry" }));
  await waitFor(() => expect(sent(calls, "transfer_duplicate")).toHaveLength(2));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});
