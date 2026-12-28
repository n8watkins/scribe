import { describe, expect, it } from "vitest";
import { isMicrophoneOffError } from "./backend";

/**
 * A start refused because the microphone is off is announced by the engine
 * (error sound, notification, `scribe:microphone-off` toast). The callers
 * that started it skip their own inline error for these codes, so one press
 * shows one message.
 */
describe("isMicrophoneOffError", () => {
  it("recognizes every microphone-off code", () => {
    for (const code of [
      "microphone_muted",
      "microphone_access_off",
      "microphone_blocked",
      "no_microphone_selected",
      "microphone_silent",
      "microphone_went_silent",
      "microphone_lost",
    ]) {
      expect(isMicrophoneOffError({ code, message: "Off." })).toBe(true);
    }
  });

  it("leaves every other error to the caller", () => {
    expect(isMicrophoneOffError({ code: "recording_failed", message: "No." })).toBe(false);
    expect(isMicrophoneOffError({ message: "No code." })).toBe(false);
    expect(isMicrophoneOffError("microphone_muted")).toBe(false);
    expect(isMicrophoneOffError(null)).toBe(false);
  });
});
