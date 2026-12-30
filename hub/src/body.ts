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

/** The JSON body, or the answer that refuses it. Reads no further than `most` bytes, whatever the sender says. */
export async function readJson(request: Request, most: number): Promise<{ value: Record<string, unknown> } | { refusal: Response }> {
  if (!/^application\/json\s*(;|$)/i.test(request.headers.get("content-type") ?? "")) return { refusal: problem(415, "json_only") };
  if (Number(request.headers.get("content-length") ?? 0) > most) return { refusal: problem(413, "too_big") };
  const parts: Uint8Array[] = [];
  let size = 0;
  if (request.body) {
    for await (const part of request.body as ReadableStream<Uint8Array>) {
      size += part.byteLength;
      if (size > most) return { refusal: problem(413, "too_big") };
      parts.push(part);
    }
  }
  try {
    const value: unknown = JSON.parse(await new Blob(parts as unknown as ArrayBuffer[]).text());
    if (typeof value === "object" && value !== null && !Array.isArray(value)) return { value: value as Record<string, unknown> };
  } catch {
    // The same answer as for JSON that isn't an object.
  }
  return { refusal: problem(400, "bad_request") };
}
