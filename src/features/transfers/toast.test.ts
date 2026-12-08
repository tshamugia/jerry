import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, test } from "vitest";
import type { TransferEnded, TransferJob, TransferState } from "../../ipc";
import { useToasts } from "../../stores/toasts";
import { resetTransfers, useTransfers } from "../../stores/transfers";
import { finishedToast, route, syncTransferToasts } from "./toast";

const destination = String.raw`C:\Users\TS\OneDrive\PROJECTS\BMW\04_Issued`;

function job(overrides: Partial<TransferJob> = {}): TransferJob {
  return {
    id: 1,
    kind: "copy",
    state: { kind: "running" },
    source: String.raw`C:\Projects\BMW\Drawings`,
    sources: 12,
    destination,
    progress: {
      id: 1,
      phase: "working",
      file: null,
      filesDone: 12,
      filesTotal: 12,
      bytesDone: 0,
      bytesTotal: 0,
      speed: 0,
      failed: 0,
    },
    ...overrides,
  };
}

function ended(overrides: Partial<TransferEnded> = {}): TransferEnded {
  return {
    id: 1,
    state: { kind: "done" },
    files: 12,
    folders: 0,
    bytes: 1024,
    skipped: 0,
    failed: [],
    ...overrides,
  };
}

describe("finishedToast", () => {
  test("a copy that did everything: the design's toast, with the whole path in its tooltip", () => {
    expect(finishedToast(ended(), job())).toEqual({
      tone: "success",
      title: "Copied 12 files",
      detail: "to OneDrive › PROJECTS › BMW › 04_Issued",
      detailHint: destination,
    });
  });

  test("a move, one file, a folder with nothing in it, and names that were taken", () => {
    const move = job({ kind: "move", destination: String.raw`D:\Archive` });
    expect(finishedToast(ended({ files: 1 }), move)).toMatchObject({
      title: "Moved 1 file",
      detail: "to D: › Archive",
    });
    expect(finishedToast(ended({ files: 0, folders: 1 }), move)?.title).toBe("Moved 1 folder");
    expect(finishedToast(ended({ files: 10, skipped: 2 }), job())?.detail).toBe(
      "to OneDrive › PROJECTS › BMW › 04_Issued · 2 skipped",
    );
    expect(finishedToast(ended({ files: 0, skipped: 3 }), job())?.title).toBe("Nothing copied");
  });

  test("no toast where the panel's summary speaks, or nothing was done", () => {
    const failure = {
      source: String.raw`C:\a.dwg`,
      target: String.raw`D:\a.dwg`,
      error: { code: "InUse", params: { app: "AutoCAD" }, path: null },
      copied: false,
    } as const;
    const failed: TransferState = { kind: "failed", error: { code: "IntoItself", path: null } };
    expect(finishedToast(ended({ failed: [failure] }), job())).toBeUndefined();
    expect(finishedToast(ended({ state: failed }), job())).toBeUndefined();
    expect(finishedToast(ended({ state: { kind: "cancelled" } }), job())).toBeUndefined();
    expect(finishedToast(ended(), undefined)).toBeUndefined();
  });

  test("it has no Undo until #56 gives it one", () => {
    expect(finishedToast(ended(), job())?.action).toBeUndefined();
  });
});

test("route keeps a destination's last folders", () => {
  expect(route("D:\\")).toBe("D:");
  expect(route(String.raw`\\INSTA-NAS01\Projects\BMW\_Archive`)).toBe(
    "INSTA-NAS01 › Projects › BMW › _Archive",
  );
  expect(route(String.raw`C:\ქართული\ფოლდერი`)).toBe("C: › ქართული › ფოლდერი");
});

afterEach(() => {
  resetTransfers();
  useToasts.setState({ toasts: [] });
});

test("a job this window hears end well shows its toast", async () => {
  mockIPC(() => null, { shouldMockEvents: true });
  const stop = syncTransferToasts();
  try {
    useTransfers.setState({ list: { generation: 1, jobs: [job()] } });
    await waitFor(async () => {
      await act(() => emit("transfer:ended", ended()));
      expect(useToasts.getState().toasts).toHaveLength(1);
    });
    expect(useToasts.getState().toasts[0]).toMatchObject({
      title: "Copied 12 files",
      tone: "success",
    });
  } finally {
    stop();
  }
});
