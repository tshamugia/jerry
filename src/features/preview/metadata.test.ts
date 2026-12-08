import { expect, test } from "vitest";
import type { PreviewProperties } from "../../ipc";
import { metadataRows, type PreviewEntry, typeLine } from "./metadata";

const modified = new Date(2026, 10, 30, 14, 5).getTime();
const created = new Date(2026, 9, 2, 9, 0).getTime();

const pdf: PreviewEntry = {
  name: "ELV-001 LAN Layout GF Rev C.pdf",
  folder: false,
  size: 2_516_582,
  created,
  modified,
  location: String.raw`D:\Projects\BMW`,
};

const shell: PreviewProperties = {
  typeText: "PDF Document",
  width: null,
  height: null,
  pages: 4,
  title: "LAN layout, ground floor",
  authors: ["T. Shamugia", "Insta"],
  tags: ["BMW", "ELV"],
};

const rows = (entry: PreviewEntry, properties?: PreviewProperties, format = "DD.MM.YYYY") =>
  Object.fromEntries(metadataRows(entry, properties, format).map((row) => [row.label, row.value]));

test("a file's details: the listing's at once, the Shell's once they are in", () => {
  expect(rows(pdf)).toEqual({
    Size: "2.4 MB (2,516,582 bytes)",
    Created: "02.10.2026 09:00",
    Modified: "30.11.2026 14:05",
    Location: String.raw`D:\Projects\BMW`,
  });
  expect(metadataRows(pdf, shell, "DD.MM.YYYY").map((row) => row.label)).toEqual([
    "Size",
    "Pages",
    "Title",
    "Author",
    "Created",
    "Modified",
    "Location",
    "Tags",
  ]);
  expect(rows(pdf, shell)).toMatchObject({
    Pages: "4",
    Title: "LAN layout, ground floor",
    Author: "T. Shamugia, Insta",
    Tags: "BMW, ELV",
  });
});

test("a picture has its size in pixels; under a KB the size is in bytes alone", () => {
  const photo = { ...pdf, name: "ფოტო.jpg", size: 3_145_728 };
  const pixels = {
    ...shell,
    pages: null,
    title: null,
    authors: [],
    tags: [],
    width: 4032,
    height: 3024,
  };
  expect(rows(photo, pixels)).toMatchObject({
    Size: "3 MB (3,145,728 bytes)",
    Dimensions: "4,032 × 3,024",
  });
  expect(rows(photo, pixels)).not.toHaveProperty("Tags");
  expect(rows({ ...photo, size: 1 })).toMatchObject({ Size: "1 byte" });
  expect(rows({ ...photo, size: 1023 })).toMatchObject({ Size: "1,023 bytes" });
});

test("a folder has no size, and dates follow the Date format setting", () => {
  const folder = { ...pdf, name: "Drawings", folder: true, size: 0 };
  expect(rows(folder, undefined, "YYYY-MM-DD")).toEqual({
    Created: "2026-10-02 09:00",
    Modified: "2026-11-30 14:05",
    Location: String.raw`D:\Projects\BMW`,
  });
  // No time recorded: no row.
  expect(rows({ ...folder, created: -11_644_473_600_000 })).not.toHaveProperty("Created");
});

test("the line under the name: Windows' type name once the Shell has given it", () => {
  expect(typeLine(pdf, undefined)).toBe("PDF File · 2.4 MB");
  expect(typeLine(pdf, shell)).toBe("PDF Document · 2.4 MB");
  expect(typeLine({ ...pdf, name: "Drawings", folder: true }, undefined)).toBe("File folder");
});
