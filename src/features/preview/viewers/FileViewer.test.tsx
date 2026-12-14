import { act, fireEvent, render, screen } from "@testing-library/react";
import { type ComponentType, lazy } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { FileViewer } from "./FileViewer";
import type { Viewer, ViewerProps, ViewFailure } from "./viewers";

const cover = <img alt="thumbnail" />;
const thumbnail = () => screen.queryByAltText("thumbnail");

/** The props the test viewer was last shown with. */
const shown = vi.fn<(props: ViewerProps) => void>();

/** Shows its file's URL, until the test has it fail. */
function TestViewer(props: ViewerProps) {
  shown(props);
  return <b>{`file at ${props.url}`}</b>;
}

function Broken(): never {
  throw new Error("broken viewer");
}

const viewerOf = (component: ComponentType<ViewerProps>): Viewer => ({
  kind: "image",
  extensions: [],
  controls: true,
  Component: lazy(async () => ({ default: component })),
});
const fail = (why: ViewFailure) => act(() => shown.mock.lastCall?.[0].onFail(why));

const show = (viewer: Viewer | undefined, url: string | undefined, note?: string) => (
  <FileViewer viewer={viewer} url={url} name="file" stage="h-8" cover={cover} note={note} />
);

afterEach(() => vi.restoreAllMocks());

test("the thumbnail shows until the core serves the file and its viewer is there", async () => {
  const viewer = viewerOf(TestViewer);
  const { rerender } = render(show(viewer, undefined));
  expect(thumbnail()).toBeInTheDocument();
  rerender(show(viewer, "asset/1"));
  expect(thumbnail()).toBeInTheDocument();
  expect(await screen.findByText("file at asset/1")).toBeInTheDocument();
});

test("a file without a viewer keeps its thumbnail and its note", () => {
  render(show(undefined, "asset/1", "This file is only in the cloud"));
  expect(thumbnail()).toBeInTheDocument();
  expect(screen.getByText("This file is only in the cloud")).toBeInTheDocument();
  expect(screen.queryByRole("status")).toBeNull();
});

test("a file that can't be shown goes back to its thumbnail, says why, and can be retried", async () => {
  const viewer = viewerOf(TestViewer);
  render(show(viewer, "asset/1"));
  await screen.findByText("file at asset/1");

  fail("inUse");
  expect(thumbnail()).toBeInTheDocument();
  expect(screen.getByRole("status")).toHaveTextContent("Another program is using this file.");
  expect(screen.queryByText("file at asset/1")).toBeNull();

  shown.mockClear();
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  expect(screen.getByText("file at asset/1")).toBeInTheDocument();
  expect(shown).toHaveBeenCalled();
  expect(screen.queryByRole("status")).toBeNull();
});

test.each<[ViewFailure, string]>([
  ["password", "This PDF needs a password. Open it to read it."],
  ["tooLarge", "This file is too large to preview. Open it to see it."],
])("trying again can't help with %s, so it isn't offered", async (why, text) => {
  const viewer = viewerOf(TestViewer);
  render(show(viewer, "asset/1"));
  await screen.findByText("file at asset/1");
  fail(why);
  expect(screen.getByRole("status")).toHaveTextContent(text);
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
});

test("one file's failure isn't the next one's", async () => {
  const viewer = viewerOf(TestViewer);
  const { rerender } = render(show(viewer, "asset/1"));
  await screen.findByText("file at asset/1");
  fail("damaged");
  rerender(show(viewer, "asset/2"));
  expect(screen.getByText("file at asset/2")).toBeInTheDocument();
  expect(screen.queryByRole("status")).toBeNull();
});

test("a viewer that throws fails its file, not the window", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  render(show(viewerOf(Broken), "asset/1"));
  expect(await screen.findByRole("status")).toHaveTextContent("Jerry can't show this file.");
  expect(thumbnail()).toBeInTheDocument();
});
