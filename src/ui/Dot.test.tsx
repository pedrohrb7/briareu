import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { Dot, type DotKind } from "./Dot";
import styles from "./Dot.module.css";

function shapeOf(kind: DotKind): string | null {
  const { container, unmount } = render(<Dot kind={kind} />);
  const value = (container.firstElementChild as HTMLElement).getAttribute("data-shape");
  unmount();
  return value;
}

function span(kind: DotKind) {
  return render(<Dot kind={kind} />).container.firstElementChild as HTMLElement;
}

describe("Dot shapes", () => {
  it("resolves the drawing classes of the CSS module to distinct names", () => {
    const names = [styles.ok, styles.fail, styles.bars, styles.warn];
    expect(names.every((name) => typeof name === "string" && name !== "")).toBe(true);
    expect(new Set(names).size).toBe(4);
  });

  it("draws succeeded as a solid dot", () => {
    const dot = span("succeeded");
    expect(dot).toHaveAttribute("data-shape", "solid");
    expect(dot).toHaveClass(styles.ok as string);
  });

  it("draws failed as a diamond", () => {
    const dot = span("failed");
    expect(dot).toHaveAttribute("data-shape", "diamond");
    expect(dot).toHaveClass(styles.fail as string);
  });

  it("draws interrupted as bars", () => {
    const dot = span("interrupted");
    expect(dot).toHaveAttribute("data-shape", "bars");
    expect(dot).toHaveClass(styles.bars as string);
  });

  it("gives succeeded, failed and interrupted three different shapes, not only colors", () => {
    const shapes = [shapeOf("succeeded"), shapeOf("failed"), shapeOf("interrupted")];
    expect(shapes.every((shape) => shape !== null)).toBe(true);
    expect(new Set(shapes).size).toBe(3);
  });

  it("gives the danger tone the shape of failed", () => {
    const dot = span("danger");
    expect(dot).toHaveAttribute("data-shape", "diamond");
    expect(dot).toHaveClass(styles.fail as string);
  });

  it("gives the success tone the shape of succeeded", () => {
    const dot = span("success");
    expect(dot).toHaveAttribute("data-shape", "solid");
    expect(dot).toHaveClass(styles.ok as string);
  });

  it("keeps the warning tone a plain round dot, with no glyph shape", () => {
    const dot = span("warning");
    expect(dot).not.toHaveAttribute("data-shape");
    expect(dot).toHaveClass(styles.warn as string);
    expect(dot).not.toHaveClass(styles.bars as string);
  });
});
