// @ts-check
/**
 * Made-up notes and transcriptions, always the same ones, for the preview and
 * the check of the page. Nobody said any of this.
 *
 * @typedef {{ id: string, kind: "note" | "dictation", text: string, summary: string, made: number, device: 0 | 1 }} MadeUp
 */

const MINUTE = 60_000;
const DAY = 24 * 60 * MINUTE;

/** Minutes ago, kind, device (0 the PC, 1 the phone), text, summary. @type {[number, "note" | "dictation", 0 | 1, string, string?][]} */
const FIRST = [
  [12, "note", 1, "Ask the framing shop if they can match the walnut on the old mirror. If not, black is fine."],
  [48, "dictation", 0, "Hi Maya, thanks for sending the drawings over. The second one is the one I'd go with. Could you move the window a little to the left, so that the desk fits under it? Everything else looks good to me."],
  [75, "dictation", 0, "Rename the export button to Download, and move it next to the search field."],
  [
    130,
    "note",
    0,
    "Ideas for the workshop on Saturday.\n\nStart with something everybody can finish in ten minutes, so nobody sits there waiting. Then the longer piece in pairs. Bring the good scissors, the ones from the kitchen drawer don't cut felt.\n\nThings to buy:\n- felt in three colors, not the thin kind\n- two more cutting mats\n- tape that comes off again\n- coffee, and something for people who don't drink coffee\n\nAt the end, ask everyone for one thing to change. Last time the best ideas came while cleaning up.",
    "Plan for Saturday's workshop: a short first task, then a longer one in pairs. Buy felt, two cutting mats, removable tape and drinks. Ask for one improvement at the end.",
  ],
  [205, "dictation", 0, "Can we move our call to Thursday at ten? I have to be at the garage in the morning and I don't know how long that takes."],
  [1500, "note", 1, "The song from the cafe: something about a lighthouse, slow, a woman singing, piano only."],
  [1530, "dictation", 0, "The test fails because the date is read in the wrong time zone. Use the day of the person who wrote the note, not the day of the server."],
  [1610, "note", 0, "Garden: the beans need the net before the end of the month. The left bed gets no sun after four, so lettuce there, not tomatoes."],
  [1690, "dictation", 1, "I'm running about fifteen minutes late, please start without me."],
  [2950, "note", 0, "Read the lease again before signing. Questions: who pays for the boiler, how much notice, is the bike room included?"],
  [3010, "dictation", 0, "Dear team, the new version is ready to try. The search is faster and finds parts of words now. Please tell me about anything that looks odd, even if it is small."],
  [4400, "note", 1, "Gift for Dad: the book about bridges, or a day at the boat museum. Ask Lena which one he already mentioned."],
  [4460, "dictation", 0, "https://example.com/a-very-long-address/that-goes-on/and-on/without-a-single-space/so-the-page-has-to-break-it-somewhere?and=it&does=not&overflow=true"],
];

const WHO = ["Maya", "Jonas", "the landlord", "Lena", "the bike shop", "Priya", "the dentist", "Tom", "the library", "our neighbor"];
const WHAT = ["the drawings", "the invoice", "the spare key", "the train tickets", "the second draft", "the projector", "the recipe", "the parcel", "the meeting notes", "the paint samples"];
const WHEN = ["before lunch", "on Friday", "next week", "tonight", "after the holidays", "by the end of the month", "tomorrow morning", "when it stops raining"];
/** @type {((who: string, what: string, when: string) => string)[]} */
const NOTES = [
  (who, what, when) => `Remember to ask ${who} about ${what} ${when}.`,
  (who, what) => `Idea: give ${who} ${what} as a surprise, wrapped in a map.`,
  (who, what, when) => `${what[0]?.toUpperCase()}${what.slice(1)}: still open. Call ${who} ${when} and write down the answer this time.`,
  (who, what, when) => `Two things for ${who}.\nFirst, ${what}. Second, whether we meet ${when} or not.`,
];
/** @type {((who: string, what: string, when: string) => string)[]} */
const SAID = [
  (who, what, when) => `Could you send ${what} to ${who} ${when}? No hurry if it doesn't work out.`,
  (who, what, when) => `Thanks, that helps a lot. I'll talk to ${who} about ${what} and get back to you ${when}.`,
  (_, what, when) => `Sounds good. Let's do that ${when}, and please bring ${what}.`,
  (who, what, when) => `I had a look at ${what}. Most of it is fine, but the last part doesn't match what ${who} told us, so I'd rather wait with it. If you have a different idea, tell me ${when} and we can still change it.`,
  (_, what) => `Add a line about ${what} to the summary, and make the title shorter.`,
];

/**
 * Newest first.
 * @param {number} now @param {number} [many]
 * @returns {MadeUp[]}
 */
export function madeUp(now, many = 2000) {
  // Always the same numbers: https://en.wikipedia.org/wiki/Linear_congruential_generator
  let seed = 7;
  const pick = (/** @type {number} */ below) => {
    seed = (seed * 48271) % 2147483647;
    return seed % below;
  };
  /** @type {MadeUp[]} */
  const all = FIRST.map(([ago, kind, device, text, summary = ""], at) => ({ id: `tx_first_${at}`, kind, text, summary, made: now - ago * MINUTE, device }));
  let made = now - 3.4 * DAY;
  for (let at = all.length; at < many; at += 1) {
    made -= (4 + pick(420)) * MINUTE;
    const isNote = pick(7) === 0;
    const forms = isNote ? NOTES : SAID;
    const form = /** @type {(typeof NOTES)[number]} */ (forms[pick(forms.length)]);
    const text = form(/** @type {string} */ (WHO[pick(WHO.length)]), /** @type {string} */ (WHAT[pick(WHAT.length)]), /** @type {string} */ (WHEN[pick(WHEN.length)]));
    all.push({ id: `tx_made_up_${at}`, kind: isNote ? "note" : "dictation", text, summary: "", made, device: pick(5) === 0 ? 1 : 0 });
  }
  return all;
}

export const DEVICES = ["Office PC", "Phone"];
