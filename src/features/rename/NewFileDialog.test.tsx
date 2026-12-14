import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
} from "../../ipc/listing.testing";
import { useOverlay } from "../../stores/overlay";
import { useSettings } from "../../stores/settings";
import { defaultSettings } from "../../stores/settings.testing";
import { resetTabs } from "../../stores/tabs";
import { paneFolder, paneTabs } from "../../stores/tabs.testing";
import { PaneList } from "../file-list/PaneList";
import { NewFileDialog } from "./NewFileDialog";
import { newFileName, typedExtension, typeOf } from "./newFile";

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
  useOverlay.setState({ overlay: undefined });
  resetTabs();
  useSettings.setState({ settings: undefined });
});

function Window() {
  useCommandKeys();
  return (
    <>
      <PaneList pane="left" />
      <NewFileDialog />
    </>
  );
}

/** The left pane shows `names`; the fake core makes the file asked for, or fails with `error`. */
async function opened(names: string[], error?: () => JerryError | undefined) {
  useSettings.setState({ settings: defaultSettings });
  const { calls, send } = fakeListings({
    messages: () => [
      batchMessage(
        0,
        names.map((name) => ({ name })),
      ),
      orderMessage(names.map((_, at) => at)),
      doneMessage(names.length, 1, 1),
    ],
    other: (cmd, args) => {
      if (cmd !== "create_file") return null;
      const failed = error?.();
      if (failed) throw failed;
      return args.name;
    },
  });
  render(<Window />);
  const folder = paneFolder("left");
  await act(() => folder.open({ kind: "path", path: String.raw`C:\Work` }));
  await waitFor(() => expect(folder.store.getState().status).toBe("ready"));
  fireEvent.keyDown(document.body, { code: "KeyN", key: "N", ctrlKey: true, altKey: true });
  const field = await screen.findByRole<HTMLInputElement>("textbox", { name: "File name" });
  return { folder, calls, send, field };
}

const type = (field: HTMLInputElement, value: string) =>
  fireEvent.change(field, { target: { value } });
const enter = (field: HTMLInputElement) => fireEvent.submit(field.form as HTMLFormElement);
const made = (calls: Call[]) =>
  calls.filter((call) => call.cmd === "create_file").map((call) => call.args.name);
const picked = () =>
  screen.getAllByRole<HTMLInputElement>("radio").filter((radio) => radio.checked)[0]?.parentElement
    ?.textContent;

test("a typed extension wins over the picked type", () => {
  expect(newFileName("ანგარიში", "docx")).toBe("ანგარიში.docx");
  expect(newFileName(" plan.csv ", "docx")).toBe("plan.csv");
  expect(newFileName(".gitignore", "txt")).toBe(".gitignore");
  // No letters after the dot, or not Latin ones: a part of the name.
  expect(newFileName("plan v1.2", "md")).toBe("plan v1.2.md");
  expect(newFileName("შეხვედრა 12.დეკ", "txt")).toBe("შეხვედრა 12.დეკ.txt");
  // A dot at the end: no extension.
  expect(newFileName("Makefile.", "txt")).toBe("Makefile");
  expect(newFileName("  ", "txt")).toBe("");

  expect(typedExtension("archive.tar.7z")).toBe("7z");
  expect(typeOf("REPORT.DOCX", "txt")).toBe("docx");
  expect(typeOf("report", "txt")).toBe("txt");
  expect(typeOf("plan.dwg", "txt")).toBeUndefined();
});

test("Ctrl+Alt+N has the name ready to type over; Enter makes the file and selects it", async () => {
  const { folder, calls, send, field } = await opened(["a.txt", "ნახაზი.dwg"]);
  expect(document.activeElement).toBe(field);
  expect([field.value, field.selectionStart, field.selectionEnd]).toEqual(["New file", 0, 8]);
  expect(picked()).toBe("Text (.txt)");

  type(field, "წერილი.docx");
  expect(picked()).toBe("Word (.docx)");
  expect(screen.getByText("Enter creates “წერილი.docx”.")).toBeTruthy();
  enter(field);

  await waitFor(() => expect(useOverlay.getState().overlay).toBeUndefined());
  expect(made(calls)).toEqual(["წერილი.docx"]);
  act(() => {
    send(diffMessage([2], [], [{ name: "წერილი.docx" }]));
    send(orderMessage([0, 1, 2]));
  });
  expect(folder.store.getState().selected).toEqual(new Set([2]));
});

test("picking a type swaps the extension and is offered the next time", async () => {
  const { calls, field } = await opened(["a.txt"]);
  type(field, "ხარჯთაღრიცხვა.csv");
  expect(picked()).toBeUndefined();

  fireEvent.click(screen.getByRole("radio", { name: "Excel (.xlsx)" }));
  expect(field.value).toBe("ხარჯთაღრიცხვა");
  expect(screen.getByText("Enter creates “ხარჯთაღრიცხვა.xlsx”.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Create" }));
  await waitFor(() => expect(made(calls)).toEqual(["ხარჯთაღრიცხვა.xlsx"]));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  fireEvent.keyDown(document.body, { code: "KeyN", key: "N", ctrlKey: true, altKey: true });
  await screen.findByRole("dialog", { name: "New file" });
  expect(picked()).toBe("Excel (.xlsx)");
  fireEvent.click(screen.getByRole("radio", { name: "Text (.txt)" }));
  fireEvent.click(screen.getByRole("button", { name: "Create" }));
  await waitFor(() => expect(made(calls)).toHaveLength(2));
});

test("the offered name is free; a taken or invalid one says so and isn't made", async () => {
  const { calls, field } = await opened(["New file.docx", "new FILE (2).txt", "b.txt"]);
  // Free for every type, whatever the case.
  expect(field.value).toBe("New file (3)");

  for (const [text, why] of [
    ["B.TXT", "There's already an item named “B.TXT” here."],
    ["a?b", /can't contain “\?”/],
    ["NUL", /keeps for a device/],
    ["", "Type a name."],
  ] as const) {
    type(field, text);
    expect(screen.getByText(why)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Create" })).toBeDisabled();
    enter(field);
  }
  expect(made(calls)).toEqual([]);
});

test("a file the folder refuses keeps the window open with why, and Enter tries again", async () => {
  let denied = true;
  const { calls, field } = await opened(["a.txt"], () => {
    const error: JerryError = { code: "AccessDenied", path: String.raw`C:\Work` } as JerryError;
    return denied ? error : undefined;
  });
  type(field, "b");
  enter(field);
  await screen.findByText("You don't have permission to access “Work”. Enter tries again.");

  denied = false;
  enter(field);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(made(calls)).toEqual(["b.txt", "b.txt"]);
});
