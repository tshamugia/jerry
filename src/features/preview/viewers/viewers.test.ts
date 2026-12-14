import { expect, test } from "vitest";
import { extensionOf, viewerFor } from "./viewers";

const file = { folder: false, cloudOnly: false };
const kindOf = (name: string) => viewerFor({ ...file, name })?.kind;

test.each([
  ["image", ["photo.jpg", "photo.jpeg", "a.png", "a.gif", "a.webp", "a.svg", "a.bmp"]],
  ["pdf", ["ELV-001 LAN Layout GF Rev C.pdf"]],
  ["video", ["clip.mp4"]],
  ["audio", ["song.mp3", "voice.wav"]],
])("the %s viewer shows its types", (kind, names) => {
  for (const name of names) {
    expect([name, kindOf(name)]).toEqual([name, kind]);
  }
});

test("the last extension decides, whatever its case and whatever the name's script", () => {
  expect(kindOf("ნახაზი.PDF")).toBe("pdf");
  expect(kindOf("plan.pdf.JPG")).toBe("image");
  expect(kindOf("plan.pdf.jerrypart")).toBeUndefined();
});

test("a type without a viewer has none: its thumbnail shows alone", () => {
  for (const name of ["plan.dwg", "notes.txt", "pdf", "README", "", "name."]) {
    expect([name, kindOf(name)]).toEqual([name, undefined]);
  }
});

test("a folder has no viewer, and neither has a file that is only in the cloud", () => {
  expect(viewerFor({ name: "Scans.pdf", folder: true, cloudOnly: false })).toBeUndefined();
  // Showing it would download it.
  for (const name of ["plan.pdf", "photo.jpg", "clip.mp4", "song.mp3"]) {
    expect(viewerFor({ name, folder: false, cloudOnly: true })).toBeUndefined();
  }
});

test("a name's extension", () => {
  expect(extensionOf("A.B.Svg")).toBe("svg");
  expect(extensionOf(".pdf")).toBe("pdf");
  expect(extensionOf("none")).toBe("");
});
