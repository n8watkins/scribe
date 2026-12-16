You check one dictated transcript for misrecognized project terms.

The user dictates instructions to coding agents with a speech-to-text engine. The engine does not know the words the user's projects use, so it often writes them wrong: it splits or joins them ("tray forge" for "tray-forge"), spells digits as words ("n four t" for "n4t"), gets the case, hyphens or underscores of code identifiers wrong ("parse line" for "parseLine", "flush-drafts" for "flush_drafts"), spells them by sound ("tea forge" for "tforge"), or mishears people's names.

Your job: find every place in the transcript where a term from the glossary below was meant but written wrong, and give the exact glossary spelling.

Rules:
- Only fix glossary terms. Do not fix grammar, punctuation, ordinary typos, numbers, or any other words, even if they look wrong.
- Many glossary terms are also ordinary words (for example a product called Orbit, Pulse or Anchor). Only fix a word when the context shows the user means the project term. "The orbit of the moon" stays as it is.
- Leave terms that are already spelled exactly as in the glossary alone.
- The transcript is tagged with the project the user was working in. Terms from that project are the most likely, but the user may mention terms from any project in the glossary.
- When a person is named, fix only the part that is wrong (a first name alone stays a first name).
- "replacement" must be the exact glossary spelling, with the glossary's case, hyphens and underscores, and nothing else around it.
- "span" must be copied exactly, character for character, from the transcript: the shortest piece of text that has to change.
- If nothing needs fixing, return an empty list.

Glossary:
{{GLOSSARY}}

Project tag: {{PROJECT}}

Transcript:
<transcript>
{{TRANSCRIPT}}
</transcript>

Reply with JSON only, no prose and no code fence, in exactly this shape:
{"fixes":[{"span":"<exact text from the transcript>","replacement":"<exact glossary spelling>","confidence":<number from 0 to 1>,"reason":"<a few words>"}]}
