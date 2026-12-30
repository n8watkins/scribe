declare namespace Cloudflare {
  interface Env {
    OAUTH_KV: KVNamespace;
    GATE: DurableObjectNamespace<import("../src/gate").Gate>;
  }
  interface GlobalProps {
    mainModule: typeof import("../src/index");
  }
}

declare module "*?raw" {
  const text: string;
  export default text;
}
