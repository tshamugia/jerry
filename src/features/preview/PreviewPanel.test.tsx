import {
  act,
  fireEvent,
  render,
  renderHook,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { PreviewProperties } from "../../ipc";
import {
  batchMessage,
  doneMessage,
  type FakeListings,
  fakeListings,
  orderMessage,
  type TestEntry,
} from "../../ipc/listing.testing";
import { useSettings } from "../../stores/settings";
import { defaultSettings } from "../../stores/settings.testing";
import { addTab, resetTabs, type Tab } from "../../stores/tabs";
import { useWindow } from "../../stores/window";
import { SETTLE_MS, usePreviewAsset, useSettled } from "./hooks";
import PreviewPanel from "./PreviewPanel";

const modified = new Date(2026, 10, 30, 14, 5).getTime();

const entries: TestEntry[] = [
  { name: "Drawings", attributes: 0x10, modified },
  { name: "ELV-001 LAN Layout GF Rev C.pdf", size: 2_516_582, modified },
  { name: "ფოტო.jpg", size: 1_048_576, modified },
  // OneDrive's online-only file: RECALL_ON_DATA_ACCESS.
  { name: "ნახაზი.dwg", size: 4096, attributes: 0x40_0020, modified },
];

const pdf: PreviewProperties = {
  typeText: "PDF Document",
  width: null,
  height: null,
  pages: 4,
  title: "LAN layout, ground floor",
  authors: ["T. Shamugia"],
  tags: ["BMW", "ELV"],
};

let core: FakeListings;
let tab: Tab;

beforeEach(async () => {
  useSettings.setState({ settings: defaultSettings });
  core = fakeListings({
    messages: () => [batchMessage(0, entries), orderMessage([0, 1, 2, 3]), doneMessage(4, 1, 1)],
    other: (cmd, args) => {
      if (cmd === "preview_open") {
        return 10 + (args.entry as number);
      }
      if (cmd === "preview_properties") {
        return args.entry === 1
          ? pdf
          : { ...pdf, typeText: null, pages: null, title: null, authors: [], tags: [] };
      }
      return null;
    },
  });
  tab = addTab("left");
  await tab.open({ kind: "path", path: String.raw`C:\Work` });
  await waitFor(() => expect(tab.folder.store.getState().entries.count).toBe(4));
});

afterEach(() => {
  vi.useRealTimers();
  resetTabs();
  useWindow.setState({ activePane: "left" });
  useSettings.setState({ settings: undefined });
  usePreviewAsset.setState({ token: null });
});

function select(ids: number[], focused = ids[0]) {
  act(() => tab.folder.setSelection({ selected: new Set(ids), anchor: ids[0], focused }));
}

const sent = (cmd: string) =>
  core.calls.filter((call) => call.cmd === cmd).map((call) => call.args);
const details = () =>
  document.querySelector<HTMLElement>("dl[aria-label=Details]") ?? document.body;
const detail = (label: string) =>
  within(details()).getByText(label, { selector: "dt" }).nextElementSibling?.textContent;

test("shows the selected file: the listing's details at once, the Shell's once read", async () => {
  render(<PreviewPanel />);
  expect(screen.getByText("Select a file to preview")).toBeInTheDocument();
  expect(sent("preview_open")).toEqual([]);

  select([1]);
  expect(screen.getByText("ELV-001 LAN Layout GF Rev C.pdf")).toBeInTheDocument();
  // Windows' own type name, once the Shell properties are in.
  expect(await screen.findByText("PDF Document · 2.4 MB")).toBeInTheDocument();
  expect(detail("Size")).toBe("2.4 MB (2,516,582 bytes)");
  expect(detail("Pages")).toBe("4");
  expect(detail("Title")).toBe("LAN layout, ground floor");
  expect(detail("Author")).toBe("T. Shamugia");
  expect(detail("Modified")).toBe("30.11.2026 14:05");
  expect(detail("Location")).toBe(String.raw`C:\Work`);
  expect(detail("Tags")).toBe("BMW, ELV");
  expect(sent("preview_properties")).toEqual([{ listing: 1, entry: 1 }]);

  // The core now serves this one file on the asset protocol, by its token.
  expect(sent("preview_open")).toEqual([{ listing: 1, entry: 1 }]);
  await waitFor(() => expect(usePreviewAsset.getState().token).toBe(11));
  expect(screen.queryByText("This file is only in the cloud")).toBeNull();
});

test("with several selected it shows the focused one, and Open opens it", async () => {
  render(<PreviewPanel />);
  select([1, 2], 2);
  expect(screen.getByText("· 1 of 2 selected")).toBeInTheDocument();
  expect(screen.getByText("ფოტო.jpg")).toBeInTheDocument();
  expect(await screen.findByText("JPG File · 1 MB")).toBeInTheDocument();

  fireEvent.click(screen.getByRole("button", { name: "Open" }));
  fireEvent.click(screen.getByRole("button", { name: "Open in default app (Enter)" }));
  expect(sent("open_entries")).toEqual([
    { listing: 1, entries: [2] },
    { listing: 1, entries: [2] },
  ]);
  // Open with comes in v1.0.
  expect(screen.getByRole("button", { name: "Open with" })).toBeDisabled();
});

test("a cloud-only file says so; a folder has no size and no Shell read", async () => {
  render(<PreviewPanel />);
  select([3]);
  expect(screen.getByText("This file is only in the cloud")).toBeInTheDocument();
  expect(detail("Size")).toBe("4 KB (4,096 bytes)");

  select([0]);
  expect(screen.getByText("File folder")).toBeInTheDocument();
  expect(within(details()).queryByText("Size")).toBeNull();
  await waitFor(() => expect(sent("preview_open").at(-1)).toEqual({ listing: 1, entry: 0 }));
  expect(sent("preview_properties").map((args) => args.entry)).not.toContain(0);
});

test("nothing selected, or the panel gone, ends the preview: the core serves nothing", async () => {
  const { unmount } = render(<PreviewPanel />);
  select([1]);
  await waitFor(() => expect(usePreviewAsset.getState().token).toBe(11));
  const closes = sent("preview_close").length;

  select([]);
  expect(await screen.findByText("Select a file to preview")).toBeInTheDocument();
  await waitFor(() => expect(sent("preview_close").length).toBe(closes + 1));
  expect(usePreviewAsset.getState().token).toBeNull();

  select([2]);
  await waitFor(() => expect(usePreviewAsset.getState().token).toBe(12));
  unmount();
  await waitFor(() => expect(sent("preview_close").length).toBe(closes + 2));
  expect(usePreviewAsset.getState().token).toBeNull();
});

test("the hide button hides the panel (Alt+P), and saves it", () => {
  render(<PreviewPanel />);
  fireEvent.click(screen.getByRole("button", { name: "Hide preview (Alt+P)" }));
  expect(sent("settings_set")).toEqual([{ key: "showPreview", value: false }]);
});

test("the selection settles: the first change at once, a run of changes once it stops", () => {
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  const { result, rerender } = renderHook(({ key }) => useSettled(key), {
    initialProps: { key: "a" },
  });
  expect(result.current).toBe("a");
  act(() => vi.advanceTimersByTime(SETTLE_MS * 2));

  rerender({ key: "b" });
  expect(result.current).toBe("b");

  rerender({ key: "c" });
  act(() => vi.advanceTimersByTime(SETTLE_MS / 2));
  rerender({ key: "d" });
  expect(result.current).toBe("b");
  act(() => vi.advanceTimersByTime(SETTLE_MS - 1));
  expect(result.current).toBe("b");
  act(() => vi.advanceTimersByTime(1));
  expect(result.current).toBe("d");
});
