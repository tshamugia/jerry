import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { fakeBoxes } from "../../../ui/useBoxSize.testing";
import ImageViewer from "./ImageViewer";
import type { ViewerProps } from "./viewers";
import { fakeAsset } from "./viewers.testing";

const URL = "http://asset.localhost/preview-1";
let boxes: ReturnType<typeof fakeBoxes>;

beforeEach(() => {
  boxes = fakeBoxes({ width: 200, height: 100 });
});
afterEach(() => vi.unstubAllGlobals());

function show(name: string, props: Partial<ViewerProps> = {}) {
  const onFail = vi.fn();
  const onDetails = vi.fn();
  const { container } = render(
    <ImageViewer
      url={URL}
      name={name}
      stage="h-8"
      cover={<i>thumbnail</i>}
      onFail={onFail}
      onDetails={onDetails}
      {...props}
    />,
  );
  return { container, onFail, onDetails, image: screen.getByAltText<HTMLImageElement>(name) };
}

/** The image has loaded, `width` by `height` pixels. */
function load(image: HTMLImageElement, width: number, height: number) {
  Object.defineProperties(image, {
    naturalWidth: { value: width },
    naturalHeight: { value: height },
  });
  fireEvent.load(image);
}

const zoomButton = (name: string) => screen.getByRole("button", { name });

test("an image fits the stage once it has loaded; its thumbnail shows until then", () => {
  const { image, onDetails } = show("ფოტო.jpg");
  boxes.measure();
  expect(image).toHaveAttribute("src", URL);
  expect(image).toHaveClass("invisible");
  expect(screen.getByText("thumbnail")).toBeInTheDocument();

  load(image, 400, 400);
  expect(image).not.toHaveClass("invisible");
  expect(screen.queryByText("thumbnail")).toBeNull();
  expect(image).toHaveStyle({ width: "100px", height: "100px" });
  expect(screen.getByText("25%")).toBeInTheDocument();
  expect(onDetails).toHaveBeenCalledWith({ width: 400, height: 400 });
});

test("an image that loads before the stage is measured never shows at its full size", () => {
  const { image } = show("huge.jpg");
  load(image, 12_000, 9_000);
  expect(image).toHaveClass("invisible");
  expect(image.style.width).toBe("");
  expect(screen.queryByText("100%")).toBeNull();

  boxes.measure();
  expect(image).not.toHaveClass("invisible");
  expect(image).toHaveStyle({ height: "100px" });
});

test("the buttons, a double click and Ctrl+wheel zoom; what fits can't be made smaller", () => {
  const { image } = show("photo.jpg");
  boxes.measure();
  load(image, 400, 400);
  expect(zoomButton("Zoom out")).toBeDisabled();

  fireEvent.click(zoomButton("Zoom in"));
  expect(screen.getByText("38%")).toBeInTheDocument();
  fireEvent.click(zoomButton("Zoom out"));
  expect(screen.getByText("25%")).toBeInTheDocument();

  fireEvent.doubleClick(image);
  expect(screen.getByText("100%")).toBeInTheDocument();
  expect(image).toHaveStyle({ width: "400px" });
  fireEvent.click(screen.getByText("100%"));
  expect(screen.getByText("25%")).toBeInTheDocument();

  fireEvent.wheel(image, { deltaY: -100, ctrlKey: true });
  expect(screen.getByText("31%")).toBeInTheDocument();
  // The wheel alone scrolls.
  expect(fireEvent.wheel(image, { deltaY: -100 })).toBe(true);
  expect(screen.getByText("31%")).toBeInTheDocument();
});

test("an image that fits follows the stage; one the user zoomed keeps its zoom", () => {
  const { image } = show("photo.jpg");
  boxes.measure();
  load(image, 400, 400);
  boxes.resize({ width: 300, height: 200 });
  expect(screen.getByText("50%")).toBeInTheDocument();
  fireEvent.doubleClick(image);
  boxes.resize({ width: 200, height: 100 });
  expect(screen.getByText("100%")).toBeInTheDocument();
});

test("an SVG is only ever an <img>, so its scripts don't run; its size says nothing", () => {
  const { container, image, onDetails } = show("ლოგო.svg");
  boxes.measure();
  load(image, 0, 0);
  expect(image.tagName).toBe("IMG");
  expect(image).toHaveAttribute("src", URL);
  // Nothing that would open it as a document, or put its markup into Jerry's own page.
  expect(container.querySelector("iframe, object, embed, frame, script")).toBeNull();
  expect(container.innerHTML).not.toContain("data:");
  expect(onDetails).not.toHaveBeenCalled();
  // Without a size of its own it fills the stage.
  expect(image).toHaveStyle({ width: "200px", height: "100px" });
});

test("one that doesn't load is asked about: damaged, unless the core won't serve it", async () => {
  const { file } = fakeAsset({});
  const { image, onFail } = show("broken.jpg");
  fireEvent.error(image);
  await waitFor(() => expect(onFail).toHaveBeenLastCalledWith("damaged"));
  file.refuses = 413;
  fireEvent.error(image);
  await waitFor(() => expect(onFail).toHaveBeenLastCalledWith("tooLarge"));
});
