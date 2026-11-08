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
});
