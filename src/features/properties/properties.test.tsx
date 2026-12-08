import type { Channel } from "@tauri-apps/api/core";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, test } from "vitest";
import { useCommandKeys } from "../../commands/dispatch";
import { commandById, runCommand } from "../../commands/registry";
import type {
  AttributeChange,
  AttributesOutcome,
  EntryDetails,
  EntrySize,
  JerryError,
  Size,
} from "../../ipc";
import {
  batchMessage,
  type Call,
  doneMessage,
  fakeListings,
  orderMessage,
} from "../../ipc/listing.testing";
import { useSettings } from "../../stores/settings";
import { defaultSettings } from "../../stores/settings.testing";
import { resetTabs } from "../../stores/tabs";
import { paneFolder, paneTabs } from "../../stores/tabs.testing";
import { useWindow } from "../../stores/window";
import { PaneList } from "../file-list/PaneList";
import { usePropertiesDialog } from "./flow";
import { PropertiesDialog } from "./PropertiesDialog";
import { resetSizes } from "./sizes";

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
  resetTabs();
  resetSizes();
  useSettings.setState({ settings: undefined });
  useWindow.setState({ activePane: "left" });
  usePropertiesDialog.setState({ dialog: undefined });
});

function Window() {
  useCommandKeys();
  return (
    <>
      <PaneList pane="left" />
      <PropertiesDialog />
    </>
  );
}

const DAY = Date.UTC(2026, 10, 5, 12, 30);

/** What the fake core says of each entry (`properties_read`). */
const DETAILS: EntryDetails[] = [
  {
    entry: 0,
    path: String.raw`C:\Work\Plot`,
    attributes: 0x10,
    size: 0,
    created: DAY,
    modified: DAY,
  },
  {
    entry: 1,
    path: String.raw`C:\Work\ნახაზი.dwg`,
    attributes: 0x20 | 0x1,
    size: 1_234_567,
    created: DAY,
    modified: DAY,
  },
  {
    entry: 2,
    path: String.raw`C:\Work\b.txt`,
    attributes: 0x20 | 0x2,
    size: 10,
    created: DAY,
    modified: DAY,
  },
];

/** A size count the fake core runs until the test ends it. */
interface Count {
  entries: number[];
  progress: Channel<EntrySize[]>;
  finish: (sizes: EntrySize[]) => void;
  fail: (error: JerryError) => void;
}

const size = (bytes: number, files = 1, folders = 0, skipped = 0): Size => ({
  bytes,
  files,
  folders,
  skipped,
});

/**
 * The left pane shows Plot (0, a folder), ნახაზი.dwg (1, read-only) and b.txt (2, hidden). The
 * fake core keeps every size count in `counts` until the test finishes it, and answers
 * `attributes_set` with `changed`.
 */
async function shown(
  changed: (entries: number[], change: AttributeChange) => AttributesOutcome = (entries) => ({
    changed: entries.map((entry) => ({ entry, attributes: 0 })),
    failed: [],
  }),
) {
  useSettings.setState({ settings: { ...defaultSettings, showHidden: true } });
  const counts: Count[] = [];
  const { calls } = fakeListings({
    messages: () => [
      batchMessage(0, [
        { name: "Plot", attributes: 0x10 },
        { name: "ნახაზი.dwg", size: 1_234_567, attributes: 0x21 },
        { name: "b.txt", size: 10, attributes: 0x22 },
      ]),
      orderMessage([0, 1, 2]),
      doneMessage(3, 1, 1),
    ],
    other: (cmd, args) => {
      const entries = args.entries as number[];
      switch (cmd) {
        case "properties_read":
          return DETAILS.filter((item) => entries.includes(item.entry));
        case "calculate_size":
          return new Promise((finish, fail) => {
            counts.push({
              entries,
              progress: args.onProgress as Channel<EntrySize[]>,
              finish,
              fail,
            });
          });
        case "calculate_size_cancel": {
          const count = counts[(args.job as number) - 1];
          count?.fail({ code: "Cancelled", path: null });
          return null;
        }
        case "attributes_set":
          return changed(entries, args.change as AttributeChange);
        default:
          return null;
      }
    },
  });
  render(<Window />);
  const folder = paneFolder("left");
  await act(() => folder.open({ kind: "path", path: String.raw`C:\Work` }));
  await waitFor(() => expect(folder.store.getState().status).toBe("ready"));
  return { folder, calls, counts };
}

const grid = () => screen.getByRole("grid", { name: "Left pane files" });

/** The value next to `label` in the dialog's list. */
function field(dialog: HTMLElement, label: string): Element | null {
  return within(dialog).queryByText(label, { selector: "span" })?.nextElementSibling ?? null;
}

/** The Size cell of the row named `name`. */
function sizeCell(name: string): HTMLElement {
  const row = within(grid()).getByText(name).closest('[role="row"]');
  if (!(row instanceof HTMLElement)) throw new Error(`no row for ${name}`);
  const cells = within(row).getAllByRole("gridcell");
  // Name, Date modified, Type, Size.
  const cell = cells[3];
  if (!cell) throw new Error("no Size cell");
  return cell;
}

const sent = (calls: Call[], cmd: string) =>
  calls.filter((call) => call.cmd === cmd).map((call) => call.args);

const run = (id: "calculateSize" | "stopCalculateSize") => {
  const command = commandById(id);
  if (!command) throw new Error(`no ${id}`);
  act(() => {
    runCommand(command);
  });
};

const press = (code: string, init: { altKey?: boolean } = {}) =>
  fireEvent.keyDown(grid(), { code, ...init });

test("Calculate size counts the chosen folders and shows the size in their Size cell", async () => {
  const { folder, calls, counts } = await shown();
  folder.setSelection({ selected: new Set([0, 1]), anchor: 0, focused: 1 });

  run("calculateSize");

  // Only the folder is counted; the file has its size already.
  await waitFor(() => expect(counts).toHaveLength(1));
  expect(sent(calls, "calculate_size")[0]).toMatchObject({ listing: 1, job: 1, entries: [0] });
  expect(sizeCell("Plot")).toHaveTextContent("…");
  expect(sizeCell("Plot")).toHaveAttribute("title", "Calculating size…");

  act(() => counts[0]?.progress.onmessage([{ entry: 0, size: size(2048, 3), error: null }]));
  expect(sizeCell("Plot")).toHaveTextContent("2 KB…");

  await act(async () =>
    counts[0]?.finish([{ entry: 0, size: size(5 * 1024 * 1024, 9, 2), error: null }]),
  );
  await waitFor(() => expect(sizeCell("Plot")).toHaveTextContent("5 MB"));
  expect(sizeCell("Plot")).not.toHaveAttribute("title");
  // Counted: Calculate size counts it again only on request.
  expect(commandById("stopCalculateSize")?.enabled?.()).toBe(false);
});

test("Stop calculating size cancels the count and the cell goes back to empty", async () => {
  const { folder, calls, counts } = await shown();
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });
  run("calculateSize");
  await waitFor(() => expect(counts).toHaveLength(1));
  expect(commandById("calculateSize")?.enabled?.()).toBe(false);

  run("stopCalculateSize");

  expect(sent(calls, "calculate_size_cancel")).toEqual([{ listing: 1, job: 1 }]);
  await waitFor(() => expect(sizeCell("Plot")).toHaveTextContent(""));
  // A report that was on its way doesn't bring it back.
  act(() => counts[0]?.progress.onmessage([{ entry: 0, size: size(10), error: null }]));
  expect(sizeCell("Plot")).toHaveTextContent("");
  expect(commandById("calculateSize")?.enabled?.()).toBe(true);
});

test("a folder that couldn't be read says why in its cell's tooltip", async () => {
  const { folder, counts } = await shown();
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });
  run("calculateSize");
  await waitFor(() => expect(counts).toHaveLength(1));

  await act(async () =>
    counts[0]?.finish([
      {
        entry: 0,
        size: size(0, 0),
        error: { code: "AccessDenied", path: String.raw`C:\Work\Plot` },
      },
    ]),
  );

  await waitFor(() => expect(sizeCell("Plot")).toHaveTextContent("—"));
  expect(sizeCell("Plot").getAttribute("title")).toMatch(/access/i);
});

test("another folder in the pane stops its counts and forgets its sizes", async () => {
  const { folder, calls, counts } = await shown();
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });
  run("calculateSize");
  await waitFor(() => expect(counts).toHaveLength(1));

  await act(() => folder.open({ kind: "path", path: String.raw`C:\Other` }));

  await waitFor(() =>
    expect(sent(calls, "calculate_size_cancel")).toEqual([{ listing: 1, job: 1 }]),
  );
});

test("Alt+Enter shows a file's properties, and OK changes only what changed", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([1]), anchor: 1, focused: 1 });

  press("Enter", { altKey: true });

  const dialog = await screen.findByRole("dialog", { name: "ნახაზი.dwg" });
  await within(dialog).findByText("C:\\Work");
  expect(within(dialog).getByText("DWG File")).toBeInTheDocument();
  expect(within(dialog).getByText("1.2 MB (1,234,567 bytes)")).toBeInTheDocument();
  expect(within(dialog).getAllByText("05.11.2026", { exact: false })).toHaveLength(2);
  const readOnly = within(dialog).getByRole("checkbox", { name: "Read-only" });
  const hidden = within(dialog).getByRole("checkbox", { name: "Hidden" });
  expect(readOnly).toBeChecked();
  expect(hidden).not.toBeChecked();
  // A file isn't counted.
  expect(sent(calls, "calculate_size")).toEqual([]);

  fireEvent.click(hidden);
  fireEvent.click(within(dialog).getByRole("button", { name: "OK" }));

  await waitFor(() =>
    expect(sent(calls, "attributes_set")).toEqual([
      { listing: 1, entries: [1], change: { readOnly: null, hidden: true } },
    ]),
  );
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

test("Esc and Cancel change nothing", async () => {
  const { folder, calls } = await shown();
  folder.setSelection({ selected: new Set([1]), anchor: 1, focused: 1 });
  press("Enter", { altKey: true });
  const dialog = await screen.findByRole("dialog", { name: "ნახაზი.dwg" });
  fireEvent.click(await within(dialog).findByRole("checkbox", { name: "Hidden" }));

  fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));

  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent(calls, "attributes_set")).toEqual([]);
});

test("a folder's properties count it, show what it holds, and closing stops the count", async () => {
  const { folder, calls, counts } = await shown();
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });

  press("Enter", { altKey: true });

  const dialog = await screen.findByRole("dialog", { name: "Plot" });
  await waitFor(() => expect(counts).toHaveLength(1));
  act(() => counts[0]?.progress.onmessage([{ entry: 0, size: size(3 * 1024, 4, 1), error: null }]));
  await within(dialog).findByText("Calculating… 3 KB so far");
  // A folder's Read-only isn't Jerry's to change.
  expect(within(dialog).getByRole("checkbox", { name: "Read-only" })).toBeDisabled();

  await act(async () =>
    counts[0]?.finish([{ entry: 0, size: size(5000, 120, 15, 1), error: null }]),
  );
  await within(dialog).findByText("4.9 KB (5,000 bytes)");
  expect(field(dialog, "Contains")).toHaveTextContent("120 files, 15 folders");
  expect(within(dialog).getByText(/1 folder couldn't be read/)).toBeInTheDocument();

  fireEvent.keyDown(dialog, { key: "Escape", code: "Escape" });
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  // The list shows it too.
  expect(sizeCell("Plot")).toHaveTextContent("4.9 KB");

  // Counted before: a second look doesn't count it again.
  press("Enter", { altKey: true });
  await screen.findByRole("dialog", { name: "Plot" });
  expect(sent(calls, "calculate_size")).toHaveLength(1);
});

test("closing a folder's properties before the count ends stops it", async () => {
  const { folder, calls, counts } = await shown();
  folder.setSelection({ selected: new Set([0]), anchor: 0, focused: 0 });
  press("Enter", { altKey: true });
  const dialog = await screen.findByRole("dialog", { name: "Plot" });
  await waitFor(() => expect(counts).toHaveLength(1));

  fireEvent.click(await within(dialog).findByRole("button", { name: "Cancel" }));

  expect(sent(calls, "calculate_size_cancel")).toEqual([{ listing: 1, job: 1 }]);
  await waitFor(() => expect(sizeCell("Plot")).toHaveTextContent(""));
});

test("several items: totals, kinds, and an attribute some of them have", async () => {
  const { folder, calls, counts } = await shown();
  folder.setSelection({ selected: new Set([0, 1, 2]), anchor: 0, focused: 2 });

  press("Enter", { altKey: true });

  const dialog = await screen.findByRole("dialog", { name: "3 items" });
  await waitFor(() => expect(field(dialog, "Type")).toHaveTextContent("2 files, 1 folder"));
  expect(field(dialog, "Location")).toHaveTextContent("C:\\Work");
  await waitFor(() => expect(counts).toHaveLength(1));
  await act(async () => counts[0]?.finish([{ entry: 0, size: size(1000, 2, 1), error: null }]));
  // 1 234 567 + 10 + the folder's 1 000.
  await within(dialog).findByText("1.2 MB (1,235,577 bytes)");
  // The two files and the folder's two; the folder and the one in it.
  expect(field(dialog, "Contains")).toHaveTextContent("4 files, 2 folders");

  // Read-only on one of the two files, Hidden on one of three: neither checked nor unchecked.
  const readOnly = within(dialog).getByRole<HTMLInputElement>("checkbox", { name: "Read-only" });
  const hidden = within(dialog).getByRole<HTMLInputElement>("checkbox", { name: "Hidden" });
  expect(readOnly.indeterminate).toBe(true);
  expect(hidden.indeterminate).toBe(true);

  // From "some" to all of them; Read-only stays as each has it.
  fireEvent.click(hidden);
  expect(hidden).toBeChecked();
  fireEvent.keyDown(hidden, { key: "Enter", code: "Enter" });

  await waitFor(() =>
    expect(sent(calls, "attributes_set")).toEqual([
      { listing: 1, entries: [0, 1, 2], change: { readOnly: null, hidden: true } },
    ]),
  );
});

test("items whose attributes couldn't change are listed with why", async () => {
  const { folder } = await shown((entries) => ({
    changed: [],
    failed: entries.map((entry) => ({
      entry,
      error: { code: "AccessDenied", path: null },
    })),
  }));
  folder.setSelection({ selected: new Set([2]), anchor: 2, focused: 2 });
  press("Enter", { altKey: true });
  const dialog = await screen.findByRole("dialog", { name: "b.txt" });
  fireEvent.click(await within(dialog).findByRole("checkbox", { name: "Hidden" }));
  fireEvent.click(within(dialog).getByRole("button", { name: "OK" }));

  await within(dialog).findByText("This item's attributes couldn't change:");
  expect(within(dialog).getByRole("listitem")).toHaveTextContent(
    "b.txt You don't have permission to do this.",
  );
  fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});
