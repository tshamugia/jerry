import { failureOf } from "./failure";
import type { ViewFailure } from "./viewers";

/** Reading the file failed: `why` is what the user is told. */
export class FileReadError extends Error {
  constructor(readonly why: ViewFailure) {
    super(`the file couldn't be read: ${why}`);
  }
}

/** Bytes of a file, and how long the whole file is. */
export interface FileRange {
  bytes: Uint8Array<ArrayBuffer>;
  total: number;
}

/**
 * Bytes `begin` to `end` (not included) of the file at `url`, fewer past its end. The core
 * answers a few MB per request at most (`asset.rs`), so a long range takes several.
 */
export async function readRange(
  url: string,
  begin: number,
  end: number,
  signal: AbortSignal,
): Promise<FileRange> {
  const parts: Uint8Array<ArrayBuffer>[] = [];
  let at = begin;
  let total = end;
  while (at < Math.min(end, total)) {
    const answer = await fetch(url, { headers: { Range: `bytes=${at}-${end - 1}` }, signal });
    if (!answer.ok) {
      throw new FileReadError(answer.status === 416 ? "damaged" : failureOf(answer.status));
    }
    const bytes = new Uint8Array(await answer.arrayBuffer());
    const length = totalOf(answer, at + bytes.length);
    if (bytes.length === 0 || (at > begin && length !== total)) {
      // The file changed while it was read.
      throw new FileReadError("unreadable");
    }
    parts.push(bytes);
    at += bytes.length;
    total = length;
  }
  return { bytes: joined(parts), total };
}

/** The file's length, from `Content-Range: bytes 0-99/1234`. */
function totalOf(answer: Response, read: number): number {
  const total = Number(answer.headers.get("Content-Range")?.split("/")[1]);
  return Number.isSafeInteger(total) && total > 0 ? total : read;
}

function joined(parts: Uint8Array<ArrayBuffer>[]): Uint8Array<ArrayBuffer> {
  const [first] = parts;
  if (first && parts.length === 1) {
    return first;
  }
  const bytes = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  let at = 0;
  for (const part of parts) {
    bytes.set(part, at);
    at += part.length;
  }
  return bytes;
}
