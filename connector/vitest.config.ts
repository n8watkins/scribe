import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    cloudflareTest({
      main: "./src/index.ts",
      // Written out instead of read from `wrangler.jsonc`: that would load a
      // `.dev.vars` too, and a real password has no place in a test.
      miniflare: {
        compatibilityDate: "2026-12-15",
        compatibilityFlags: ["global_fetch_strictly_public"],
        kvNamespaces: ["OAUTH_KV"],
        durableObjects: { GATE: { className: "Gate", useSQLite: true } },
        bindings: { SHARE_DICTATIONS: "no" },
      },
    }),
  ],
  test: { include: ["test/**/*.test.ts"] },
});
