import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import type { TransferEnded, TransferJob, TransferList, TransferState } from "../../ipc";
import { resetTransfers, syncTransfers } from "../../stores/transfers";
import {
  endedNotification,
  newlyStopped,
  stoppedNotification,
  syncTransferNotifications,
} from "./notify";

const MB = 1024 * 1024;

const running: TransferState = { kind: "running" };
const done: TransferState = { kind: "done" };
const gone: TransferState = {
  kind: "waiting",
  error: { code: "DeviceGone", path: null },
  ready: false,
};

function job(id: number, state: TransferState, overrides: Partial<TransferJob> = {}): TransferJob {
  return {
    id,
    kind: "copy",
    state,
    source: String.raw`C:\Projects\BMW\ნახაზები`,
    sources: 214,
    destination: String.raw`D:\Archive\_BMW`,
    undoing: false,
    progress: {
      id,
      phase: "working",
      file: null,
      filesDone: 0,
      filesTotal: 214,
      bytesDone: 0,
      bytesTotal: 100 * MB,
      speed: 0,
      failed: 0,
    },
    ...overrides,
  };
}

function ended(id: number, overrides: Partial<TransferEnded> = {}): TransferEnded {
  return {
    id,
    state: done,
    files: 211,
    folders: 3,
    bytes: 90 * MB,
    skipped: 0,
    history: null,
    failed: [],
    ...overrides,
  };
}

const inUse = {
  source: String.raw`C:\Projects\BMW\ნახაზები\ELV-010.dwg`,
  target: String.raw`D:\Archive\_BMW\ELV-010.dwg`,
  error: { code: "InUse", path: null, params: { app: null } },
  copied: false,
} as const;

afterEach(() => {
  resetTransfers();
});

test("a transfer that did everything says where it went", () => {
  expect(endedNotification(ended(1), job(1, done))).toEqual({
    title: "Copy finished",
    body: "211 files copied to _BMW",
  });
  const move = job(1, done, { kind: "move" });
  expect(endedNotification(ended(1, { files: 1 }), move)).toEqual({
    title: "Move finished",
    body: "1 file moved to _BMW",
  });
  expect(endedNotification(ended(1, { files: 0, folders: 1 }), move)?.body).toBe(
    "1 folder moved to _BMW",
  );
  expect(endedNotification(ended(1, { files: 0, folders: 0 }), job(1, done))?.body).toBe(
    "Nothing copied to _BMW",
  );
});

test("one with failed items, or that couldn't start, says what the panel says", () => {
  expect(endedNotification(ended(1, { failed: [inUse] }), job(1, done))).toEqual({
    title: "1 file could not be copied",
    body: "211 files copied to _BMW",
  });
  const failed: TransferState = { kind: "failed", error: { code: "NotFound", path: null } };
  const text = endedNotification(ended(1, { state: failed, files: 0 }), job(1, failed));
  expect(text?.title).toBe("Couldn't copy 214 items to _BMW");
  expect(text?.body).toMatch(/couldn't be found/);
});

test("a cancelled transfer says nothing", () => {
  const cancelled: TransferState = { kind: "cancelled" };
  expect(endedNotification(ended(1, { state: cancelled }), job(1, cancelled))).toBeUndefined();
});

test("a transfer that stopped says why", () => {
  expect(stoppedNotification(job(1, gone, { kind: "move" }))).toEqual({
    title: "Move stopped",
    body: "The drive or network location is no longer available.",
  });
  expect(stoppedNotification(job(1, running))).toBeUndefined();
});

test("only a job that just began to wait counts as stopped", () => {
  const before: TransferList = { generation: 1, jobs: [job(1, running), job(2, gone)] };
  const after: TransferList = {
    generation: 2,
    jobs: [job(1, gone), job(2, gone), job(3, running)],
  };
  expect(newlyStopped(before, after).map((each) => each.id)).toEqual([1]);
  expect(newlyStopped(after, after)).toEqual([]);
});

/** A fake core that records `transfer_toast` calls. */
function fakeCore(): unknown[] {
  const calls: unknown[] = [];
  mockIPC(
    (cmd, args) => {
      if (cmd === "transfer_toast") {
        calls.push(args);
      }
      return cmd === "transfer_list" ? { generation: 0, jobs: [] } : null;
    },
    { shouldMockEvents: true },
  );
  return calls;
}

test("every end and stop this window hears goes to the core, with its text", async () => {
  const calls = fakeCore();
  const stopTransfers = syncTransfers();
  const stop = syncTransferNotifications();
  await act(() => emit("transfer:changed", { generation: 1, jobs: [job(1, running)] }));
  await act(() => emit("transfer:ended", ended(1)));
  expect(calls).toEqual([
    { job: 1, reason: "ended", title: "Copy finished", body: "211 files copied to _BMW" },
  ]);

  calls.length = 0;
  await act(() => emit("transfer:changed", { generation: 2, jobs: [job(2, running)] }));
  await act(() => emit("transfer:changed", { generation: 3, jobs: [job(2, gone)] }));
  await act(() => emit("transfer:progress", [{ ...job(2, gone).progress, bytesDone: MB }]));
  expect(calls).toEqual([
    {
      job: 2,
      reason: "stopped",
      title: "Copy stopped",
      body: "The drive or network location is no longer available.",
    },
  ]);

  calls.length = 0;
  stop();
  await act(() => emit("transfer:ended", ended(2)));
  expect(calls).toEqual([]);
  stopTransfers();
});
