import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { nothingHeardRecordingMock, transcribeNothingHeardMock, handlers } = vi.hoisted(() => ({
  nothingHeardRecordingMock: vi.fn(),
  transcribeNothingHeardMock: vi.fn(),
  handlers: new Map<string, () => void>(),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, handler: () => void) => {
    handlers.set(name, handler);
    return Promise.resolve(() => handlers.delete(name));
  }),
}));

vi.mock("../backend", async (importOriginal) => {
  const original = await importOriginal<typeof import("../backend")>();
  return {
    ...original,
    nothingHeardRecording: nothingHeardRecordingMock,
    transcribeNothingHeard: transcribeNothingHeardMock,
  };
});

import { NothingHeardRow } from "./History";

const kept = {
  recordedAt: "2026-12-08T10:00:00Z",
  durationMs: 2_400,
  isNote: false,
};

function result(text: string, isNote = false) {
  return {
    sessionId: "s1",
    status: "saved",
    transcript: { id: "t1", text, isNote },
    modelId: "base.en",
    durationMs: 2_400,
    transcriptionLatencyMs: 100,
  };
}

async function renderRow(historyEnabled = true, onTranscribed = vi.fn(), notes = false) {
  render(
    <NothingHeardRow
      historyEnabled={historyEnabled}
      notes={notes}
      onTranscribed={onTranscribed}
      refreshKey={0}
    />,
  );
  await act(async () => {});
  return onTranscribed;
}

beforeEach(() => {
  nothingHeardRecordingMock.mockReset();
  transcribeNothingHeardMock.mockReset();
  handlers.clear();
});

afterEach(cleanup);

describe("NothingHeardRow", () => {
  it("appears when a recording is kept later, with nothing else on the page changing", async () => {
    nothingHeardRecordingMock.mockResolvedValue(null);
    await renderRow(false);
    expect(screen.queryByRole("button", { name: "Transcribe anyway" })).toBeNull();

    nothingHeardRecordingMock.mockResolvedValue(kept);
    await act(async () => {
      handlers.get("scribe:dictation-empty")?.();
    });
    expect(screen.getByRole("button", { name: "Transcribe anyway" })).toBeInTheDocument();

    // The next dictation ended and the recording kept for this run went.
    nothingHeardRecordingMock.mockResolvedValue(null);
    await act(async () => {
      handlers.get("scribe:dictation-transcribed")?.();
    });
    expect(screen.queryByRole("button", { name: "Transcribe anyway" })).toBeNull();
  });

  it("shows a note's recording in Notes, and a dictation's in History", async () => {
    nothingHeardRecordingMock.mockResolvedValue({ ...kept, isNote: true });
    await renderRow(true, vi.fn(), false);
    expect(screen.queryByRole("button", { name: "Transcribe anyway" })).toBeNull();
    cleanup();

    await renderRow(true, vi.fn(), true);
    expect(screen.getByRole("button", { name: "Transcribe anyway" })).toBeInTheDocument();
    cleanup();

    nothingHeardRecordingMock.mockResolvedValue(kept);
    await renderRow(true, vi.fn(), true);
    expect(screen.queryByRole("button", { name: "Transcribe anyway" })).toBeNull();
  });

  it("shows nothing when no recording is kept", async () => {
    nothingHeardRecordingMock.mockResolvedValue(null);
    await renderRow();
    expect(screen.queryByRole("button", { name: "Transcribe anyway" })).toBeNull();
  });

  it("transcribes the kept recording and says it went to History", async () => {
    nothingHeardRecordingMock.mockResolvedValueOnce(kept).mockResolvedValue(null);
    transcribeNothingHeardMock.mockResolvedValue(result("a quiet word"));
    const onTranscribed = await renderRow();

    expect(screen.getByText(/Last recording with nothing heard: .*, 2 s\./)).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Transcribe anyway" }));
    });

    expect(transcribeNothingHeardMock).toHaveBeenCalledTimes(1);
    expect(onTranscribed).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Saved to History: “a quiet word”")).toBeInTheDocument();
    // The recording was used up: no second button.
    expect(screen.queryByRole("button", { name: "Transcribe anyway" })).toBeNull();
  });

  it("with History off, says the text is only in Paste last", async () => {
    nothingHeardRecordingMock.mockResolvedValue(kept);
    transcribeNothingHeardMock.mockResolvedValue(result("a quiet word"));
    await renderRow(false);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Transcribe anyway" }));
    });
    expect(
      screen.getByText(
        "History is off, so it is not saved there. Paste last has it: “a quiet word”",
      ),
    ).toBeInTheDocument();
  });

  it("says when there was still nothing, and shows an error", async () => {
    nothingHeardRecordingMock.mockResolvedValue(kept);
    transcribeNothingHeardMock.mockResolvedValueOnce(null);
    await renderRow();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Transcribe anyway" }));
    });
    expect(screen.getByText("Still nothing heard in that recording.")).toBeInTheDocument();

    transcribeNothingHeardMock.mockRejectedValueOnce({
      code: "recording_unavailable",
      message: "Scribe is busy with a dictation. Try again when it is done.",
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Transcribe anyway" }));
    });
    expect(
      screen.getByText("Scribe is busy with a dictation. Try again when it is done."),
    ).toBeInTheDocument();
  });
});
