import type { ViewFailure } from "./viewers";

/** What the asset protocol's answers mean (`src-tauri/src/asset.rs`). */
const BY_STATUS: Record<number, ViewFailure> = {
  403: "accessDenied",
  404: "notFound",
  413: "tooLarge",
  423: "inUse",
};

/** The reason a failed answer of the asset protocol gives. */
export function failureOf(status: number): ViewFailure {
  return BY_STATUS[status] ?? "unreadable";
}

/**
 * Why the file at `url` couldn't be shown. An `<img>` or a `<video>` says only that it failed:
 * the core is asked again, without the content. A file it can serve is one the viewer can't read.
 */
export async function whyFailed(url: string): Promise<ViewFailure> {
  try {
    const answer = await fetch(url, { method: "HEAD" });
    return answer.ok ? "damaged" : failureOf(answer.status);
  } catch {
    return "unreadable";
  }
}
