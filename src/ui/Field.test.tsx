import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { TextField } from "./TextField";

describe("Field descriptions", () => {
  it("describes the control by its hint, then the extra ids, then the error", () => {
    render(
      <>
        <p id="elsewhere">Said elsewhere.</p>
        <TextField label="Path" hint="The hint." describedBy="elsewhere" error="Wrong." />
      </>,
    );
    expect(screen.getByLabelText("Path")).toHaveAccessibleDescription("The hint. Said elsewhere. Wrong.");
  });

  it("describes the control by the extra id alone", () => {
    render(
      <>
        <p id="elsewhere">Said elsewhere.</p>
        <TextField label="Path" describedBy="elsewhere" />
      </>,
    );
    expect(screen.getByLabelText("Path")).toHaveAccessibleDescription("Said elsewhere.");
  });

  it("shows an error with its message and links it to the control", () => {
    render(<TextField label="Path" error="Wrong." />);
    expect(screen.getByLabelText("Path")).toBeInvalid();
    expect(screen.getByLabelText("Path")).toHaveAccessibleDescription("Wrong.");
  });
});
