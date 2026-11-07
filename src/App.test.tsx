import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { App } from "./App";

describe("App", () => {
  it("shows the brand and the empty state when there are no orchestrations", () => {
    render(<App />);

    expect(screen.getByText("Orquestra")).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { level: 1, name: "No orchestrations yet" }),
    ).toBeInTheDocument();
  });
});
