/** Answers in JSON that no cache keeps, and bodies that can't be too big. */

export function json(value: unknown, status = 200, headers: Record<string, string> = {}): Response {
  return Response.json(value, {
    status,
    headers: {
      "cache-control": "no-store",
      "content-security-policy": "default-src 'none'; frame-ancestors 'none'",
      "cross-origin-resource-policy": "same-origin",
      "referrer-policy": "no-referrer",
      "x-content-type-options": "nosniff",
      ...headers,
    },
  });
}

export const problem = (status: number, error: string, more: object = {}) => json({ error, ...more }, status);

/** The whole body, or nothing if it has more than `most` bytes. Reads no further than that, whatever the sender says. */
export async function readBytes(request: Request, most: number): Promise<Uint8Array<ArrayBuffer> | null> {
  if (Number(request.headers.get("content-length") ?? 0) > most) return null;
  const parts: Uint8Array[] = [];
  let size = 0;
  if (request.body) {
    for await (const part of request.body as ReadableStream<Uint8Array>) {
      size += part.byteLength;
      if (size > most) return null;
      parts.push(part);
    }
  }
  const whole = new Uint8Array(size);
  let at = 0;
  for (const part of parts) {
    whole.set(part, at);
    at += part.byteLength;
  }
  return whole;
}

/** The JSON body, or the answer that refuses it. */
export async function readJson(request: Request, most: number): Promise<{ value: Record<string, unknown> } | { refusal: Response }> {
  if (!/^application\/json\s*(;|$)/i.test(request.headers.get("content-type") ?? "")) return { refusal: problem(415, "json_only") };
  const bytes = await readBytes(request, most);
  if (!bytes) return { refusal: problem(413, "too_big") };
  try {
    const value: unknown = JSON.parse(new TextDecoder().decode(bytes));
    if (typeof value === "object" && value !== null && !Array.isArray(value)) return { value: value as Record<string, unknown> };
  } catch {
    // The same answer as for JSON that isn't an object.
  }
  return { refusal: problem(400, "bad_request") };
}
