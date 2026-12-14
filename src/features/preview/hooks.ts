import { useEffect, useRef, useState } from "react";
import { create } from "zustand";
import {
  closePreview,
  commands,
  openPreview,
  type PreviewProperties,
  previewAssetUrl,
} from "../../ipc";

/**
 * How long the selection must stay put before the preview reads the file (its thumbnail, Shell
 * properties and asset): holding an arrow key down moves through many files, and none of those
 * passed by is read.
 */
export const SETTLE_MS = 120;

/**
 * `key`, once it has stayed the same for `delay` ms. The first change after a quiet spell comes
 * through at once (a click, one arrow press); changes close after one another wait until they
 * stop.
 */
export function useSettled(key: string, delay = SETTLE_MS): string {
  const [settled, setSettled] = useState(key);
  const changed = useRef(Number.NEGATIVE_INFINITY);
  useEffect(() => {
    const now = performance.now();
    const quiet = now - changed.current >= delay;
    changed.current = now;
    if (quiet) {
      setSettled(key);
      return;
    }
    const timer = setTimeout(() => setSettled(key), delay);
    return () => clearTimeout(timer);
  }, [key, delay]);
  return settled;
}

/**
 * The file in preview (`file`: its listing, entry and version) and its asset token
 * (`openPreview`): the viewers show the file at `previewAssetUrl(token)`. The token is null while
 * the preview has no file the core serves: nothing selected, a folder, or a cloud-only file.
 */
export const usePreviewAsset = create<{ file: string; token: number | null }>(() => ({
  file: "",
  token: null,
}));

/**
 * Makes entry `entry` of listing `listing` the window's preview once the selection has settled
 * on it (`ready`), so the core serves that one file on the asset protocol, and no other (Tech PRD
 * «Preview»); none serves nothing. Ends the preview when the panel goes (Alt+P, a narrow window,
 * another tab).
 *
 * Gives the URL the file is served at, once it is. `version` stands for what is in the file and
 * where it is: when it changes (saved again, renamed, downloaded from the cloud) the file is
 * opened anew, at another URL, so a viewer never mixes two versions of it.
 */
export function usePreviewFile(
  listing: number | undefined,
  entry: number | undefined,
  version: string,
  ready: boolean,
): string | undefined {
  const file = `${listing}:${entry}:${version}`;
  useEffect(() => {
    if (!ready) {
      return;
    }
    let live = true;
    usePreviewAsset.setState({ file, token: null });
    if (listing === undefined || entry === undefined) {
      void closePreview();
      return;
    }
    void openPreview(listing, entry).then((result) => {
      if (live && result.status === "ok") {
        usePreviewAsset.setState({ token: result.data });
      }
    });
    return () => {
      live = false;
    };
  }, [listing, entry, file, ready]);

  useEffect(
    () => () => {
      usePreviewAsset.setState({ token: null });
      void closePreview();
    },
    [],
  );

  const token = usePreviewAsset((state) => (state.file === file ? state.token : null));
  return token === null ? undefined : previewAssetUrl(token);
}

/** What `previewProperties` gave for one file. */
interface Read {
  key: string;
  properties: PreviewProperties;
}

/**
 * The Shell properties of entry `entry` of listing `listing`, once the core has read them; read
 * again when the file changes (`modified`, `attributes`). Undefined until then, for a folder,
 * and when the Shell has none to give (a path too long for it, a hung property handler): the
 * panel shows what the listing has.
 */
export function usePreviewProperties(
  listing: number,
  entry: number,
  modified: number,
  attributes: number,
  wanted: boolean,
): PreviewProperties | undefined {
  const key = `${listing}:${entry}:${modified}:${attributes}`;
  const [read, setRead] = useState<Read>();
  useEffect(() => {
    if (!wanted) {
      return;
    }
    let live = true;
    void commands.previewProperties(listing, entry).then((result) => {
      if (live && result.status === "ok") {
        setRead({ key, properties: result.data });
      }
    });
    return () => {
      live = false;
    };
  }, [listing, entry, key, wanted]);
  return read?.key === key ? read.properties : undefined;
}
