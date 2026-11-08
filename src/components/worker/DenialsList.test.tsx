import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { DenialsList } from "./DenialsList";

describe("DenialsList", () => {
  it("lists each denied command with its tool, and says how to allow it next time (rule 20)", () => {
    render(
      <DenialsList
        denials={[
          { call_id: "c1", tool: "Bash", summary: "npm test", input: {} },
          { call_id: null, tool: "Bash", summary: "cargo build --release", input: {} },
          { call_id: null, tool: "Bash", summary: "cargo build --release", input: {} },
        ]}
      />,
    );
    const section = screen.getByRole("region", { name: /Denied by the permission rules/ });
    expect(within(section).getByText("3")).toBeInTheDocument();
    expect(within(section).getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "Bashnpm test",
      "Bashcargo build --release",
      "Bashcargo build --release",
    ]);
    expect(within(section).getByText(/add it to the allowlist of a next run/)).toBeInTheDocument();
  });

  it("renders nothing when nothing was denied", () => {
    const { container } = render(<DenialsList denials={[]} />);
    expect(container).toBeEmptyDOMElement();
  });
});
