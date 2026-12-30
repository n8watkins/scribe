import { join } from "node:path";
import { cloudflareTest, readD1Migrations } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [
    cloudflareTest(async () => ({
      main: "./src/index.ts",
      // Written out instead of read from `wrangler.jsonc`: that would load a
      // `.dev.vars` too, and a real password has no place in a test.
      miniflare: {
        compatibilityDate: "2026-12-15",
        compatibilityFlags: ["global_fetch_strictly_public"],
        d1Databases: ["DB"],
        kvNamespaces: ["OAUTH_KV"],
        durableObjects: { GATE: { className: "Gate", useSQLite: true } },
        bindings: { MIGRATIONS: await readD1Migrations(join(import.meta.dirname, "migrations")) },
      },
    })),
  ],
  test: { include: ["test/**/*.test.ts"] },
});
