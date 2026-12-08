import { commands } from "./bindings";
import { pageLoad, protocolUrl } from "./protocol";

/**
 * The preview panel's file (#69). `openPreview` makes an entry this window's preview: the core
 * then serves that one file, and no other, on the asset protocol (`src-tauri/src/asset.rs`), at
 * `previewAssetUrl(token)`; `closePreview` serves none. The core keeps its path: the UI only
 * ever holds the token.
 *
 * The two go to the core one after another, in the order the UI made them: invokes run on the
 * core's threads at the same time, and a close that overtook the next open would leave the
 * preview without its file. `previewProperties` (Shell properties, which can take a while) runs
 * on its own.
 */

let queue: Promise<unknown> = Promise.resolve();

function inOrder<T>(call: () => Promise<T>): Promise<T> {
  const next = queue.then(call, call);
  queue = next.catch(() => undefined);
  return next;
}

/**
 * Makes entry `entry` of listing `listing` this window's preview. Its asset token, or null for
 * a folder or a cloud-only file, whose content the asset protocol never serves.
 */
export function openPreview(listing: number, entry: number) {
  return inOrder(() => commands.previewOpen(listing, entry));
}

/** This window has no preview: the asset protocol serves nothing. */
export function closePreview() {
  return inOrder(() => commands.previewClose());
}

/** The URL the file in preview is served at, by the token `openPreview` gave. */
export function previewAssetUrl(token: number): string {
  return `${protocolUrl("asset", String(token))}?v=${pageLoad}`;
}
