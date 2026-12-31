import { forgetSessions } from "./access";
import { answer } from "./app";
import type { Env } from "./settings";
import { eraseOld } from "./store";

export { Gate } from "./gate";

/** As many as surely fit in the time a timer has. It runs every hour. */
const ERASE_AN_HOUR = 500;

export default {
  fetch: answer,
  async scheduled(_event, env) {
    const now = Date.now();
    await eraseOld(env.DB, now, ERASE_AN_HOUR);
    await forgetSessions(env.DB, now);
  },
} satisfies ExportedHandler<Env>;
