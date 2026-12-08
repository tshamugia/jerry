import type { JerryError } from "../ipc";

/**
 * The English text for an error from the core: what went wrong, naming the file when the error
 * has one. The only place error codes become text (CLAUDE.md, architecture rule 5).
 */
export function errorText(error: JerryError): string {
  const name = error.path === null ? undefined : quoted(fileName(error.path));
  switch (error.code) {
    case "AccessDenied":
      return name
        ? `You don't have permission to access ${name}.`
        : "You don't have permission to do this.";
    case "NotFound":
      return name
        ? `${name} couldn't be found. It may have been moved or deleted.`
        : "The file or folder couldn't be found. It may have been moved or deleted.";
    case "InUse": {
      const app = error.params.app ?? "another program";
      return `${name ?? "The file"} is open in ${app}. Close it there and try again.`;
    }
    case "NoSpace": {
      const { needed, available } = error.params;
      const drive = error.path === null ? undefined : driveOf(error.path);
      if (needed === null || available === null) {
        return drive ? `${drive} is full.` : "There isn't enough space on the drive.";
      }
      const sizes = `${sizeText(needed)} needed, ${sizeText(available)} free.`;
      return drive
        ? `${drive} doesn't have enough space: ${sizes}`
        : `There isn't enough space on the drive: ${sizes}`;
    }
    case "InvalidName":
      return name ? `${name} isn't a valid name here.` : "This name isn't valid here.";
    case "DeviceGone":
      return name
        ? `The drive or network location of ${name} is no longer available.`
        : "The drive or network location is no longer available.";
    case "NoRecycleBin":
      return name
        ? `${name} can't go to the Recycle Bin. Deleting it would be permanent.`
        : "This location has no Recycle Bin. Deleting here is permanent.";
    case "Cancelled":
      return "Cancelled.";
    case "IntoItself":
      return name
        ? `${name} can't be copied or moved into itself or a folder inside it. Choose another destination.`
        : "A folder can't be copied or moved into itself. Choose another destination.";
    case "Os":
      return name
        ? `Windows couldn't complete this for ${name} (${osCodeText(error.params.os)}).`
        : `Windows couldn't complete this (${osCodeText(error.params.os)}).`;
    case "Internal":
      return "Something went wrong in Jerry. Details are in the log.";
  }
}

/**
 * Why a folder couldn't be shown, for the file list: a refused folder in the PRD's words, the
 * rest as `errorText` says it.
 */
export function folderErrorText(error: JerryError): string {
  return error.code === "AccessDenied"
    ? "You don't have permission to open this folder."
    : errorText(error);
}

/** A next step for an error: a button that every error message offers one of. */
export type NextStep = "retry" | "showInExplorer" | "skip";

/**
 * What the user can do about `error` (PRD «შეცდომები…»), best first; each place offers those it
 * can. Retry once the cause is gone (the program closed, space freed, the drive back), Show in
 * Explorer where Windows refused something on an item that is there (Explorer can ask for
 * access), Skip to leave the item as it is. A file another program holds gets no Show in
 * Explorer, as in the PRD: Explorer's shell extensions read the file it selects, and one that
 * can't (Office's, 08.12.2026) took Explorer and the taskbar down with it.
 */
export function nextSteps(error: JerryError): NextStep[] {
  switch (error.code) {
    case "AccessDenied":
      return ["showInExplorer", "retry", "skip"];
    case "Os":
      return ["retry", "showInExplorer", "skip"];
    case "InUse":
    case "NoSpace":
    case "DeviceGone":
    case "Internal":
      return ["retry", "skip"];
    case "NotFound":
    case "InvalidName":
    case "NoRecycleBin":
    case "IntoItself":
      return ["skip"];
    case "Cancelled":
      return [];
  }
}

/** The next steps' buttons, and what comes of them. */
export const errorStrings = {
  retry: "Retry",
  skip: "Skip",
  showInExplorer: "Show in Explorer",
  /** Skip, in a folder that couldn't be opened: back to the one before. */
  goBack: "Go back",
  /** Show in Explorer failed; the reason follows. */
  cantShow: "Couldn't show it in Explorer",
} as const;

/** The drive a path is on, as Explorer names it: `D:`, or `\\server\share` for a share. */
export function driveOf(path: string): string {
  const drive = /^[A-Za-z]:/.exec(path);
  if (drive) {
    return drive[0].toUpperCase();
  }
  const share = /^\\\\[^\\]+\\[^\\]+/.exec(path);
  return share ? share[0] : path;
}

/** The last part of a Windows path: `C:\Work\plan.dwg` → `plan.dwg`, `C:\` → `C:`. */
export function fileName(path: string): string {
  const trimmed = path.replace(/\\+$/, "");
  return trimmed.slice(trimmed.lastIndexOf("\\") + 1) || path;
}

function quoted(name: string): string {
  return `“${name}”`;
}

/** Win32 codes in decimal (`error 5`), `HRESULT`s in hex (`error 0x80270064`). */
function osCodeText(code: number): string {
  return code >= 0x8000_0000 ? `error 0x${code.toString(16).toUpperCase()}` : `error ${code}`;
}

const SIZE_UNITS = ["bytes", "KB", "MB", "GB", "TB", "PB"] as const;
const sizeNumber = new Intl.NumberFormat("en-US", { maximumFractionDigits: 1 });

/** A size the way Explorer shows free space: 1024-based, one decimal (`12.5 GB`). */
export function sizeText(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < SIZE_UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${sizeNumber.format(value)} ${SIZE_UNITS[unit]}`;
}
