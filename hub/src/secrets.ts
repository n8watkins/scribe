const utf8 = new TextEncoder();
const hex = (bytes: ArrayBuffer) => Array.from(new Uint8Array(bytes), (byte) => byte.toString(16).padStart(2, "0")).join("");

/** Whether two texts are equal, in a time that tells nothing about where they differ or how long they are. */
export async function same(a: string, b: string): Promise<boolean> {
  const [one, other] = await Promise.all([a, b].map((text) => crypto.subtle.digest("SHA-256", utf8.encode(text))));
  return crypto.subtle.timingSafeEqual(one!, other!);
}

/** A mark that only this password makes, for one purpose. Nobody can read the password from it. */
export async function mark(password: string, purpose: string): Promise<string> {
  const key = await crypto.subtle.importKey("raw", utf8.encode(password), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  return hex(await crypto.subtle.sign("HMAC", key, utf8.encode(purpose)));
}

/** What is stored of a random key or cookie, and what tells two texts apart. */
export async function hash(text: string): Promise<string> {
  return hex(await crypto.subtle.digest("SHA-256", utf8.encode(text)));
}

/** 256 random bits, as 43 letters, digits, `-` and `_`. */
export function randomKey(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  return btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}
