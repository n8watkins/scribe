// @ts-check
"use strict";

/**
 * The sound of what was recorded here. It stays in this browser, on this
 * device, and never goes to the hub. `openSounds` is the only name this file
 * adds to the page.
 *
 * It is in IndexedDB and not in the browser's private file system: there, some
 * browsers in use can write files only from a worker, and a piece and its
 * place in the list couldn't be stored in one step.
 *
 * What is stored are the bytes and not the `Blob`: Chrome loses a `Blob` that is
 * written while the page is being left, and stores bytes.
 *
 * @typedef {Blob & { wave?: ArrayBuffer }} Piece with its bytes at hand, if it comes from `microphone.js`
 * @typedef {{ id: string, seconds: number, made: number, pieces: number, note: boolean }} Kept `note` if it is to be one
 * @typedef {{ pieces: number, text: string, saved: boolean }} Heard
 * @typedef {Kept & { heard: number, text: string, saved: boolean, busy: boolean }} Recording
 *   `heard` of its pieces are `text` already, `saved` once the hub has all of it, `busy` while a page works on it
 * @typedef {{ seconds: number, open(): Promise<Blob | null> }} Sound
 *
 * @typedef {object} Sounds
 * @property {(id: string, piece: Piece) => Promise<void>} add writes the next piece of a recording, a WAV from `microphone.js`. Rejects with a `QuotaExceededError` when the device is full. After that it takes no more of this recording, so what is kept has no gap
 * @property {(id: string, note: boolean) => Promise<void>} mark whether it is to be a note, at any time, also before its first piece
 * @property {(id: string) => Promise<Sound | null>} find
 * @property {(id: string, at: number) => Promise<Blob | null>} piece one piece as it was added, the first is 0
 * @property {(id: string) => Promise<void>} drop
 * @property {() => Promise<Recording[]>} list newest first
 * @property {(id: string, howMany: number, text: string) => Promise<void>} heard so many pieces are text now, and this is all of it
 * @property {(id: string) => Promise<void>} saved the hub has its words
 * @property {(id: string) => Promise<void>} leave this page stops working on it, finished or not
 * @property {(id: string) => Promise<void>} free once no page works on it
 * @property {() => Promise<{ used: number, free: number } | null>} room in bytes, as far as the browser tells. Chrome may say 10 GB are free when they aren't: only `add` knows
 */
const openSounds = (() => {
  const HEADER = 44;
  const BYTES_A_SECOND = 32_000;

  /** @template T @param {IDBRequest<T>} request @returns {Promise<T>} */
  const answer = (request) =>
    new Promise((resolve, reject) => {
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });

  /** @param {string} id every piece of it */
  const piecesOf = (id) => IDBKeyRange.bound([id, 0], [id, Infinity]);

  /** @type {Promise<IDBDatabase> | null} */
  let database = null;
  const connect = () =>
    (database ??= new Promise((/** @type {(db: IDBDatabase) => void} */ resolve, reject) => {
      const request = indexedDB.open("scribe-hub-sounds", 1);
      request.onupgradeneeded = () => {
        request.result.createObjectStore("recordings", { keyPath: "id" });
        request.result.createObjectStore("pieces");
        // By itself, so that a piece can be written without reading anything first.
        request.result.createObjectStore("heard");
      };
      request.onsuccess = () => {
        const db = request.result;
        // The browser may close it, and a newer page in another tab may need it closed.
        db.onclose = () => (database = null);
        db.onversionchange = () => {
          db.close();
          database = null;
        };
        resolve(db);
      };
      request.onerror = () => reject(request.error);
    }).catch((error) => {
      database = null;
      throw error;
    }));

  /**
   * Everything that `work` asks for happens, or nothing of it. It counts once
   * it is on the disk.
   * @template T
   * @param {IDBTransactionMode} mode
   * @param {(stores: { recordings: IDBObjectStore, pieces: IDBObjectStore, heard: IDBObjectStore }) => Promise<T>} work
   * @returns {Promise<T>}
   */
  async function step(mode, work, again = true) {
    const db = await connect();
    /** @type {IDBTransaction} */
    let transaction;
    try {
      transaction = db.transaction(["recordings", "pieces", "heard"], mode, { durability: "strict" });
    } catch (error) {
      // Phones close the connection while the page is out of sight, and don't always say so.
      database = null;
      if (again) return step(mode, work, false);
      throw error;
    }
    const complete = new Promise((resolve, reject) => {
      transaction.oncomplete = resolve;
      transaction.onabort = () => reject(transaction.error ?? new DOMException("Nothing was stored.", "AbortError"));
    });
    // What the transaction says is the reason. The request in it that failed only says that it did.
    const result = work({ recordings: transaction.objectStore("recordings"), pieces: transaction.objectStore("pieces"), heard: transaction.objectStore("heard") });
    result.catch(() => {
      try {
        transaction.abort();
      } catch {
        // Over already.
      }
    });
    complete.catch(() => undefined);
    const [value] = await Promise.all([result, complete]);
    return value;
  }

  /**
   * One WAV of all pieces. Each is handed to the browser before the next one is
   * read: it keeps large `Blob`s on the disk, and only one piece is here at a time.
   * @param {IDBObjectStore} pieces @param {Kept} recording
   */
  async function join(pieces, { id, pieces: count }) {
    /** @type {DataView<ArrayBuffer> | undefined} */
    let header;
    const parts = [];
    let size = 0;
    for (let at = 0; at < count; at += 1) {
      /** @type {ArrayBuffer} */
      const bytes = await answer(pieces.get([id, at]));
      header ??= new DataView(bytes.slice(0, HEADER));
      parts.push(new Blob([new Uint8Array(bytes, HEADER)]));
      size += bytes.byteLength - HEADER;
    }
    if (!header) return null;
    header.setUint32(4, HEADER - 8 + size, true);
    header.setUint32(40, size, true);
    return new Blob([header, ...parts], { type: "audio/wav" });
  }

  /** @returns {Sounds | undefined} nothing in a browser without such a storage */
  return () => {
    if (!globalThis.indexedDB) return undefined;
    // Now, and not at the first piece: that one may come while the page is left.
    connect().catch(() => undefined);
    /** Recordings with a piece that couldn't be written, and why. @type {Map<string, unknown>} */
    const broken = new Map();
    /** What this page has written pieces of. @type {Map<string, Kept>} */
    const known = new Map();
    /** Which are to be notes. @type {Map<string, boolean>} */
    const notes = new Map();
    /** The piece before, so that none is written after one that failed. @type {Promise<unknown>} */
    let before = Promise.resolve();

    /**
     * What this page works on. Other tabs see it by the browser's locks, which
     * go away by themselves when a page does.
     * @type {Map<string, { release: () => void, released: Promise<unknown> }>}
     */
    const mine = new Map();
    /** @param {string} id */
    const lockOf = (id) => `recording ${id}`;
    /** @param {string} id */
    const hold = (id) => {
      if (mine.has(id)) return;
      /** @type {() => void} */
      let release = () => undefined;
      /** @type {Promise<void>} */
      const until = new Promise((resolve) => (release = resolve));
      mine.set(id, { release, released: Promise.resolve(navigator.locks?.request(lockOf(id), () => until)).catch(() => undefined) });
    };
    /** @param {string} id */
    const leave = async (id) => {
      const lock = mine.get(id);
      mine.delete(id);
      lock?.release();
      await lock?.released;
    };

    /** @param {string} id @param {(now: Heard) => Heard} change */
    const note = (id, change) =>
      step("readwrite", async ({ recordings, heard }) => {
        const [has, now] = await Promise.all([answer(recordings.getKey(id)), answer(heard.get(id))]);
        if (has) heard.put(change(now ?? { pieces: 0, text: "", saved: false }), id);
      });

    /** @param {string} id @param {Piece} piece */
    const write = async (id, piece) => {
      if (broken.has(id)) throw broken.get(id);
      try {
        const bytes = piece.wave ?? (await piece.arrayBuffer());
        delete piece.wave;
        const has = known.get(id);
        try {
          await put(id, bytes, has);
        } catch (error) {
          // It has pieces from before this page was opened.
          if (has || /** @type {DOMException} */ (error).name !== "ConstraintError") throw error;
          return await put(id, bytes, await step("readonly", ({ recordings }) => answer(recordings.get(id))));
        }
        // Without it, the browser may clear all of this when the device gets full.
        if (!has) void navigator.storage?.persist?.().catch(() => false);
      } catch (error) {
        broken.set(id, error);
        throw error;
      }
    };

    /**
     * All of it in one go: when the page is left, there is no time to wait for
     * an answer.
     * @param {string} id @param {ArrayBuffer} bytes @param {Kept | undefined} has nothing for a new recording
     */
    const put = async (id, bytes, has) => {
      const { seconds, made, pieces: count } = has ?? { seconds: 0, made: Date.now() - ((bytes.byteLength - HEADER) / BYTES_A_SECOND) * 1000, pieces: 0 };
      const now = { id, seconds: seconds + (bytes.byteLength - HEADER) / BYTES_A_SECOND, made, pieces: count + 1, note: notes.get(id) ?? has?.note ?? false };
      await step("readwrite", async ({ recordings, pieces }) => {
        if (has) recordings.put(now);
        else recordings.add(now);
        pieces.add(bytes, [id, count]);
        pieces.transaction.commit();
      });
      known.set(id, now);
    };

    return {
      add(id, piece) {
        hold(id);
        const written = before.then(() => write(id, piece));
        before = written.catch(() => undefined);
        return written;
      },

      mark(id, note) {
        notes.set(id, note);
        const written = before.then(async () => {
          const has = known.get(id);
          // Its first piece will say it.
          if (!has || has.note === note) return;
          const now = { ...has, note };
          await step("readwrite", async ({ recordings }) => void recordings.put(now));
          known.set(id, now);
        });
        before = written.catch(() => undefined);
        return written;
      },

      async find(id) {
        /** @type {Kept | undefined} */
        const recording = await step("readonly", ({ recordings }) => answer(recordings.get(id)));
        if (!recording) return null;
        return {
          seconds: recording.seconds,
          open: () =>
            step("readonly", async ({ recordings, pieces }) => {
              /** @type {Kept | undefined} */
              const now = await answer(recordings.get(id));
              return now ? join(pieces, now) : null;
            }),
        };
      },

      async piece(id, at) {
        /** @type {ArrayBuffer | undefined} */
        const bytes = await step("readonly", ({ pieces }) => answer(pieces.get([id, at])));
        return bytes ? new Blob([bytes], { type: "audio/wav" }) : null;
      },

      async drop(id) {
        await before;
        await step("readwrite", async ({ recordings, pieces, heard }) => {
          recordings.delete(id);
          pieces.delete(piecesOf(id));
          heard.delete(id);
        });
        known.delete(id);
        notes.delete(id);
        broken.delete(id);
        await leave(id);
      },

      async list() {
        const [all, ids, notes] = await step("readonly", ({ recordings, heard }) =>
          Promise.all([
            answer(/** @type {IDBRequest<Kept[]>} */ (recordings.getAll())),
            answer(heard.getAllKeys()),
            answer(/** @type {IDBRequest<Heard[]>} */ (heard.getAll())),
          ]),
        );
        const byId = new Map(ids.map((id, at) => [id, notes[at]]));
        const locks = new Set((await navigator.locks?.query())?.held?.filter(({ mode }) => mode === "exclusive").map(({ name }) => name));
        return all
          .map((one) => {
            const { pieces = 0, text = "", saved = false } = byId.get(one.id) ?? {};
            return { ...one, heard: Math.min(pieces, one.pieces), text, saved, busy: mine.has(one.id) || locks.has(lockOf(one.id)) };
          })
          .sort((a, b) => b.made - a.made);
      },

      heard(id, howMany, text) {
        hold(id);
        return note(id, (now) => ({ ...now, pieces: howMany, text }));
      },

      async saved(id) {
        await note(id, (now) => ({ ...now, saved: true }));
        await leave(id);
      },

      leave,

      // Shared: any number of pages may wait, and none of them counts as working on it.
      async free(id) {
        if (!navigator.locks) throw new DOMException("This browser can't tell.", "NotSupportedError");
        await navigator.locks.request(lockOf(id), { mode: "shared" }, () => undefined);
      },

      async room() {
        const { usage, quota } = (await navigator.storage?.estimate?.().catch(() => null)) ?? {};
        return usage === undefined || quota === undefined ? null : { used: usage, free: Math.max(0, quota - usage) };
      },
    };
  };
})();
