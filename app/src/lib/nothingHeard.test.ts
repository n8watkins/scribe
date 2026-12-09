import { describe, expect, it } from "vitest";
import { transcribedAnywayMessage } from "./nothingHeard";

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
