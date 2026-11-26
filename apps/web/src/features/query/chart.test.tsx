import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ResultChart } from "./ResultChart";

const cols = [
  { name: "school", data_type: "Utf8" },
  { name: "n", data_type: "Int64" },
];

describe("ResultChart", () => {
  it("draws one bar per category from exact-string integers, with a keyboard tooltip", () => {
    const { container } = render(<ResultChart columns={cols} rows={[["North", "12"], ["South", "7"], ["East", null]]} />);
    expect(screen.getByRole("heading", { name: "Chart: n by school" })).toBeInTheDocument();
    expect(container.querySelectorAll("path")).toHaveLength(2);
    const north = screen.getByLabelText("North: 12");
    fireEvent.focus(north);
    expect(screen.getByRole("status")).toHaveTextContent("North12 n");
    expect(screen.getByText(/Charting 2 of 3 rows/)).toBeInTheDocument();
  });

  it("uses a line for a time column and hides itself without numbers", () => {
    const { container, rerender } = render(
      <ResultChart columns={[{ name: "day", data_type: "Date32" }, { name: "v", data_type: "Float64" }]} rows={[["2026-01-02", 2], ["2026-01-01", 1]]} />,
    );
    expect(container.querySelector("polyline")?.getAttribute("points")?.split(" ")).toHaveLength(2);
    rerender(<ResultChart columns={[{ name: "a", data_type: "Utf8" }]} rows={[["x"]]} />);
    expect(container.querySelector("svg")).toBeNull();
  });
});

import { ticks } from "./ResultChart";
describe("ticks", () => {
  it("always cover the data range", () => {
    for (const [lo, hi] of [[0, 63.5], [79, 142], [-12, 7], [0.001, 0.0093], [1e9, 1.7e9]] as const) {
      const t = ticks(lo, hi);
      expect(t[0]!).toBeLessThanOrEqual(lo);
      expect(t[t.length - 1]!).toBeGreaterThanOrEqual(hi);
    }
  });
});
