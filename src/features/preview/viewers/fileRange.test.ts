import { afterEach, expect, test, vi } from "vitest";
import { failureOf, whyFailed } from "./failure";
import { FileReadError, readRange } from "./fileRange";
import { fakeAsset } from "./viewers.testing";

const bytes = Uint8Array.from({ length: 100 }, (_, i) => i);
const { signal } = new AbortController();

afterEach(() => vi.unstubAllGlobals());

test("a range longer than one answer takes as many requests as it needs", async () => {
  const { asked } = fakeAsset({ bytes, most: 30 });
  expect(await readRange("asset", 10, 90, signal)).toEqual({
    bytes: bytes.slice(10, 90),
    total: 100,
  });
  expect(asked).toEqual(["bytes=10-89", "bytes=40-89", "bytes=70-89"]);
});

test("a range past the end gives what there is, and the file's length", async () => {
  const { asked } = fakeAsset({ bytes });
  expect(await readRange("asset", 0, 5000, signal)).toEqual({ bytes, total: 100 });
  expect(asked).toEqual(["bytes=0-4999"]);
});

test("a read that fails says why", async () => {
  const why = async (file: Parameters<typeof fakeAsset>[0]) => {
    fakeAsset(file);
    const error = await readRange("asset", 0, 50, signal).catch((e) => e);
    return error instanceof FileReadError ? error.why : error;
  };
  expect(await why({ refuses: 423 })).toBe("inUse");
  expect(await why({ refuses: 404 })).toBe("notFound");
  expect(await why({ refuses: 500 })).toBe("unreadable");
  // Nothing in it: 416.
  expect(await why({})).toBe("damaged");
});

test("a file that changes between two requests isn't mixed with itself", async () => {
  const { file } = fakeAsset({ bytes, most: 30 });
  const serve = globalThis.fetch;
  let answers = 0;
  vi.stubGlobal("fetch", (url: string, init: RequestInit) => {
    answers += 1;
    if (answers === 2) {
      file.bytes = bytes.slice(0, 80);
    }
    return serve(url, init);
  });
  await expect(readRange("asset", 0, 60, signal)).rejects.toThrow("unreadable");
});

test("what a viewer couldn't show: the core's reason, or the file is damaged", async () => {
  expect([403, 404, 413, 423, 500].map(failureOf)).toEqual([
    "accessDenied",
    "notFound",
    "tooLarge",
    "inUse",
    "unreadable",
  ]);
  const { asked, file } = fakeAsset({ bytes });
  expect(await whyFailed("asset")).toBe("damaged");
  file.refuses = 413;
  expect(await whyFailed("asset")).toBe("tooLarge");
  // Its content isn't read again for that.
  expect(asked).toEqual(["HEAD", "HEAD"]);
  vi.stubGlobal("fetch", async () => Promise.reject(new TypeError("Failed to fetch")));
  expect(await whyFailed("asset")).toBe("unreadable");
});
