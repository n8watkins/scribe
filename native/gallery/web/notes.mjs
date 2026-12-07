// The comparison page's words: each control's title, in the page's order,
// and what the owner should know about it (what differs and why). Kept
// beside controls.mjs; the names are the gallery's (src/lib.rs).

export const ORDER = [
  "button-primary", "button-secondary", "button-ghost", "button-danger", "button-stop", "icon-button", "link",
];

export const TITLES = {
  "button-primary": "Button, primary",
  "button-secondary": "Button, secondary",
  "button-ghost": "Button, ghost",
  "button-danger": "Button, danger",
  "button-stop": "Button, stop",
  "icon-button": "Icon button and its tooltip",
  link: "Link in text (\"More\")",
};

// `note`: shown under the title. `states` and `noWeb`: for a control that
// has no counterpart on today's pages.
export const NOTES = {};
