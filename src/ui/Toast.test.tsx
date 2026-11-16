import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Button } from "./Button";
import { ToastProvider } from "./Toast";
import { useToast, type ToastInput } from "./toastContext";

function Trigger({ toast }: { toast: ToastInput }) {
  const toasts = useToast();
  return (
    <Button
      onClick={() => {
        toasts.push(toast);
      }}
    >
      Push
    </Button>
  );
}

function setup(toast: ToastInput) {
  return render(
    <ToastProvider>
      <Trigger toast={toast} />
    </ToastProvider>,
  );
}

afterEach(() => {
  vi.useRealTimers();
});

describe("Toast", () => {
  it("announces errors as alerts, with detail, and keeps them until dismissed", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
    setup({ tone: "error", message: "It broke", detail: "internal: boom" });
    await user.click(screen.getByRole("button", { name: "Push" }));

    expect(screen.getByRole("alert")).toHaveTextContent("It broke");
    expect(screen.getByRole("alert")).toHaveTextContent("internal: boom");

    act(() => {
      vi.advanceTimersByTime(60_000);
    });
    expect(screen.getByRole("alert")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Dismiss notification" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("dismisses other toasts after 6 seconds, unless the pointer is over them", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
    setup({ tone: "success", message: "Saved" });
    await user.click(screen.getByRole("button", { name: "Push" }));
    expect(screen.getByRole("status")).toHaveTextContent("Saved");

    await user.hover(screen.getByRole("status"));
    act(() => {
      vi.advanceTimersByTime(10_000);
    });
    expect(screen.getByRole("status")).toBeInTheDocument();

    await user.unhover(screen.getByRole("status"));
    act(() => {
      vi.advanceTimersByTime(6000);
    });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  describe("with an action", () => {
    const withAction = (onAction: () => void): ToastInput => ({
      tone: "success",
      message: "Applied 3 subtasks",
      action: { label: "Undo", onAction },
    });

    it("runs the action on click and closes the toast", async () => {
      const onAction = vi.fn();
      const user = userEvent.setup();
      setup(withAction(onAction));
      await user.click(screen.getByRole("button", { name: "Push" }));

      await user.click(screen.getByRole("button", { name: "Undo" }));
      expect(onAction).toHaveBeenCalledTimes(1);
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
    });

    it("runs the action from the keyboard, after Tab reaches it", async () => {
      const onAction = vi.fn();
      const user = userEvent.setup();
      setup(withAction(onAction));
      await user.click(screen.getByRole("button", { name: "Push" }));

      await user.tab();
      expect(screen.getByRole("button", { name: "Undo" })).toHaveFocus();
      await user.keyboard("{Enter}");
      expect(onAction).toHaveBeenCalledTimes(1);
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
    });

    it("stays 10 seconds, not 6", async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
      setup(withAction(vi.fn()));
      await user.click(screen.getByRole("button", { name: "Push" }));

      act(() => {
        vi.advanceTimersByTime(9000);
      });
      expect(screen.getByRole("status")).toBeInTheDocument();
      act(() => {
        vi.advanceTimersByTime(1500);
      });
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
    });

    it("stays while a button of the toast has focus, and goes 10 seconds after it left", async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
      setup(withAction(vi.fn()));
      await user.click(screen.getByRole("button", { name: "Push" }));

      await user.tab();
      await user.tab();
      expect(screen.getByRole("button", { name: "Dismiss notification" })).toHaveFocus();
      act(() => {
        vi.advanceTimersByTime(60_000);
      });
      expect(screen.getByRole("status")).toBeInTheDocument();

      await user.tab(); // out of the toast
      act(() => {
        vi.advanceTimersByTime(9000);
      });
      expect(screen.getByRole("status")).toBeInTheDocument();
      act(() => {
        vi.advanceTimersByTime(1500);
      });
      expect(screen.queryByRole("status")).not.toBeInTheDocument();
    });

    it("keeps a toast paused by the pointer when focus leaves it", async () => {
      vi.useFakeTimers({ shouldAdvanceTime: true });
      const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime.bind(vi) });
      setup(withAction(vi.fn()));
      await user.click(screen.getByRole("button", { name: "Push" }));

      await user.hover(screen.getByRole("status"));
      await user.tab();
      await user.tab();
      await user.tab(); // focus left; the pointer is still over the toast
      act(() => {
        vi.advanceTimersByTime(60_000);
      });
      expect(screen.getByRole("status")).toBeInTheDocument();
    });
  });
});
