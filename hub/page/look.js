// @ts-check
"use strict";

/**
 * Dark or light, as this device does it or as the user chose here. Runs before
 * anything is drawn, so that the page never flashes in the other one.
 * @param {string} [choice] "dark", "light" or "" for the device's own
 */
function setLook(choice) {
  let chosen = choice;
  try {
    if (choice === undefined) chosen = localStorage.getItem("look") ?? "";
    else localStorage.setItem("look", choice);
  } catch {
    // No storage: the choice holds until the page is closed.
  }
  const root = document.documentElement;
  if (chosen === "dark" || chosen === "light") root.dataset.theme = chosen;
  else delete root.dataset.theme;
  const light = root.dataset.theme ? chosen === "light" : matchMedia("(prefers-color-scheme: light)").matches;
  document.querySelector('meta[name="theme-color"]')?.setAttribute("content", light ? "#d6dadf" : "#070b14");
}

setLook();
matchMedia("(prefers-color-scheme: light)").addEventListener("change", () => setLook(document.documentElement.dataset.theme ?? ""));
