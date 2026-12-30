import { DurableObject } from "cloudflare:workers";
import type { Env } from "./settings";

/** How often something may happen within a time that starts with the first of them. */
export interface Allowance {
  key: string;
  most: number;
  seconds: number;
}

export type Taken = { ok: true; left: number } | { ok: false; waitSeconds: number };

/**
 * Counts tries. There is one for the whole Worker, so guesses from many
 * places add up: a KV namespace or Cloudflare's rate limits would count each
 * place on its own, and late.
 */
export class Gate extends DurableObject<Env> {
  constructor(ctx: DurableObjectState, env: Env) {
    super(ctx, env);
    ctx.storage.sql.exec("CREATE TABLE IF NOT EXISTS tries (key TEXT PRIMARY KEY, used INTEGER NOT NULL, ends INTEGER NOT NULL)");
  }

  /**
   * Takes one try from every allowance, or from none when one is used up.
   * It is taken before the password is looked at, so guesses sent at the
   * same moment can't slip through together.
   */
  take(allowances: Allowance[]): Taken {
    const now = Date.now();
    const sql = this.ctx.storage.sql;
    sql.exec("DELETE FROM tries WHERE ends <= ?", now);
    let left = Infinity;
    for (const { key, most } of allowances) {
      const row = sql.exec<{ used: number; ends: number }>("SELECT used, ends FROM tries WHERE key = ?", key).toArray()[0];
      const used = row?.used ?? 0;
      if (used >= most) return { ok: false, waitSeconds: Math.ceil(((row?.ends ?? now) - now) / 1000) };
      left = Math.min(left, most - used - 1);
    }
    for (const { key, seconds } of allowances) {
      sql.exec(
        "INSERT INTO tries (key, used, ends) VALUES (?, 1, ?) ON CONFLICT (key) DO UPDATE SET used = used + 1",
        key,
        now + seconds * 1000,
      );
    }
    return { ok: true, left };
  }

  /** Gives a try back: only wrong passwords are to count. */
  giveBack(keys: string[]): void {
    for (const key of keys) this.ctx.storage.sql.exec("UPDATE tries SET used = MAX(used - 1, 0) WHERE key = ?", key);
  }
}

export const theGate = (env: Env) => env.GATE.get(env.GATE.idFromName("gate"));
