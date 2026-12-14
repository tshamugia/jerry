import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, test } from "vitest";
import type { DropOffer, DropPlace, JerryError } from "../../ipc";
import {
  batchMessage,
  type Call,
  doneMessage,
  fakeListings,
  orderMessage,
} from "../../ipc/listing.testing";
import { useSettings } from "../../stores/settings";
import { defaultSettings } from "../../stores/settings.testing";
import { activeTab, resetTabs } from "../../stores/tabs";
import { paneFolder, paneTabs } from "../../stores/tabs.testing";
import { useToasts } from "../../stores/toasts";
import { PaneList } from "../file-list/PaneList";
import { AddressBar } from "../navigation/AddressBar";
import { useFavorites } from "../sidebar/favorites";
import { Sidebar } from "../sidebar/Sidebar";
import { resetSidebar, useSidebar } from "../sidebar/store";
import { TabStrip } from "../tabs/TabStrip";
import { DropMenu } from "./DropMenu";
import { syncDrops } from "./drop";
import { spotAt } from "./spot";

globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

/** What is under the cursor: jsdom has no layout, so the tests say. */
let under: Element | null = null;
let stop: () => void;

beforeAll(() => {
  Object.defineProperty(HTMLElement.prototype, "clientHeight", {
    configurable: true,
    get: () => 600,
  });
  document.elementFromPoint = () => under;
});
beforeEach(() => {
  paneTabs();
});
afterEach(() => {
  stop?.();
  under = null;
  resetTabs();
  resetSidebar();
  useFavorites.setState({ favorites: [], recent: [] });
  useToasts.setState({ toasts: [] });
  useSettings.setState({ settings: undefined });
});

const FOLDER = 0x10;
const MOVE: DropOffer = { action: "move", copy: true, move: true };
const NOTHING: DropOffer = { action: null, copy: false, move: false };

/**
 * Both panes show a folder with პროექტები (a folder, 0) and b.txt (1). The fake core answers
 * `drop_target_update` with `offer(place)`, `drop_finish` with `finish`.
 */
async function shown({
  offer = () => MOVE,
  finish = () => null,
}: {
  offer?: (place: DropPlace | undefined) => DropOffer | Promise<DropOffer>;
  finish?: () => unknown;
} = {}) {
  useSettings.setState({ settings: defaultSettings });
  const { calls } = fakeListings({
    events: true,
    messages: () => [
      batchMessage(0, [{ name: "პროექტები", attributes: FOLDER }, { name: "b.txt" }]),
      orderMessage([0, 1]),
      doneMessage(2, 1, 1),
    ],
    other: (cmd, args) => {
      if (cmd === "drop_target_update") {
        return offer((args.target as { place: DropPlace } | null)?.place);
      }
      return cmd === "drop_finish" ? finish() : null;
    },
  });
  stop = syncDrops();
  render(
    <>
      <PaneList pane="left" />
      <PaneList pane="right" />
      <DropMenu />
    </>,
  );
  for (const pane of ["left", "right"] as const) {
    await act(async () => activeTab(pane)?.open({ kind: "path", path: String.raw`C:\Work` }));
    await waitFor(() => expect(paneFolder(pane).store.getState().status).toBe("ready"));
  }
  return calls;
}

const sent = (calls: Call[], cmd: string) =>
  calls.filter((call) => call.cmd === cmd).map((call) => call.args);
const list = (pane: "left" | "right") =>
  document.querySelector(`[data-file-list="${pane}"]`) as HTMLElement;
const row = (pane: "left" | "right", id: number) =>
  list(pane).querySelector(`[data-id="${id}"]`) as HTMLElement;
const lit = () => [...document.querySelectorAll("[data-drop-over]")];

const NO_KEYS = { ctrl: false, shift: false, alt: false };
let seq = 0;

/** The drag `session` is over `element`. */
async function dragOver(element: Element | null, { session = 1, items = 5, keys = NO_KEYS } = {}) {
  under = element;
  seq += 1;
  await act(() => emit("dnd:over", { session, seq, x: 10, y: 20, keys, items }));
}

async function drop(element: Element | null, menu = false, session = 1) {
  under = element;
  await act(() => emit("dnd:drop", { session, x: 10, y: 20, menu }));
}

test("a folder in the list, the empty space and the other pane are places to drop on", async () => {
  const calls = await shown();
  await dragOver(row("left", 0));
  expect(sent(calls, "drop_target_update")).toEqual([
    {
      session: 1,
      seq,
      target: {
        place: { kind: "entry", listing: 1, entry: 0 },
        name: "პროექტები",
        texts: {
          copy: "Copy 5 items to %1",
          move: "Move 5 items to %1",
          link: "Create 5 shortcuts in %1",
        },
      },
    },
  ]);
  await waitFor(() => expect(lit()).toEqual([row("left", 0)]));

  // A file isn't a place of its own: the folder the list shows is.
  await dragOver(row("right", 1), { items: 1 });
  expect(sent(calls, "drop_target_update").at(-1)?.target).toEqual({
    place: { kind: "listing", listing: 2 },
    name: "Work",
    texts: { copy: "Copy to %1", move: "Move to %1", link: "Create shortcut in %1" },
  });
  await waitFor(() => expect(lit()).toEqual([list("right")]));

  // Nothing that is a folder.
  await dragOver(document.body);
  expect(sent(calls, "drop_target_update").at(-1)?.target).toBeNull();
  expect(lit()).toEqual([]);
});

test("the core is asked again only for another place, other keys or another drag", async () => {
  const calls = await shown();
  await dragOver(row("left", 0));
  await dragOver(row("left", 0).querySelector("[data-name]"));
  expect(sent(calls, "drop_target_update")).toHaveLength(1);
  await dragOver(row("left", 0), { keys: { ...NO_KEYS, ctrl: true } });
  expect(sent(calls, "drop_target_update")).toHaveLength(2);
  await dragOver(row("left", 0), { session: 2, keys: { ...NO_KEYS, ctrl: true } });
  expect(sent(calls, "drop_target_update")).toHaveLength(3);
});

test("only a place that takes the files lights up, and a late answer lights nothing", async () => {
  let answer: (offer: DropOffer) => void = () => {};
  await shown({
    offer: (place) =>
      place?.kind === "entry"
        ? new Promise((resolve) => {
            answer = resolve;
          })
        : NOTHING,
  });
  // The files are in this folder already.
  await dragOver(list("left"));
  expect(lit()).toEqual([]);

  await dragOver(row("left", 0));
  const late = answer;
  await dragOver(list("left"));
  await act(async () => late(MOVE));
  expect(lit()).toEqual([]);

  await dragOver(row("left", 0));
  await act(async () => answer(MOVE));
  expect(lit()).toEqual([row("left", 0)]);
  // Left, or Esc.
  await act(() => emit("dnd:leave", { session: 1 }));
  expect(lit()).toEqual([]);
});

test("a drop goes where the cursor was let go, and nowhere when that isn't a folder", async () => {
  const calls = await shown();
  await dragOver(row("left", 0));
  await drop(row("right", 0));
  expect(sent(calls, "drop_finish")).toEqual([
    { session: 1, place: { kind: "entry", listing: 2, entry: 0 }, action: null },
  ]);
  expect(lit()).toEqual([]);

  await dragOver(row("left", 0), { session: 2 });
  await drop(null, false, 2);
  expect(sent(calls, "drop_finish").at(-1)).toEqual({ session: 2, place: null, action: null });
  expect(screen.queryByRole("menu")).toBeNull();
});

test("a drop that fails says why", async () => {
  const gone: JerryError = { code: "NotFound", path: String.raw`C:\Work\x` };
  await shown({ finish: () => Promise.reject(gone) });
  await drop(row("left", 0));
  await waitFor(() =>
    expect(useToasts.getState().toasts).toMatchObject([
      { title: "Couldn't drop the files", tone: "error" },
    ]),
  );
});

test("the right button asks: Copy here, Move here or Cancel", async () => {
  const calls = await shown({ offer: () => ({ action: "copy", copy: true, move: false }) });
  await dragOver(row("left", 0));
  await drop(row("left", 0), true);
  const menu = await screen.findByRole("menu", { name: "Drop" });
  expect(menu).toBeInTheDocument();
  expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
    "Copy here",
    "Move here",
    "Cancel",
  ]);
  // The files are there already: they can only be copied.
  expect(screen.getByRole("menuitem", { name: "Move here" })).toHaveAttribute("data-disabled");
  expect(sent(calls, "drop_finish")).toEqual([]);
  expect(lit()).toEqual([row("left", 0)]);

  fireEvent.click(screen.getByRole("menuitem", { name: "Copy here" }));
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect(sent(calls, "drop_finish")).toEqual([
    { session: 1, place: { kind: "entry", listing: 1, entry: 0 }, action: "copy" },
  ]);
  expect(lit()).toEqual([]);
});

test("Esc in the right button's menu lets the files be, as Cancel does", async () => {
  const calls = await shown();
  await drop(row("left", 0), true);
  fireEvent.keyDown(await screen.findByRole("menu"), { key: "Escape" });
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect(sent(calls, "drop_finish")).toEqual([{ session: 1, place: null, action: null }]);

  await drop(row("left", 0), true, 2);
  fireEvent.click(await screen.findByRole("menuitem", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("menu")).toBeNull());
  expect(sent(calls, "drop_finish").slice(1)).toEqual([{ session: 2, place: null, action: null }]);
});

test("no menu where neither a copy nor a move is possible", async () => {
  const calls = await shown({ offer: () => NOTHING });
  await drop(row("left", 0), true);
  await waitFor(() =>
    expect(sent(calls, "drop_finish")).toEqual([{ session: 1, place: null, action: null }]),
  );
  expect(screen.queryByRole("menu")).toBeNull();
  expect(lit()).toEqual([]);
});

test("search results: their folders take files, the results themselves don't", async () => {
  await shown();
  const { store } = paneFolder("left");
  act(() =>
    store.setState({
      search: { phase: "done" } as unknown as ReturnType<typeof store.getState>["search"],
    }),
  );
  const at = (element: Element) => {
    under = element;
    return spotAt(0, 0)?.place;
  };
  expect(at(row("left", 0))).toEqual({ kind: "entry", listing: 1, entry: 0 });
  expect(at(row("left", 1))).toBeUndefined();
  expect(at(list("left"))).toBeUndefined();
});

test("tabs, breadcrumb segments and the sidebar's items are places to drop on", async () => {
  useSettings.setState({ settings: defaultSettings });
  fakeListings({
    path: String.raw`D:\Work`,
    opened: () => ({
      folder: 7,
      crumbs: [
        { name: "D:", folder: 3 },
        { name: "Work", folder: 7 },
      ],
    }),
  });
  const tab = activeTab("left");
  if (!tab) throw new Error("no tab");
  await act(() => tab.open({ kind: "path", path: String.raw`D:\Work` }));
  useSidebar.setState({
    places: [{ place: "desktop", path: String.raw`C:\Users\TS\Desktop`, name: null }],
    drives: {
      generation: 1,
      drives: [
        {
          letter: "D",
          kind: "fixed",
          label: "Data",
          remote: null,
          connected: true,
          ejectable: true,
          space: null,
        },
        {
          letter: "Z",
          kind: "network",
          label: "Share",
          remote: String.raw`\\nas\Share`,
          connected: true,
          ejectable: false,
          space: null,
        },
      ],
    },
    network: [{ path: String.raw`\\nas\Projects`, name: "Projects", server: "nas" }],
    folded: new Set(),
  });
  useFavorites.setState({
    favorites: [
      { id: 4, path: String.raw`D:\ნახაზები`, name: "ნახაზები", renamed: false, group: null },
    ],
    recent: [{ path: String.raw`D:\Old`, name: "Old" }],
  });
  render(
    <>
      <TabStrip pane="left" />
      <AddressBar tab={tab} pane="left" />
      <Sidebar />
    </>,
  );
  const at = (element: Element | null) => {
    under = element;
    const spot = spotAt(0, 0);
    return spot && [spot.place, spot.name];
  };
  expect(at(screen.getByRole("tab", { name: /Work/ }))).toEqual([
    { kind: "folder", folder: 7 },
    "Work",
  ]);
  expect(at(screen.getByRole("button", { name: "D:" }))).toEqual([
    { kind: "folder", folder: 3 },
    "D:",
  ]);
  expect(at(screen.getByRole("button", { name: "Desktop" }))).toEqual([
    { kind: "place", place: "desktop" },
    "Desktop",
  ]);
  const drive = [{ kind: "drive", letter: "D" }, "Data (D:)"];
  expect(at(screen.getByRole("button", { name: "Data (D:)" }))).toEqual(drive);
  // The whole line, its Eject button too.
  expect(at(screen.getByRole("button", { name: "Eject Data (D:)" }))).toEqual(drive);
  expect(at(screen.getByRole("button", { name: /Share \(Z:\)/ }))).toEqual([
    { kind: "drive", letter: "Z" },
    "Share (Z:)",
  ]);
  expect(at(screen.getByRole("button", { name: /^Projects/ }))).toEqual([
    { kind: "network", path: String.raw`\\nas\Projects` },
    "Projects",
  ]);
  expect(at(screen.getByRole("button", { name: "ნახაზები" }))).toEqual([
    { kind: "favorite", id: 4 },
    "ნახაზები",
  ]);
  expect(at(screen.getByRole("button", { name: "Old" }))).toEqual([
    { kind: "recent", path: String.raw`D:\Old` },
    "Old",
  ]);
  // Deleting by dropping isn't what a drop does.
  expect(at(screen.getByRole("button", { name: "Recycle Bin" }))).toBeUndefined();
  expect(at(null)).toBeUndefined();
});
