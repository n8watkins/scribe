/** What a browser's audio thread has: https://webaudio.github.io/web-audio-api/#AudioWorkletGlobalScope. TypeScript doesn't know it. */
declare const sampleRate: number;
declare class AudioWorkletProcessor {
  readonly port: MessagePort;
}
declare function registerProcessor(name: string, processor: new () => AudioWorkletProcessor & { process(inputs: Float32Array[][]): boolean }): void;
