import { vi } from "vitest";

/** A file as the asset protocol serves it (`src-tauri/src/asset.rs`), or why it doesn't. */
export interface ServedFile {
  bytes?: Uint8Array<ArrayBuffer>;
  /** The status it refuses with. */
  refuses?: number;
  /** The most it gives per answer. */
  most?: number;
}

/**
 * Serves `file` to `fetch`, with the Range requests it got in `asked`. Undone by
 * `vi.unstubAllGlobals`.
 */
export function fakeAsset(file: ServedFile) {
  const asked: string[] = [];
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit = {}) => {
    init.signal?.throwIfAborted();
    const range = new Headers(init.headers).get("Range");
    asked.push(init.method ?? range ?? "GET");
    const { bytes = new Uint8Array(), refuses, most = Number.POSITIVE_INFINITY } = file;
    if (refuses !== undefined) {
      return new Response(null, { status: refuses });
    }
    if (init.method === "HEAD") {
      return new Response(null);
    }
    const [begin = 0, last = 0] = (range ?? "").replace("bytes=", "").split("-").map(Number);
    if (begin >= bytes.length) {
      return new Response(null, { status: 416 });
    }
    const end = Math.min(last + 1, begin + most, bytes.length);
    return new Response(bytes.slice(begin, end), {
      status: 206,
      headers: { "Content-Range": `bytes ${begin}-${end - 1}/${bytes.length}` },
    });
  });
  return { asked, file };
}
