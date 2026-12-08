import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MAX_TOASTS, showToast, TOAST_MS, useToasts } from "../stores/toasts";
import { Toasts } from "./Toasts";

afterEach(() => {
  vi.useRealTimers();
  useToasts.setState({ toasts: [] });
});

test("a finished transfer's toast: the title, its action in accent, where it went, dismiss", () => {
  const undo = vi.fn();
  render(<Toasts />);
  act(() => {
    showToast({
      tone: "success",
      title: "Copied 12 files",
      detail: "to OneDrive › PROJECTS › BMW › 04_Issued",
      detailHint: String.raw`C:\Users\TS\OneDrive\PROJECTS\BMW\04_Issued`,
      action: { label: "Undo", run: undo },
    });
  });
  const toast = screen.getByRole("status");
  expect(toast).toHaveTextContent("Copied 12 files · Undo");
  expect(screen.getByText("to OneDrive › PROJECTS › BMW › 04_Issued")).toHaveAttribute(
    "title",
    String.raw`C:\Users\TS\OneDrive\PROJECTS\BMW\04_Issued`,
  );

  fireEvent.click(screen.getByRole("button", { name: "Undo" }));
  expect(undo).toHaveBeenCalledOnce();
  expect(screen.queryByRole("status")).toBeNull();
});

test("without an action the title stands alone; a failure is heard at once", () => {
  render(<Toasts />);
  act(() => {
    showToast({ title: "Couldn't show it in Explorer", detail: "Access denied", tone: "error" });
  });
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn't show it in Explorer");
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();

  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByRole("alert")).toBeNull();
});

test("toasts go by themselves, and only the newest few show", () => {
  vi.useFakeTimers();
  render(<Toasts />);
  act(() => {
    for (let n = 1; n <= MAX_TOASTS + 1; n++) {
      showToast({ title: `Toast ${n}` });
    }
  });
  expect(screen.getAllByRole("status")).toHaveLength(MAX_TOASTS);
  expect(screen.queryByText("Toast 1")).toBeNull();

  act(() => vi.advanceTimersByTime(TOAST_MS));
  expect(screen.queryAllByRole("status")).toHaveLength(0);
});
