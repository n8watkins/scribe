// @ts-check
/// <reference path="../test/worklet.d.ts" />
"use strict";

/**
 * Runs in the browser's audio thread, loaded by `microphone.js`. Brings the
 * microphone's samples from whatever rate the device has to 16,000 a second,
 * as 16-bit numbers. Doing that here instead of leaving it to the browser
 * gives the same sound in every one of them.
 */

const RATE = 16_000;
/** About 15 blocks a second: often enough for a level that moves. */
const BLOCK = Math.round(RATE / 15);
/** How far the filter looks to both sides, in waves of the highest sound that stays. */
const WAVES = 16;

/** @param {number} a @param {number} b @returns {number} */
const commonDivisor = (a, b) => (b === 0 ? a : commonDivisor(b, a % b));

class Microphone extends AudioWorkletProcessor {
  constructor() {
    super();
    const common = commonDivisor(sampleRate, RATE);
    // Sample k of the result lies at k * down / up in what comes in. Whole
    // numbers only, so nothing drifts in an hour.
    this.up = RATE / common;
    this.down = sampleRate / common;
    // Sounds too high for 16,000 samples a second have to go first, or they
    // would come back as other sounds.
    const keep = sampleRate > RATE ? (0.94 * RATE) / sampleRate : 1;
    this.half = Math.ceil(WAVES / keep);
    this.filter = makeFilter(this.up, this.half, keep);

    // What came in and is still needed. The first sample gets silence before it.
    this.input = new Float32Array(4096);
    this.filled = this.half;
    /** The next result's place in `input`, and how far past it in steps of 1 / up. */
    this.at = this.half;
    this.past = 0;

    this.block = new Int16Array(BLOCK);
    this.count = 0;
    this.done = false;
    this.port.onmessage = () => {
      if (this.done) return;
      this.done = true;
      this.take(new Float32Array(this.half));
      this.send(true);
    };
  }

  /** @param {Float32Array[][]} inputs */
  process(inputs) {
    if (this.done) return false;
    const samples = inputs[0]?.[0];
    if (samples) this.take(samples);
    return true;
  }

  /** @param {Float32Array} samples */
  take(samples) {
    if (this.filled + samples.length > this.input.length) {
      const larger = new Float32Array(2 * (this.filled + samples.length));
      larger.set(this.input.subarray(0, this.filled));
      this.input = larger;
    }
    this.input.set(samples, this.filled);
    this.filled += samples.length;

    const { input, filter, half } = this;
    const taps = 2 * half + 1;
    while (this.at + half < this.filled) {
      let sum = 0;
      for (let tap = 0, from = this.at - half, weight = this.past * taps; tap < taps; tap += 1) sum += /** @type {number} */ (input[from + tap]) * /** @type {number} */ (filter[weight + tap]);
      this.block[this.count] = Math.round(Math.max(-1, Math.min(1, sum)) * 32_767);
      this.count += 1;
      if (this.count === BLOCK) this.send(false);
      this.past += this.down;
      this.at += Math.floor(this.past / this.up);
      this.past %= this.up;
    }
    const over = this.at - half;
    input.copyWithin(0, over, this.filled);
    this.filled -= over;
    this.at = half;
  }

  /** @param {boolean} last */
  send(last) {
    this.port.postMessage({ samples: this.block.slice(0, this.count), last });
    this.count = 0;
  }
}

/**
 * One row of weights for every place between two samples that a result can
 * have: a windowed sinc, https://ccrma.stanford.edu/~jos/resample/
 * @param {number} places @param {number} half @param {number} keep
 */
function makeFilter(places, half, keep) {
  const taps = 2 * half + 1;
  const filter = new Float32Array(places * taps);
  for (let place = 0; place < places; place += 1) {
    const row = filter.subarray(place * taps, (place + 1) * taps);
    let sum = 0;
    for (let tap = 0; tap < taps; tap += 1) {
      const x = tap - half - place / places;
      const angle = (Math.PI * x) / (half + 1);
      const window = 0.42 + 0.5 * Math.cos(angle) + 0.08 * Math.cos(2 * angle);
      const weight = x === 0 ? 1 : Math.sin(Math.PI * keep * x) / (Math.PI * keep * x);
      row[tap] = weight * window;
      sum += weight * window;
    }
    for (let tap = 0; tap < taps; tap += 1) row[tap] = /** @type {number} */ (row[tap]) / sum;
  }
  return filter;
}

registerProcessor("microphone", Microphone);
