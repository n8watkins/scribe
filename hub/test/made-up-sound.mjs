// Sounds for the made-up microphone: nobody's voice, and the same every time.

/** The same numbers every time, from -1 to 1. */
function random(seed) {
  let state = seed;
  return () => {
    state = (Math.imul(state, 1_664_525) + 1_013_904_223) | 0;
    return state / 2 ** 31;
  };
}

/** Noise below 2 kHz that comes in syllables, with silence wherever `isPause` says so. */
export function speech(seconds, rate, isPause) {
  const next = random(7);
  const samples = new Int16Array(Math.round(seconds * rate));
  const every = rate / 4000;
  let [from, to, index] = [next(), next(), 0];
  for (let at = 0; at < samples.length; at += 1) {
    while (at >= (index + 1) * every) [from, to, index] = [to, next(), index + 1];
    if (isPause(at / rate)) continue;
    const part = at / every - index;
    samples[at] = (from + (to - from) * part) * 9000 * (0.55 + 0.45 * Math.sin((at / rate) * 25));
  }
  return samples;
}

export const bytesOf = (samples) => Buffer.from(samples.buffer, samples.byteOffset, samples.byteLength);

export function wave(samples, rate) {
  const header = Buffer.alloc(44);
  header.write("RIFF", 0);
  header.writeUInt32LE(36 + samples.byteLength, 4);
  header.write("WAVEfmt ", 8);
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(rate, 24);
  header.writeUInt32LE(rate * 2, 28);
  header.writeUInt16LE(2, 32);
  header.writeUInt16LE(16, 34);
  header.write("data", 36);
  header.writeUInt32LE(samples.byteLength, 40);
  return Buffer.concat([header, bytesOf(samples)]);
}
