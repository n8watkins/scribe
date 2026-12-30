const utf8 = new TextEncoder();

/** Whether two texts are equal, in a time that tells nothing about where they differ or how long they are. */
export async function same(a: string, b: string): Promise<boolean> {
  const [one, other] = await Promise.all([a, b].map((text) => crypto.subtle.digest("SHA-256", utf8.encode(text))));
  return crypto.subtle.timingSafeEqual(one!, other!);
}

/** A mark that only this password makes, for one purpose. Nobody can read the password from it. */
export async function mark(password: string, purpose: string): Promise<string> {
  const key = await crypto.subtle.importKey("raw", utf8.encode(password), { name: "HMAC", hash: "SHA-256" }, false, ["sign"]);
  const bytes = new Uint8Array(await crypto.subtle.sign("HMAC", key, utf8.encode(purpose)));
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}
