import "@testing-library/jest-dom/vitest";
import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppSettings, ModelInfo } from "../backend";
import type { ViewActions } from "../types";

const { deleteModelMock, getEngineStatusMock, listModelsMock, openLinkMock } =
  vi.hoisted(() => ({
    deleteModelMock: vi.fn(),
    // Never answers unless a test says otherwise: no engine row.
    getEngineStatusMock: vi.fn(() => new Promise(() => {})),
    listModelsMock: vi.fn(),
    openLinkMock: vi.fn(),
  }));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("../backend", async (importOriginal) => {
  const original = await importOriginal<typeof import("../backend")>();
  return {
    ...original,
    deleteModel: deleteModelMock,
    getEngineStatus: getEngineStatusMock,
    listModels: listModelsMock,
    openLink: openLinkMock,
  };
});

import { ModelsView } from "./Models";

const tinyEn = {
  id: "tiny.en",
  name: "Tiny English",
  filename: "ggml-tiny.en.bin",
  downloadUrl: "",
  diskSizeLabel: "75 MB",
  localPath: "/models/ggml-tiny.en.bin",
  source: "app_data",
  sizeBytes: 77_691_713,
  status: "downloaded",
  checksum: null,
  selected: false,
  downloadedAt: null,
  multilingual: false,
  engine: "whisper",
  credit: null,
} as ModelInfo;

const settings = {
  keepModelLoaded: false,
  selectedModelId: "base.en",
} as unknown as AppSettings;

const actions = {
  refresh: vi.fn(() => Promise.resolve()),
  savingSettings: false,
  updateSettings: vi.fn(),
} as unknown as ViewActions;

afterEach(cleanup);

describe("ModelsView delete", () => {
  beforeEach(() => {
    deleteModelMock.mockReset();
    listModelsMock.mockReset();
    listModelsMock.mockResolvedValue([tinyEn]);
  });

  async function openDeleteDialog() {
    render(<ModelsView actions={actions} settings={settings} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /browse models/i }),
    );
    fireEvent.click(await screen.findByRole("button", { name: "Delete model" }));
    return screen.getByRole("dialog", { name: "Delete Tiny English?" });
  }

  it("asks in a Scribe dialog and deletes only after confirming", async () => {
    const confirmSpy = vi.spyOn(window, "confirm");
    let finishDelete: (value: ModelInfo) => void = () => {};
    deleteModelMock.mockReturnValue(
      new Promise<ModelInfo>((resolve) => {
        finishDelete = resolve;
      }),
    );

    const dialog = await openDeleteDialog();
    expect(confirmSpy).not.toHaveBeenCalled();
    expect(dialog).toHaveTextContent(
      "This frees 75 MB on this device. You can download it again any time.",
    );
    expect(deleteModelMock).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "Delete model" }));
    expect(deleteModelMock).toHaveBeenCalledWith("tiny.en");
    // Busy while the delete runs: both buttons are locked.
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled(),
    );

    listModelsMock.mockResolvedValue([
      { ...tinyEn, status: "not_downloaded", source: null },
    ]);
    finishDelete({ ...tinyEn, status: "not_downloaded" });
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    confirmSpy.mockRestore();
  });

  it("keeps the model when the dialog is cancelled", async () => {
    const dialog = await openDeleteDialog();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(deleteModelMock).not.toHaveBeenCalled();
  });
});

describe("ModelsView license link", () => {
  const credit = {
    text: "NVIDIA Parakeet TDT 0.6B v3, licensed",
    license: "CC BY 4.0",
    licenseUrl: "https://creativecommons.org/licenses/by/4.0/",
    sourceUrl: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3",
  };

  beforeEach(() => {
    openLinkMock.mockReset();
    openLinkMock.mockResolvedValue(undefined);
    listModelsMock.mockReset();
    listModelsMock.mockResolvedValue([{ ...tinyEn, credit }]);
  });

  it("opens the license through the backend, not in the window", async () => {
    render(<ModelsView actions={actions} settings={settings} />);
    fireEvent.click(
      await screen.findByRole("button", { name: /browse models/i }),
    );
    const link = await screen.findByRole("link", { name: "CC BY 4.0" });
    // The click is the app's to handle: the webview never navigates away.
    expect(fireEvent.click(link)).toBe(false);
    expect(openLinkMock).toHaveBeenCalledWith(credit.licenseUrl);
  });
});

describe("ModelsView while dictating", () => {
  beforeEach(() => {
    listModelsMock.mockReset();
    listModelsMock.mockResolvedValue([tinyEn]);
  });

  it("says a new choice applies from the next dictation", async () => {
    render(<ModelsView actions={actions} dictating settings={settings} />);
    expect(
      await screen.findByText(/used from your next\s+dictation/),
    ).toBeInTheDocument();
  });

  it("says nothing about it when not dictating", async () => {
    render(<ModelsView actions={actions} settings={settings} />);
    await screen.findByRole("button", { name: /browse models/i });
    expect(screen.queryByText(/used from your next/)).not.toBeInTheDocument();
  });
});

describe("ModelsView unload delay", () => {
  const engineStatus = (keepLoaded: boolean, state = "not_loaded") => ({
    engine: "whisper",
    modelId: "tiny.en",
    modelName: "Whisper Tiny English",
    state,
    memory: null,
    keepLoaded,
    measured: null,
  });

  beforeEach(() => {
    listModelsMock.mockReset();
    listModelsMock.mockResolvedValue([tinyEn]);
    vi.mocked(actions.updateSettings).mockClear();
  });

  afterEach(() => {
    getEngineStatusMock.mockImplementation(() => new Promise(() => {}));
  });

  it("offers 1, 5 or 15 minutes once the model is not kept loaded", async () => {
    getEngineStatusMock.mockResolvedValue(engineStatus(false));
    render(
      <ModelsView
        actions={actions}
        settings={{ ...settings, unloadModelAfterMinutes: 5 } as AppSettings}
      />,
    );
    const select = await screen.findByRole("combobox", {
      name: "Unload the model after",
    });
    expect(select).toHaveValue("5");
    expect(
      within(select)
        .getAllByRole("option")
        .map((option) => option.textContent),
    ).toEqual(["1 minute", "5 minutes", "15 minutes"]);

    fireEvent.change(select, { target: { value: "15" } });
    expect(actions.updateSettings).toHaveBeenCalledWith({
      unloadModelAfterMinutes: 15,
    });
  });

  it("is hidden while the model is kept loaded or loads per dictation", async () => {
    getEngineStatusMock.mockResolvedValue(engineStatus(true));
    render(<ModelsView actions={actions} settings={settings} />);
    await screen.findByRole("button", { name: "Keep the speech model loaded" });
    expect(
      screen.queryByRole("combobox", { name: "Unload the model after" }),
    ).not.toBeInTheDocument();
    cleanup();

    getEngineStatusMock.mockResolvedValue(engineStatus(false, "per_dictation"));
    render(<ModelsView actions={actions} settings={settings} />);
    await screen.findByRole("button", { name: "Keep the speech model loaded" });
    expect(
      screen.queryByRole("combobox", { name: "Unload the model after" }),
    ).not.toBeInTheDocument();
  });
});
