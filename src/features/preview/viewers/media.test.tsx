import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import AudioViewer from "./AudioViewer";
import VideoViewer from "./VideoViewer";
import { fakeAsset } from "./viewers.testing";

const props = { url: "http://asset.localhost/preview-1", stage: "h-8", cover: <i>thumbnail</i> };
// jsdom plays nothing.
const load = vi.fn();

beforeEach(() => {
  vi.spyOn(HTMLMediaElement.prototype, "load").mockImplementation(load);
});
afterEach(() => {
  // The players let go of their files while `load` is still stood in for.
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  load.mockClear();
});

const player = (name: string) => screen.getByLabelText<HTMLMediaElement>(name);

/** The player has read the file's head: a picture `width` wide, or none. */
function metadata(video: HTMLMediaElement, width: number, height: number) {
  Object.defineProperties(video, {
    videoWidth: { value: width },
    videoHeight: { value: height },
  });
  fireEvent.loadedMetadata(video);
}

test("a video plays on request, with its size known from the file", () => {
  const onDetails = vi.fn();
  render(<VideoViewer {...props} name="clip.mp4" onFail={vi.fn()} onDetails={onDetails} />);
  const video = player("clip.mp4");
  expect(video).toHaveAttribute("src", props.url);
  expect(video).toHaveAttribute("controls");
  expect(video).not.toHaveAttribute("autoplay");
  expect(video).toHaveAttribute("preload", "metadata");
  expect(screen.getByText("thumbnail")).toBeInTheDocument();

  metadata(video, 1280, 720);
  expect(onDetails).toHaveBeenCalledWith({ width: 1280, height: 720 });
  fireEvent.loadedData(video);
  expect(screen.queryByText("thumbnail")).toBeNull();
});

test("a video without a decoder for its picture plays its sound, and says so", () => {
  render(<VideoViewer {...props} name="hevc.mp4" onFail={vi.fn()} />);
  metadata(player("hevc.mp4"), 0, 0);
  expect(screen.getByText("Only this video's sound can be played here")).toBeInTheDocument();
  expect(screen.getByText("thumbnail")).toBeInTheDocument();
  expect(player("hevc.mp4").tagName).toBe("AUDIO");
  expect(player("hevc.mp4")).toHaveAttribute("src", props.url);
});

test("a sound plays under its cover", () => {
  render(<AudioViewer {...props} name="song.mp3" onFail={vi.fn()} />);
  fireEvent.loadedMetadata(player("song.mp3"));
  expect(player("song.mp3")).toHaveAttribute("controls");
  expect(screen.getByText("thumbnail")).toBeInTheDocument();
});

test("a player that goes lets go of its file", () => {
  const { unmount } = render(<VideoViewer {...props} name="clip.mp4" onFail={vi.fn()} />);
  const video = player("clip.mp4");
  load.mockClear();
  unmount();
  expect(video).not.toHaveAttribute("src");
  expect(load).toHaveBeenCalledOnce();
});

test("one that can't be played says why", async () => {
  const onFail = vi.fn();
  fakeAsset({ refuses: 423 });
  render(<AudioViewer {...props} name="song.mp3" onFail={onFail} />);
  fireEvent.error(player("song.mp3"));
  await waitFor(() => expect(onFail).toHaveBeenCalledWith("inUse"));
});
