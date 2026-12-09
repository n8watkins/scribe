import "@testing-library/jest-dom/vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { Toast } from "./feedback";

afterEach(cleanup);

describe("Toast", () => {
  it("shows its action, runs it on a click and is then dismissed", () => {
    const run = vi.fn();
    const onDismiss = vi.fn();
    render(
      <Toast
        notice={{
          id: 1,
          tone: "info",
          message: "Nothing heard, so there is no text to insert.",
          action: { label: "Transcribe anyway", run },
        }}
        onDismiss={onDismiss}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Transcribe anyway" }));
    expect(run).toHaveBeenCalledTimes(1);
    expect(onDismiss).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onDismiss).toHaveBeenCalledTimes(2);
    expect(run).toHaveBeenCalledTimes(1);
  });

  it("has no button without an action", () => {
    render(<Toast notice={{ id: 2, tone: "success", message: "Saved." }} />);
    expect(screen.queryByRole("button")).toBeNull();
  });
});
