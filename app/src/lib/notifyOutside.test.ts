import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { notifyOutsideApp } from "./notifyOutside";

describe("notifyOutsideApp", () => {
  beforeEach(() => {
    invoke.mockReset();
  });

  it("asks the backend for the notification", async () => {
    invoke.mockResolvedValue(undefined);
    await notifyOutsideApp("Scribe update available", "Version 1.2.3 is out.");
    expect(invoke).toHaveBeenCalledWith("notify", {
      title: "Scribe update available",
      body: "Version 1.2.3 is out.",
    });
  });

  it("stays quiet when the system cannot show one", async () => {
    invoke.mockImplementation(() =>
      Promise.reject({ code: "notify_failed", message: "no server" }),
    );
    const result = await notifyOutsideApp("t", "b");
    expect(result).toBeUndefined();
    expect(invoke).toHaveBeenCalledTimes(1);
  });
});
