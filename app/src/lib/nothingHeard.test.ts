import { describe, expect, it } from "vitest";
import type { ToastNotice } from "../types";
import { stackToasts, transcribedAnywayMessage } from "./nothingHeard";

describe("transcribedAnywayMessage", () => {
  it("says where the text went, as a dictation's text is kept", () => {
    expect(transcribedAnywayMessage("hi", false, true)).toBe("Saved to History: “hi”");
    expect(transcribedAnywayMessage("hi", false, false)).toBe(
      "History is off, so it is not saved there. Paste last has it: “hi”",
    );
    // Notes are kept with History on or off.
    expect(transcribedAnywayMessage("hi", true, false)).toBe("Saved to Notes: “hi”");
  });
});

describe("stackToasts", () => {
  const action = { label: "Transcribe anyway", run: () => {} };
  const plain = (id: number): ToastNotice => ({ id, tone: "info", message: `n${id}` });
  const ids = (stack: ToastNotice[]) => stack.map((notice) => notice.id);

  it("keeps a notice with an action when plain notices arrive", () => {
    let stack: ToastNotice[] = [];
    stack = stackToasts(stack, { id: 1, tone: "info", message: "Nothing heard", action }, 2);
    stack = stackToasts(stack, plain(2), 2);
    stack = stackToasts(stack, plain(3), 2);
    stack = stackToasts(stack, plain(4), 2);
    expect(ids(stack)).toEqual([1, 4]);
  });

  it("drops the oldest plain notice, and replaces an older notice with the same action", () => {
    let stack = stackToasts([plain(1), plain(2)], plain(3), 2);
    expect(ids(stack)).toEqual([2, 3]);
    stack = stackToasts(stack, { id: 4, tone: "info", message: "a", action }, 2);
    expect(ids(stack)).toEqual([3, 4]);
    stack = stackToasts(stack, { id: 5, tone: "info", message: "b", action }, 2);
    expect(ids(stack)).toEqual([3, 5]);
  });
});
