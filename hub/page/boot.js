// @ts-check
"use strict";

{
  // Proves that a change comes from this page. Kept here only, never stored.
  let token = "";

  /** @type {Api} */
  const talk = async (method, path, body) => {
    const send = () =>
      fetch(`/api/${path}`, {
        method,
        cache: "no-store",
        credentials: "same-origin",
        ...(method !== "GET" && { headers: { "content-type": "application/json", "x-hub-token": token }, body: JSON.stringify(body ?? {}) }),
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

  startHub(talk);
}
