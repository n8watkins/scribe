/** From sound to text, with a stand-in for Workers AI. The real one is never asked. */
import { env } from "cloudflare:workers";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Env } from "../src/settings";
import { Browser, db, emptyHub, ORIGIN, run } from "./helpers";

const RATE = 16_000;
/** Seconds of a tone, as the page would send them. `loud` is 1 for the loudest there is. */
function wav(seconds: number, loud = 0.2, change: (view: DataView) => void = () => undefined): Uint8Array<ArrayBuffer> {
  const samples = Math.round(seconds * RATE);
  const bytes = new Uint8Array(44 + samples * 2);
  const view = new DataView(bytes.buffer);
  const letters = (at: number, text: string) => bytes.set(new TextEncoder().encode(text), at);
  letters(0, "RIFF");
  view.setUint32(4, 36 + samples * 2, true);
  letters(8, "WAVEfmt ");
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, RATE, true);
  view.setUint32(28, RATE * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  letters(36, "data");
  view.setUint32(40, samples * 2, true);
  for (let at = 0; at < samples; at += 1) view.setInt16(44 + at * 2, Math.sin(at / 9) * loud * 32_767, true);
  change(view);
  return bytes;
}

/** As the binding throws them: `InferenceUpstreamError`, with the code before the words. */
const upstream = (message: string) => Object.assign(new Error(message), { name: "InferenceUpstreamError" });

let ai: ReturnType<typeof vi.fn<(model: string, input: any, options?: object) => Promise<unknown>>>;
let page: Browser;

beforeEach(async () => {
  await emptyHub();
  ai = vi.fn(async () => ({ text: " Call the plumber. ", transcription_info: { duration: 2, duration_after_vad: 1.4 } }));
  page = await new Browser(run({}, { AI: { run: ai } as unknown as NonNullable<Env["AI"]> })).signIn();
});
afterEach(() => void vi.restoreAllMocks());

const send = (body: BodyInit | null, headers: Record<string, string> = {}, browser = page) =>
  browser.app("/api/hear", {
    method: "POST",
    body,
    headers: { cookie: browser.cookie, origin: ORIGIN, "x-hub-token": browser.token, "content-type": "audio/wav", ...headers },
  });
const answered = async (response: Response) => [response.status, await response.json()];

describe("speaking", () => {
  it("gives the words back, and the model just what it needs", async () => {
    const sound = wav(2);
    expect(await answered(await send(sound))).toEqual([200, { text: "Call the plumber." }]);
    expect(ai).toHaveBeenCalledTimes(1);
    const [model, input, options] = ai.mock.calls[0]!;
    expect(model).toBe("@cf/openai/whisper-large-v3-turbo");
    expect(input).toEqual({ audio: expect.any(String), task: "transcribe", vad_filter: true, condition_on_previous_text: false });
    expect(Uint8Array.from(atob(input.audio), (sign) => sign.charCodeAt(0))).toEqual(sound);
    // No gateway: that could keep what goes through it.
    expect(options).toBeUndefined();
  });

  it("is told to the page as possible only where it is", async () => {
    expect((await page.json("GET", "start")).can_hear).toBe(true);
    const deaf = await new Browser(run()).signIn();
    expect((await deaf.json("GET", "start")).can_hear).toBe(false);
    expect(await answered(await send(wav(1), {}, deaf))).toEqual([503, { error: "cannot_hear" }]);
  });

  it("takes 30 seconds, and not a moment more", async () => {
    expect((await send(wav(30))).status).toBe(200);
    expect(await answered(await send(wav(30 + 1 / RATE)))).toEqual([413, { error: "too_long" }]);
    // Whatever the sender says about the length.
    const parts = Array.from({ length: 12 }, () => new Uint8Array(100_000));
    const stream = new ReadableStream({ pull: (to) => (parts.length > 0 ? to.enqueue(parts.pop()) : to.close()) });
    expect((await send(stream)).status).toBe(413);
    expect(ai).toHaveBeenCalledTimes(1);
  });

  it("asks nobody when nobody spoke, so that no words are made up", async () => {
    for (const sound of [wav(5, 0), wav(5, 0.0015), wav(0)]) expect(await answered(await send(sound))).toEqual([200, { text: "" }]);
    expect(ai).not.toHaveBeenCalled();
    // Quiet speech, and one short word in a long silence, are heard.
    expect((await (await send(wav(5, 0.008))).json()) as object).toEqual({ text: "Call the plumber." });
    const word = wav(20, 0);
    word.set(wav(0.3).subarray(44), 44 + 17 * RATE * 2);
    expect((await (await send(word)).json()) as object).toEqual({ text: "Call the plumber." });
  });

  it("drops words that were made up out of noise", async () => {
    ai.mockResolvedValue({ text: "Thanks for watching!", transcription_info: { duration: 5, duration_after_vad: 0 } });
    expect(await answered(await send(wav(5)))).toEqual([200, { text: "" }]);
    ai.mockResolvedValue({ text: "" });
    expect(await answered(await send(wav(5)))).toEqual([200, { text: "" }]);
  });
});

describe("what is refused", () => {
  it("is anything but the page's own kind of sound", async () => {
    const changed = (change: (view: DataView) => void) => wav(1, 0.2, change);
    const bad = {
      empty: new Uint8Array(0),
      "a header only in part": wav(1).slice(0, 40),
      "not RIFF": changed((view) => view.setUint8(0, 0)),
      "not WAVE": changed((view) => view.setUint8(8, 0)),
      compressed: changed((view) => view.setUint16(20, 85, true)),
      stereo: changed((view) => view.setUint16(22, 2, true)),
      "another rate": changed((view) => view.setUint32(24, 44_100, true)),
      "8 bits": changed((view) => view.setUint16(34, 8, true)),
      "a length that isn't true": changed((view) => view.setUint32(40, 7, true)),
      "half a sample": new Uint8Array([...wav(0.01), 0]),
    };
    for (const [what, sound] of Object.entries(bad)) expect(await answered(await send(sound)), what).toEqual([415, { error: "not_sound" }]);
    for (const type of ["audio/webm", "application/json", "audio/wave2", ""]) {
      expect(await answered(await send(wav(1), { "content-type": type })), type).toEqual([415, { error: "not_sound" }]);
    }
    expect(ai).not.toHaveBeenCalled();
  });

  it("is everybody but the signed-in page", async () => {
    expect((await send(wav(1), { cookie: "" })).status).toBe(401);
    expect((await send(wav(1), { origin: "https://evil.example" })).status).toBe(403);
    expect((await send(wav(1), { "x-hub-token": "" })).status).toBe(403);
    expect((await page.ask("GET", "hear")).status).toBe(404);
    expect(ai).not.toHaveBeenCalled();
  });

  it("is said in a way the page can act on", async () => {
    vi.useFakeTimers({ toFake: ["Date"], now: Date.now() - (Date.now() % 86_400_000) + 86_400_000 - 90_000 });
    ai.mockRejectedValue(upstream("3036: You have used up your daily free allocation of 10,000 neurons. Please upgrade."));
    const used = await send(wav(1));
    expect(used.headers.get("retry-after")).toBe("90");
    expect(await answered(used)).toEqual([429, { error: "used_up" }]);
    vi.useRealTimers();
    for (const message of ["3040: Capacity temporarily exceeded, please try again.", "3007: Request timeout", "AiError: 3040: Capacity"]) {
      ai.mockRejectedValue(upstream(message));
      const busy = await send(wav(1));
      expect(busy.headers.get("retry-after")).toBe("5");
      expect(await answered(busy)).toEqual([503, { error: "busy" }]);
    }
  });

  it("is anything else that goes wrong, without a word about it in the log", async () => {
    const log = vi.spyOn(console, "error").mockImplementation(() => undefined);
    for (const wrong of [upstream("5004: Invalid data: plumber"), new TypeError("plumber 12")]) {
      ai.mockRejectedValue(wrong);
      expect(await answered(await send(wav(1)))).toEqual([503, { error: "unavailable" }]);
    }
    ai.mockResolvedValue(new ReadableStream());
    expect((await send(wav(1))).status).toBe(503);
    expect(log.mock.calls).toEqual([["request failed", "InferenceUpstreamError"], ["request failed", "TypeError"], ["request failed", "Error"]]);
  });
});

it("leaves neither sound nor words behind", async () => {
  const logs = (["log", "info", "warn", "error", "debug"] as const).map((level) => vi.spyOn(console, level));
  const everything = async () => {
    const { results: tables } = await db.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE '\\_cf%' ESCAPE '\\'").all<{ name: string }>();
    const rows = await Promise.all(tables.map(({ name }) => db.prepare(`SELECT * FROM "${name}"`).all()));
    return JSON.stringify([rows.map(({ results }) => results), (await env.OAUTH_KV.list()).keys]);
  };
  const before = await everything();
  const response = await send(wav(3));
  expect(response.headers.get("cache-control")).toBe("no-store");
  expect(await response.json()).toEqual({ text: "Call the plumber." });
  expect(await everything()).toBe(before);
  for (const log of logs) expect(log).not.toHaveBeenCalled();
});
