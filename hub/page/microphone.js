// @ts-check
"use strict";

/**
 * The microphone, as pieces of sound that `POST /api/hear` takes: WAV, one
 * channel, 16 bits, 16,000 samples a second, never over 28 seconds. A long
 * recording is cut where nobody speaks, and not a sample is lost or doubled
 * there. `openMicrophone` is the only name this file adds to the page.
 *
 * @typedef {object} MicrophoneEvents
 * @property {(level: number) => void} onLevel how loud it is, 0 to 1, about 15 times a second
 * @property {(piece: Blob) => void} onPiece each finished piece, in order
 * @property {() => void} [onEnd] the microphone went away by itself, and the last piece has been delivered
 *
 * @typedef {object} OpenMicrophone
 * @property {() => Promise<void>} stop delivers the last piece before it resolves
 * @property {() => void} cancel delivers nothing more
 */
const openMicrophone = (() => {
  const RATE = 16_000;
  /** 20 ms, the measure for finding quiet moments. A cut is always between two of them. */
  const FRAME = RATE / 50;
  const MOST = 28 * RATE;
  /** Longer pieces are understood better, so none ends before this unless the recording does. */
  const LEAST = 15 * RATE;
  /** This many frames without a voice are a pause. */
  const PAUSE = 20;
  /** And if there is no pause, the quietest moment of this length has to do. */
  const MOMENT = 10;
  /** 55 dB below the loudest there is: silence in any room. */
  const SILENCE = (32_768 * 10 ** (-55 / 20)) ** 2;

  /** @param {Int16Array} samples @param {number} start @param {number} end the mean of their squares */
  const power = (samples, start, end) => {
    let sum = 0;
    for (let at = start; at < end; at += 1) sum += /** @type {number} */ (samples[at]) ** 2;
    return end > start ? sum / (end - start) : 0;
  };

  /** From 60 dB below the loudest there is to 10 dB below it. @param {Int16Array} samples */
  const levelOf = (samples) => Math.max(0, Math.min(1, (10 * Math.log10(power(samples, 0, samples.length) / 32_768 ** 2 + 1e-12) + 60) / 50));

  class Cutter {
    samples = new Int16Array(MOST);
    length = 0;
    /** How loud each whole frame of `samples` is. @type {number[]} */
    frames = [];

    /** @param {Int16Array} block @returns {Int16Array<ArrayBuffer>[]} the pieces that are finished now */
    add(block) {
      const pieces = [];
      for (let from = 0; from < block.length; ) {
        const part = block.subarray(from, from + MOST - this.length);
        this.samples.set(part, this.length);
        this.length += part.length;
        from += part.length;
        for (let end = (this.frames.length + 1) * FRAME; end <= this.length; end += FRAME) this.frames.push(power(this.samples, end - FRAME, end));
        const cut = this.length >= LEAST ? this.findCut() : 0;
        if (cut > 0) pieces.push(this.take(cut * FRAME));
      }
      return pieces;
    }

    /** After how many frames to cut now, or 0 to go on. */
    findCut() {
      const { frames } = this;
      const speech = /** @type {number} */ (frames.toSorted((a, b) => a - b)[Math.floor(frames.length * 0.8)]);
      const quiet = Math.max(SILENCE, speech / 100);
      if (frames.slice(-PAUSE).every((loud) => loud < quiet)) return frames.length - PAUSE / 2;
      if (this.length < MOST) return 0;
      let best = 0;
      let least = Infinity;
      for (let start = LEAST / FRAME; start + MOMENT <= frames.length; start += 1) {
        const sum = frames.slice(start, start + MOMENT).reduce((a, b) => a + b, 0);
        if (sum < least) [best, least] = [start + MOMENT / 2, sum];
      }
      return best;
    }

    /** @param {number} count */
    take(count) {
      const piece = this.samples.slice(0, count);
      this.samples.copyWithin(0, count, this.length);
      this.length -= count;
      this.frames.splice(0, count / FRAME);
      return piece;
    }

    /** What is left at the end. */
    rest() {
      return this.length > 0 ? [this.take(this.length)] : [];
    }
  }

  /** With its bytes beside it: `sounds.js` has no time to read them out of a `Blob` when the page is left. @param {Int16Array} samples */
  function toWave(samples) {
    const bytes = new ArrayBuffer(44 + samples.byteLength);
    const header = new DataView(bytes);
    /** @param {number} at @param {string} text */
    const letters = (at, text) => [...text].forEach((sign, i) => header.setUint8(at + i, sign.charCodeAt(0)));
    letters(0, "RIFF");
    header.setUint32(4, 36 + samples.byteLength, true);
    letters(8, "WAVEfmt ");
    header.setUint32(16, 16, true);
    header.setUint16(20, 1, true);
    header.setUint16(22, 1, true);
    header.setUint32(24, RATE, true);
    header.setUint32(28, RATE * 2, true);
    header.setUint16(32, 2, true);
    header.setUint16(34, 16, true);
    letters(36, "data");
    header.setUint32(40, samples.byteLength, true);
    // WAV has the low byte first, and so has every device with a browser of today.
    new Int16Array(bytes, 44).set(samples);
    return Object.assign(new Blob([bytes], { type: "audio/wav" }), { wave: bytes });
  }

  /** Some microphones give only zeros at first, while they start. After this long, silence counts too. */
  const STARTING = 2000;
  const GIVE_UP = 10_000;

  /**
   * Resolves when sound arrives, so that no first word is lost. Call it right
   * after a press: browsers open no microphone without one. Rejects with the
   * browser's own error: `NotAllowedError`, `NotFoundError`, `NotReadableError`.
   * @param {MicrophoneEvents} events @returns {Promise<OpenMicrophone>}
   */
  return async ({ onLevel, onPiece, onEnd }) => {
    if (!navigator.mediaDevices) throw new DOMException("This browser gives no microphone here.", "NotFoundError");
    const context = new AudioContext();
    const cutter = new Cutter();
    let open = true;
    /** @type {MediaStream | undefined} */
    let stream;
    /** @type {WakeLockSentinel | undefined} */
    let awake;

    const release = () => {
      open = false;
      stream?.getTracks().forEach((track) => track.stop());
      void context.close().catch(() => undefined);
      void awake?.release().catch(() => undefined);
      removeEventListener("pagehide", leave);
      document.removeEventListener("visibilitychange", stayAwake);
    };
    /** @param {Int16Array<ArrayBuffer>[]} pieces */
    const deliver = (pieces) => pieces.forEach((piece) => onPiece(toWave(piece)));
    /** The page is going away: there is no time to ask the audio thread for its last few samples. */
    const leave = () => {
      if (!open) return;
      release();
      deliver(cutter.rest());
      onEnd?.();
    };
    /** A phone that goes to sleep stops the recording. The browser lets go of this whenever the page is out of sight. */
    const stayAwake = async () => {
      if (document.visibilityState !== "visible") return;
      const lock = await navigator.wakeLock?.request("screen").catch(() => undefined);
      if (open) awake = lock;
      else void lock?.release();
    };
    addEventListener("pagehide", leave);

    try {
      void context.resume().catch(() => undefined);
      stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1, echoCancellation: false, noiseSuppression: true, autoGainControl: true } });
      if (open) await context.audioWorklet.addModule("/microphone-worklet.js");
      if (!open) throw new DOMException("The page was left.", "AbortError");
      const node = new AudioWorkletNode(context, "microphone", { channelCount: 1, channelCountMode: "explicit" });

      /** @type {() => void} */
      let finished = () => undefined;
      /** @type {Promise<void>} */
      const last = new Promise((resolve) => (finished = resolve));
      await new Promise((/** @type {(nothing?: undefined) => void} */ resolve, reject) => {
        const begun = performance.now();
        const timer = setTimeout(() => reject(new DOMException("The microphone gives no sound.", "NotReadableError")), GIVE_UP);
        let hears = false;
        node.port.onmessage = ({ data }) => {
          if (!open) return;
          /** @type {Int16Array} */
          const samples = data.samples;
          if (!hears && (performance.now() - begun > STARTING || samples.some((sample) => sample !== 0))) {
            hears = true;
            clearTimeout(timer);
            resolve();
          }
          if (hears) {
            deliver(cutter.add(samples));
            onLevel(levelOf(samples));
          }
          if (data.last) finished();
        };
        // It reaches the speaker's end only so that every browser runs it: what comes out is silence.
        context.createMediaStreamSource(/** @type {MediaStream} */ (stream)).connect(node).connect(context.destination);
      });
      document.addEventListener("visibilitychange", stayAwake);
      void stayAwake();
      // A phone call takes the sound away for a while.
      context.onstatechange = () => void (open && context.state !== "running" && context.resume().catch(() => undefined));

      /** @type {Promise<void> | undefined} */
      let stopping;
      const stop = () =>
        (stopping ??= (async () => {
          if (!open) return;
          node.port.postMessage("stop");
          // An audio thread that was put to sleep doesn't answer.
          await Promise.race([last, new Promise((resolve) => setTimeout(resolve, 1000))]);
          if (!open) return;
          release();
          deliver(cutter.rest());
        })());
      for (const track of stream.getTracks()) track.addEventListener("ended", () => void (open && stop().then(onEnd)));
      return { stop, cancel: release };
    } catch (error) {
      release();
      throw error;
    }
  };
})();
