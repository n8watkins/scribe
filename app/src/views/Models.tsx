import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { listen } from "@tauri-apps/api/event";
import {
  Check,
  ChevronDown,
  Download,
  FolderOpen,
  HardDrive,
  RefreshCw,
  Sparkles,
  Square,
  Trash2,
  X,
} from "lucide-react";
import {
  cancelModelDownload,
  commandErrorMessage,
  deleteModel,
  downloadModel,
  listModels,
  openLink,
  openModelsFolder,
  retryModelDownload,
  selectModel,
  UNLOAD_MODEL_AFTER_MINUTES,
  type AppSettings,
  type ModelDownloadProgress,
  type ModelInfo,
  type UnloadModelAfterMinutes,
} from "../backend";
import type { ViewActions } from "../types";
import {
  diskUsedLabel,
  isModelDownloaded,
  modelStatusClass,
  modelStatusLabel,
  progressPercent,
} from "../lib/format";
import { EmptyState, InlineError } from "../components/feedback";
import { IconButton, Toggle } from "../components/primitives";
import { SettingRow } from "../components/layout";
import { ConfirmDialog } from "../components/modal";
import { deleteModelMessage } from "../lib/deleteConfirm";
import { engineSupport, modelGuide } from "../lib/modelGuide";
import {
  engineStateLabel,
  keepLoadedCaveat,
  keepLoadedMore,
  useEngineStatus,
} from "../lib/engineStatus";

export function ModelsView({
  children,
  actions,
  dictating = false,
  settings,
}: {
  actions: ViewActions;
  /** A dictation is recording or transcribing: a new choice applies from
   * the next one. */
  dictating?: boolean;
  /** Language and GPU panels shown under the model list. */
  children?: ReactNode;
  settings: AppSettings;
}) {
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [progressByModel, setProgressByModel] = useState<
    Record<string, ModelDownloadProgress>
  >({});
  const [modelsLoading, setModelsLoading] = useState(true);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const [busyModelId, setBusyModelId] = useState<string | null>(null);
  const [pendingDelete, setPendingDelete] = useState<ModelInfo | null>(null);
  const [catalogOpen, setCatalogOpen] = useState(false);
  const [langFilter, setLangFilter] = useState<
    "all" | "english" | "multilingual"
  >("all");
  // Auto-expand the catalog once on first load if nothing is downloaded yet, so
  // a fresh user immediately sees models to download. Manual toggles win after.
  const autoExpandedRef = useRef(false);
  const engineStatus = useEngineStatus();

  // `quiet` re-reads the list without the loading state or clearing a message,
  // for the background re-reads that follow a download.
  const loadModels = useCallback(async (quiet = false) => {
    if (!quiet) {
      setModelsLoading(true);
      setModelsError(null);
    }

    try {
      setModels(await listModels());
    } catch (error) {
      setModelsError(commandErrorMessage(error));
    } finally {
      if (!quiet) {
        setModelsLoading(false);
      }
    }
  }, []);

  useEffect(() => {
    void loadModels();
  }, [loadModels, settings.selectedModelId]);

  useEffect(() => {
    let disposed = false;
    let unlistenProgress: (() => void) | null = null;

    const setup = async () => {
      const unlisten = await listen<ModelDownloadProgress>(
        "model://download-progress",
        (event) => {
          setProgressByModel((current) => ({
            ...current,
            [event.payload.modelId]: event.payload,
          }));

          setModels((current) =>
            current.map((model) =>
              model.id === event.payload.modelId
                ? { ...model, status: event.payload.status }
                : model,
            ),
          );

          if (
            event.payload.status === "downloaded" ||
            event.payload.status === "selected" ||
            event.payload.status === "failed"
          ) {
            void loadModels(true);
          }
        },
      );
      unlistenProgress = unlisten;

      if (disposed) {
        unlisten();
      }
    };

    void setup();

    return () => {
      disposed = true;
      unlistenProgress?.();
    };
  }, [loadModels]);

  const runModelAction = useCallback(
    async (modelId: string, action: () => Promise<unknown>) => {
      setBusyModelId(modelId);
      setModelsError(null);

      try {
        await action();
        // Drop any live progress entry for this model so a stale terminal
        // status (e.g. a prior "downloaded") can't shadow the fresh
        // `model.status` via `effectiveStatus` — e.g. a just-deleted model must
        // fall back to `not_downloaded` rather than keep showing Delete.
        setProgressByModel((current) => {
          if (!(modelId in current)) {
            return current;
          }
          const next = { ...current };
          delete next[modelId];
          return next;
        });
        await loadModels();
        await actions.refresh();
      } catch (error) {
        setModelsError(commandErrorMessage(error));
      } finally {
        setBusyModelId(null);
      }
    },
    [actions, loadModels],
  );

  // A download runs for as long as the transfer takes, so it must not hold the
  // row's busy flag: that would keep Cancel disabled until the download had
  // already ended. The row shows "downloading" from the click, and whatever way
  // the download ends (done, failed, cancelled) the live entry is dropped and
  // the list re-read, so the row shows what the backend recorded. A cancel is
  // the user's own choice, so it is not shown as an error.
  const runDownload = useCallback(
    async (
      modelId: string,
      start: () => Promise<unknown>,
      afterDownload?: () => Promise<unknown>,
    ) => {
      setModelsError(null);
      setProgressByModel((current) => ({
        ...current,
        [modelId]: {
          modelId,
          bytesDownloaded: 0,
          totalBytes: null,
          percent: 0,
          status: "downloading",
        },
      }));

      try {
        await start();
        await afterDownload?.();
      } catch (error) {
        if ((error as { code?: unknown } | null)?.code !== "model_download_cancelled") {
          setModelsError(commandErrorMessage(error));
        }
      } finally {
        setProgressByModel((current) => {
          if (!(modelId in current)) {
            return current;
          }
          const next = { ...current };
          delete next[modelId];
          return next;
        });
        await loadModels(true);
        await actions.refresh();
      }
    },
    [actions, loadModels],
  );

  // A download this page did not start (it began before the page was opened)
  // sends progress, but nothing tells the page when it was cancelled or failed:
  // re-read the list while any row says it is downloading.
  const anyDownloading = models.some((model) => model.status === "downloading");
  useEffect(() => {
    if (!anyDownloading) {
      return;
    }
    const timer = window.setInterval(() => void loadModels(true), 2000);
    return () => window.clearInterval(timer);
  }, [anyDownloading, loadModels]);

  // The effective download-state per model, merged with any live progress event
  // so the row reflects an in-flight download before listModels refreshes.
  const effectiveStatus = useCallback(
    (model: ModelInfo) => progressByModel[model.id]?.status ?? model.status,
    [progressByModel],
  );

  // Selection is the single source of truth: prefer the backend `selected`
  // flag, falling back to the persisted setting before the list loads.
  const isSelectedModel = useCallback(
    (model: ModelInfo) =>
      model.selected || model.id === settings.selectedModelId,
    [settings.selectedModelId],
  );

  const selectedModel = useMemo(
    () => models.find((model) => isSelectedModel(model)) ?? null,
    [models, isSelectedModel],
  );

  // Downloaded models first (then by catalog order) so the most relevant
  // entries sit at the top of the scrollable catalog.
  const orderedModels = useMemo(() => {
    return models
      .map((model, index) => ({ model, index }))
      .sort((a, b) => {
        const aDownloaded = isModelDownloaded(effectiveStatus(a.model));
        const bDownloaded = isModelDownloaded(effectiveStatus(b.model));
        if (aDownloaded !== bDownloaded) {
          return aDownloaded ? -1 : 1;
        }
        return a.index - b.index;
      })
      .map((entry) => entry.model);
  }, [models, effectiveStatus]);

  // English-only vs multilingual filter for the catalog browser (QoL).
  const filteredModels = useMemo(() => {
    if (langFilter === "all") {
      return orderedModels;
    }
    const wantMultilingual = langFilter === "multilingual";
    return orderedModels.filter(
      (model) => model.multilingual === wantMultilingual,
    );
  }, [orderedModels, langFilter]);

  const downloadedCount = useMemo(
    () => models.filter((model) => isModelDownloaded(effectiveStatus(model))).length,
    [models, effectiveStatus],
  );

  // Total disk used by downloaded models (sum of known sizeBytes).
  const totalDiskBytes = useMemo(
    () =>
      models.reduce(
        (sum, model) =>
          isModelDownloaded(effectiveStatus(model)) && model.sizeBytes
            ? sum + model.sizeBytes
            : sum,
        0,
      ),
    [models, effectiveStatus],
  );

  useEffect(() => {
    if (autoExpandedRef.current || modelsLoading || models.length === 0) {
      return;
    }
    autoExpandedRef.current = true;
    if (downloadedCount === 0) {
      setCatalogOpen(true);
    }
  }, [modelsLoading, models.length, downloadedCount]);

  // A one-time nudge for people on Tiny or Base English: Small English gets
  // clearly more words right. Answered once, never shown again.
  const suggestion = useMemo(() => {
    if (settings.modelSuggestionDismissed || !selectedModel) {
      return null;
    }
    if (!/^(tiny|base)\.en$/.test(selectedModel.id)) {
      return null;
    }
    const to = models.find((model) => model.id === "small.en-q5_1");
    return to ? { from: selectedModel, to } : null;
  }, [models, selectedModel, settings.modelSuggestionDismissed]);
  const dismissSuggestion = useCallback(
    () => actions.updateSettings({ modelSuggestionDismissed: true }),
    [actions],
  );

  const openFolder = useCallback(() => {
    void openModelsFolder().catch((error) =>
      setModelsError(commandErrorMessage(error)),
    );
  }, []);

  return (
    <section className="view-grid">
      <article className="panel-card span-2" data-setting="Models">
        <div className="section-heading compact">
          <div className="row-actions">
            <button
              className="secondary-button"
              disabled={modelsLoading}
              onClick={() => void loadModels()}
              type="button"
            >
              <RefreshCw aria-hidden="true" size={15} />
              Refresh
            </button>
            <button
              className="secondary-button"
              onClick={openFolder}
              type="button"
            >
              <FolderOpen aria-hidden="true" size={15} />
              Open models folder
            </button>
          </div>
        </div>
        {modelsError ? (
          <InlineError message={modelsError} onRetry={() => loadModels()} />
        ) : null}

        {suggestion ? (
          <div className="model-suggestion" role="status">
            <Sparkles aria-hidden="true" size={16} />
            <div>
              <strong>Try Small English</strong>
              <span>
                More accurate than {suggestion.from.name}, a{" "}
                {suggestion.to.diskSizeLabel} download.
              </span>
            </div>
            <div className="row-actions">
              <button
                className="primary-button"
                disabled={
                  busyModelId !== null ||
                  effectiveStatus(suggestion.to) === "downloading"
                }
                onClick={() => {
                  const target = suggestion.to;
                  dismissSuggestion();
                  if (isModelDownloaded(effectiveStatus(target))) {
                    void runModelAction(target.id, () => selectModel(target.id));
                  } else {
                    void runDownload(
                      target.id,
                      () => downloadModel(target.id),
                      () => selectModel(target.id),
                    );
                  }
                }}
                type="button"
              >
                {isModelDownloaded(effectiveStatus(suggestion.to))
                  ? "Switch to Small English"
                  : effectiveStatus(suggestion.to) === "downloading"
                    ? "Downloading..."
                    : "Download and switch"}
              </button>
              <button
                className="ghost-button"
                onClick={dismissSuggestion}
                type="button"
              >
                Keep {suggestion.from.name}
              </button>
            </div>
          </div>
        ) : null}

        {dictating ? (
          <p className="model-next-note" role="status">
            You're dictating. A model you pick now is used from your next
            dictation, and loads in the background when this one is done.
          </p>
        ) : null}

        <div className="models-summary">
          <div className="models-summary-item">
            <span className="models-summary-label">Active model</span>
            <strong className="models-summary-value" title={selectedModel?.name}>
              {selectedModel?.name ??
                settings.selectedModelId ??
                "No model selected"}
            </strong>
            <span className="muted" data-testid="engine-state" role="status">
              {selectedModel
                ? isModelDownloaded(effectiveStatus(selectedModel))
                  ? engineStatus && engineStatus.modelId === selectedModel.id
                    ? engineStateLabel(engineStatus)
                    : "Ready for dictation"
                  : "Download this model to use it"
                : "Select a downloaded model below"}
            </span>
          </div>
          <div className="models-summary-item">
            <span className="models-summary-label">Storage used</span>
            <strong className="models-summary-value">
              {diskUsedLabel(totalDiskBytes)}
            </strong>
            <span className="muted">
              {downloadedCount === 1
                ? "1 model downloaded"
                : `${downloadedCount} models downloaded`}
            </span>
          </div>
        </div>

        {engineStatus ? (
          <SettingRow
            description={keepLoadedCaveat(engineStatus)}
            label="Keep the speech model loaded"
            more={keepLoadedMore(engineStatus)}
          >
            <Toggle
              checked={engineStatus.keepLoaded}
              disabled={
                actions.savingSettings || engineStatus.state === "per_dictation"
              }
              label="Keep the speech model loaded"
              onChange={(on) =>
                actions.updateSettings(
                  engineStatus.engine === "parakeet"
                    ? { keepParakeetLoaded: on }
                    : { keepWhisperLoaded: on },
                )
              }
            />
          </SettingRow>
        ) : null}
        {engineStatus &&
        !engineStatus.keepLoaded &&
        engineStatus.state !== "per_dictation" ? (
          <SettingRow
            description="How long after your last dictation the model stays ready before it is unloaded."
            label="Unload the model after"
          >
            <select
              aria-label="Unload the model after"
              disabled={actions.savingSettings}
              onChange={(event) =>
                actions.updateSettings({
                  unloadModelAfterMinutes: Number(
                    event.currentTarget.value,
                  ) as UnloadModelAfterMinutes,
                })
              }
              value={settings.unloadModelAfterMinutes ?? 1}
            >
              {UNLOAD_MODEL_AFTER_MINUTES.map((minutes) => (
                <option key={minutes} value={minutes}>
                  {minutes === 1 ? "1 minute" : `${minutes} minutes`}
                </option>
              ))}
            </select>
          </SettingRow>
        ) : null}
      </article>

      <article className="panel-card span-2">
        <button
          aria-expanded={catalogOpen}
          className="accordion-toggle"
          onClick={() => setCatalogOpen((open) => !open)}
          type="button"
        >
          <span className="accordion-toggle-label">
            <HardDrive aria-hidden="true" size={15} />
            Browse models
          </span>
          <span className="accordion-toggle-meta">
            <span className="muted">
              {downloadedCount} of {models.length} downloaded
            </span>
            <ChevronDown
              aria-hidden="true"
              className={catalogOpen ? "accordion-chevron is-open" : "accordion-chevron"}
              size={16}
            />
          </span>
        </button>

        {catalogOpen ? (
          <>
            <p className="muted vocab-hint">
              Downloads go to Scribe's models folder on this computer and work
              offline after that.
            </p>
            {modelsLoading ? (
              <div className="pending-panel">
                <RefreshCw aria-hidden="true" size={16} />
                <span>Loading model catalog...</span>
              </div>
            ) : null}
            {!modelsLoading && models.length === 0 ? (
              <EmptyState message="No speech models are available from the local catalog." />
            ) : null}
            {models.length > 0 ? (
              <div className="control-grid single">
                <label>
                  Show
                  <select
                    onChange={(event) =>
                      setLangFilter(
                        event.currentTarget.value as
                          | "all"
                          | "english"
                          | "multilingual",
                      )
                    }
                    value={langFilter}
                  >
                    <option value="all">All models</option>
                    <option value="english">English-only</option>
                    <option value="multilingual">Multilingual</option>
                  </select>
                </label>
              </div>
            ) : null}
            {models.length > 0 && filteredModels.length === 0 ? (
              <EmptyState message="No models match this filter." />
            ) : null}
            {filteredModels.length > 0 ? (
              <div className="model-scroll">
                <div className="model-table">
                  {filteredModels.map((model) => {
                    const progress = progressByModel[model.id];
                    const status = effectiveStatus(model);
                    const percent = progressPercent(model, progress);
                    const selected = isSelectedModel(model);
                    const downloaded = isModelDownloaded(status);
                    const isDownloading = status === "downloading";
                    const isBusy = busyModelId === model.id;
                    const isManagedDownload = model.source === "app_data";
                    const statusLabel = modelStatusLabel(status);
                    const statusClass = modelStatusClass(status);
                    // The row's buttons already say whether a model is on
                    // this device (Download, or Delete), so a state pill
                    // shows only for states a button doesn't explain.
                    const actionableState =
                      status === "downloading" ||
                      status === "failed" ||
                      status === "update_available";
                    const showStatusPill = statusLabel !== "" && actionableState;
                    const guide = modelGuide(model.id, model.engine);
                    return (
                      <div
                        className={selected ? "model-row is-selected" : "model-row"}
                        key={model.id}
                      >
                        <label className="model-select" title="Use this model">
                          <input
                            checked={selected}
                            disabled={!downloaded || isBusy || selected}
                            name="selected-model"
                            onChange={() =>
                              void runModelAction(model.id, () =>
                                selectModel(model.id),
                              )
                            }
                            type="radio"
                          />
                        </label>
                        <div className="model-row-main">
                          <strong>
                            {model.name}
                            {guide?.recommended ? (
                              <span className="pill ready model-recommended">
                                Recommended
                              </span>
                            ) : null}
                          </strong>
                          {guide ? (
                            <span className="model-guide">
                              <Meter label="Accuracy" value={guide.accuracy} />
                              <Meter label="Speed" value={guide.speed} />
                              <span className="model-support">
                                {engineSupport(model.engine).map((item) => (
                                  <span
                                    className={
                                      item.supported
                                        ? "model-support-item"
                                        : "model-support-item is-off"
                                    }
                                    key={item.label}
                                  >
                                    {item.supported ? (
                                      <Check aria-hidden="true" size={12} />
                                    ) : (
                                      <X aria-hidden="true" size={12} />
                                    )}
                                    {item.label}
                                    {item.supported ? "" : " (not used)"}
                                  </span>
                                ))}
                              </span>
                            </span>
                          ) : null}
                          <span className="model-row-sub">
                            {model.diskSizeLabel}
                            {" · "}
                            {model.engine === "parakeet"
                              ? "25 European languages"
                              : model.multilingual
                                ? "Multilingual"
                                : "English-only"}
                            {" · "}
                            {model.filename}
                            {model.source === "external_cache"
                              ? " · external model dir"
                              : ""}
                          </span>
                          {model.credit ? (
                            <span className="model-row-credit">
                              {model.credit.text}{" "}
                              <a
                                href={model.credit.licenseUrl}
                                onClick={(event) => {
                                  event.preventDefault();
                                  void openLink(model.credit!.licenseUrl);
                                }}
                              >
                                {model.credit.license}
                              </a>
                            </span>
                          ) : null}
                          {isDownloading ? (
                            <div
                              aria-label={`Downloading ${model.name}`}
                              aria-valuemax={100}
                              aria-valuemin={0}
                              aria-valuenow={Math.round(percent)}
                              className="progress-track"
                              role="progressbar"
                            >
                              <div style={{ width: `${percent}%` }} />
                            </div>
                          ) : null}
                        </div>
                        <div className="model-row-status">
                          {selected ? (
                            <span className="pill selected">
                              <Check aria-hidden="true" size={11} />
                              Active
                            </span>
                          ) : null}
                          {/* Download-state pill. When the model is active, a
                              plain "Downloaded"/"Loaded" is implied by "Active",
                              so the pill only appears for actionable states. */}
                          {showStatusPill ? (
                            <span className={statusClass}>{statusLabel}</span>
                          ) : null}
                        </div>
                        <div className="row-actions">
                          {!downloaded && !isDownloading && status !== "failed" ? (
                            <button
                              aria-label={`Download ${model.name}`}
                              className="secondary-button"
                              disabled={isBusy}
                              onClick={() =>
                                void runDownload(model.id, () =>
                                  downloadModel(model.id),
                                )
                              }
                              type="button"
                            >
                              <Download aria-hidden="true" size={15} />
                              Download
                            </button>
                          ) : null}
                          {status === "failed" ? (
                            <button
                              aria-label={`Retry download of ${model.name}`}
                              className="secondary-button"
                              disabled={isBusy}
                              onClick={() =>
                                void runDownload(model.id, () =>
                                  retryModelDownload(model.id),
                                )
                              }
                              type="button"
                            >
                              <RefreshCw aria-hidden="true" size={15} />
                              Retry
                            </button>
                          ) : null}
                          {isDownloading ? (
                            <button
                              aria-label={`Cancel download of ${model.name}`}
                              className="secondary-button"
                              disabled={isBusy}
                              onClick={() =>
                                void runModelAction(model.id, () =>
                                  cancelModelDownload(model.id),
                                )
                              }
                              type="button"
                            >
                              <Square aria-hidden="true" size={15} />
                              Cancel
                            </button>
                          ) : null}
                          {downloaded && isManagedDownload ? (
                            <IconButton
                              danger
                              disabled={isBusy || isDownloading}
                              label="Delete model"
                              onClick={() => setPendingDelete(model)}
                            >
                              <Trash2 aria-hidden="true" size={15} />
                            </IconButton>
                          ) : null}
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            ) : null}
          </>
        ) : null}
      </article>
      {children}
      <ConfirmDialog
        busy={pendingDelete !== null && busyModelId === pendingDelete.id}
        confirmLabel="Delete model"
        danger
        message={deleteModelMessage(pendingDelete, settings.selectedModelId)}
        onCancel={() => setPendingDelete(null)}
        onConfirm={() => {
          if (!pendingDelete) {
            return;
          }
          const { id } = pendingDelete;
          void runModelAction(id, () => deleteModel(id)).finally(() =>
            setPendingDelete(null),
          );
        }}
        open={pendingDelete !== null}
        title={pendingDelete ? `Delete ${pendingDelete.name}?` : "Delete model?"}
      />
    </section>
  );
}

/** Five small bars, filled up to `value`, with a label. */
function Meter({ label, value }: { label: string; value: number }) {
  return (
    <span
      aria-label={`${label} ${value} of 5`}
      className="model-meter"
      role="img"
      title={`${label}: ${value} of 5`}
    >
      <span className="model-meter-label">{label}</span>
      {[1, 2, 3, 4, 5].map((step) => (
        <span
          className={step <= value ? "model-meter-bar is-on" : "model-meter-bar"}
          key={step}
        />
      ))}
    </span>
  );
}
