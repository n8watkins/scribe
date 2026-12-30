// @ts-check
"use strict";

{
  // Proves that a change comes from this page. Kept here only, never stored.
  let token = "";

  /** @type {Api} */
  const talk = async (method, path, body) => {
    // Sound goes as it is, everything else as JSON.
    const [type, content] = body instanceof Blob ? [body.type, body] : ["application/json", JSON.stringify(body ?? {})];
    const send = () =>
      fetch(`/api/${path}`, {
        method,
        cache: "no-store",
        credentials: "same-origin",
        ...(method !== "GET" && { headers: { "content-type": type, "x-hub-token": token }, body: content }),
      });
    let response = await send();
    let data = await response.json();
    if (response.status === 403 && data.error === "bad_token") {
      // Signed in again in another tab since this one was opened.
      const start = await talk("GET", "start");
      if (start.status !== 200) return start;
      response = await send();
      data = await response.json();
    }
    if (typeof data.token === "string") token = data.token;
    return { status: response.status, data };
  };

  /** @type {(talk: Api, microphone: typeof openMicrophone, sounds: ReturnType<typeof openSounds>) => void} */
  const start = startHub;
  start(talk, openMicrophone, openSounds());
}
