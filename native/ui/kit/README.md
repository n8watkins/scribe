# Scribe's native widget kit

The Slint controls the native Windows window is built from (Phase 3, Stage 1b of `PHASE3-PLAN`).
Each one began as a copy of a control of the Tauri app's window ("today's" below: `app/src/App.css` and the components that use it, as of December 2026); the two may differ since.
Pages build from these pieces only; a page that needs something new asks for it here.

## Rules

- Colors come from `Theme` only: `Theme.p.<token>` for the theme's palette (the `--scribe-*` variables without the prefix), `Theme.line(alpha)` and the other fixed colors App.css keeps the same in every theme.
  No widget names a hex color of its own except the few Chromium draws itself, which are tokens too (`Theme.placeholder`, `Theme.native-*`, `Theme.focus-*`).
- The shell sets `Theme.name` from the setting (`midnight`, `ocean`, `slate`, `emerald`, `violet`, `daylight` for Pewter, `custom`) and `Theme.custom` from the five custom colors; `Presets.custom` derives the rest as `customTheme.ts` does.
- Text goes through `Label` (one line) and `WrapLabel` (wrapping): they put the baseline where Chromium does and measure widths exactly.
  A paragraph with a link after its last word is a `FlowText` (give it the words; Slint cannot say where a text's last line ends).
- Keyboard focus shows Chromium's ring (`FocusRing`) only when it came from the keyboard, as `:focus-visible` does; fields show the accent border and ring (`FieldRing`).
- A 1 px border is `Theme.hairline`, and a size or padding that counts the border counts `Theme.hairline` (`8px + Theme.hairline`, not `9px`): WebView2 draws a 1 CSS px border as one whole device pixel at 125% and 150% (0.8 and 0.67 px), so every bordered box is that much smaller there (measured on History in Stage 4). The shell sets `Theme.device-scale`; at 100% and 200% `hairline` is 1 px, so the golden pictures do not change.
- A disabled control is drawn in opaque colors already faded toward `Theme.under` (`Theme.dim`), because Slint's software renderer fades each shape on its own; set `Theme.under` to what is behind a region when it is not a card.
- Options of a group (segmented control, tabs, radios) are one Tab stop with the arrow keys inside, as Traybay's kit does.
- Approved differences from today: the backdrop blur of the sidebar and the dialog scrim is a flat color; the color picker is `ColorField` (a swatch, a palette and the hex code); the drop-down list and the date filter's calendar are the kit's own.

## The pieces

| File | Controls |
|---|---|
| `theme.slint` | `Theme`, `Presets`, `Palette`, `ThemeName`, `CustomColors` |
| `base.slint` | `Label`, `WrapLabel`, `SpokenLabel`, `Icon` (Lucide, `icons/`), `FocusRing`, `FieldRing`, `Tip` and `TooltipLayer` |
| `buttons.slint` | `Pressable`, `Button` (primary, secondary, ghost, compact, danger, stop, update), `IconButton`, `LinkButton`, `TextButton` |
| `choices.slint` | `Toggle`, `Checkbox`, `Radio`, `Segmented`, `Slider` |
| `fields.slint` | `TextField`, `Editor`, `SearchField`, `SettingsSearch` |
| `select.slint` | `DropDown` |
| `date.slint` | `DateFilter` |
| `color.slint` | `ColorField` |
| `status.slint` | `Badge`, `StatusDot`, `Kbd`, `ProgressBar`, `Meter`, `InlineNotice` |
| `layout.slint` | `Card`, `CardFace`, `SectionHeading`, `SettingRow`, `SettingBlock`, `ListRow`, `Disclosure`, `FlowText` |
| `nav.slint` | `SidebarItem`, `SidebarGroupLabel`, `Tabs`, `ThemeCard` |
| `dialog.slint` | `ModalScrim`, `Dialog` |
| `scroll.slint` | `ScrollArea` |

`kit.slint` exports them all.

History (Stage 4) added what a list page needs, with no change to how any control looked: six icons (`archive`, `layers`, `list-checks`, `square-check-big`, `settings`, `save`), `has-focus` on `IconButton`, `TextButton` and `Checkbox` (a list scrolls the focused row into view), a `controlled` `Checkbox` whose `checked` stays bound to a row, tooltips that open below (`tip-below`, a list's first row), `Editor`'s `font-size` and `line-height`, `DateFilter`'s `caption` apart from its accessible `label`, and `TextButton`'s default action (a screen reader's "click").
`WrapLabel` with `max-lines` measures one line high; give it its height from the same text measured without `max-lines` (History's clamp), and give a text with line breaks one `WrapLabel` per line.
The window puts one `TooltipLayer` last, so tooltips draw above everything.
`quiet` on `TextButton` (muted until it is hovered or focused) is for an action that every row of a list repeats, as "Make this a note"; no golden picture of the kit changed.

Words (Stage 4) added five icons (`filter`, `type`, `scissors`, `clipboard-copy`, `file-up`), `SearchField`'s `boxed` (`.replacements-search`: a 14 px search icon in a bordered box whose border and ring follow the focus; its click area lies under the text, so a click still places the caret), `Editor`'s `bottom-padding` (the room under the text it scrolls through) and `compact` on `SettingBlock` (as `SettingRow`'s: 5 px above and below, the description 12 px on 1.3 lines); no golden picture changed.
It uses `FlowText`'s `strong-words` for "Not used by Parakeet." and `SettingRow`'s and `SettingBlock`'s `more-label` for today's "More about <setting>".
Appearance (Stage 4) added `boxed` to `ColorField` (today's color input box itself, 96 x 28 by default, the color inside as Chromium draws it, and the hex code to type in the palette, focused with the code selected when it opens; Enter and Escape close it), `opened` and `closed` on `ColorField`, palette swatches that are buttons named by their code (`swatch-names`), reached by Tab, picked by Enter, Space or a screen reader, with Escape closing the palette, `select-all()` on `TextField`, `large` on `ThemeCard` (the Large window's thicker card) with its borders and padding through `Theme.hairline`, `icon-size` on `Card` and `SectionHeading` (the 15 px palette of "Color theme"), and the `maximize` icon (Lucide's `maximize-2`); no golden picture changed.

General (Stage 4) added `compact` to `Card` and `SettingRow` (the Compact window's `@media (max-height: 660px)`: 8 px card padding above and below, 6 px under the heading, rows 4 px apart, a row's 5 px padding, 32 px minimum and 12 px description on 1.3 lines), and a `Card` stretched taller than its rows keeps them at the top, as a block does (a grid row's two cards are as tall as the taller one); no golden picture changed.

About (Stage 4) added four icons (`clock`, `sticky-note`, `replace`, `scroll-text`; it also uses `arrow-up-right` and `clipboard-copy`, which Home and Words added), `icon-after` on `Button` (its icon after the text, as "Open General" has its arrow) and `icon-size` on `Tabs` (16 px on About's, 15 by default); no golden picture changed.

Dictation (Stage 4) added the `panel-top` icon, and `DropDown`'s open list now takes the keyboard when it opens and picks a row with one click (its key handler lay over the rows and swallowed the first press), and `Segmented`'s chosen option is the selected tab to UI Automation and a screen reader (it was only checked, which Windows does not report for a tab) and counts its borders, its options' included, as `Theme.hairline` (it was up to 4 device px wider than today's at 150%), and its arrow keys take the focus to the option they choose, once the control is enabled again (the focus stayed on the old option, so Tab stopped a second time in the control); no golden picture changed.

Your data (Stage 4) added three icons (`hard-drive`, `upload`, `file-json`), `ButtonKind.ghost-danger` (`.ghost-button.danger`: the ghost's clear face with the faint red text and border), `active` on `IconButton` (the accent icon and border of `.icon-button.is-copied`), and a fix to `FlowText`'s word-by-word paragraph: each word is one line box tall, where the flexbox had taken its height from `Label`'s hidden measuring text and put a second line about 117 px down, out of sight; no golden picture changed.
It also made `Pressable` (every button, switch, check box and link) act on a key's first press only: a held Space or Enter repeats, and a repeat landed on the danger dialog the first press had opened and confirmed it.
And it added `SpokenLabel`, a `WrapLabel` a screen reader says as a text of its own, for `SettingRow`'s amber `blocked` note, which no control's name or description carried (a plain `WrapLabel` is silent, as its text is usually a row's description already).
Home (Stage 4) added the `arrow-up-right` icon (the status cards' corner arrow; today's cards hide their own icons at every size), `failed` on `Kbd` (a hotkey that did not register: a red edge all round and red text, with its own golden sheet `kbd-failed`) and `gallery/tests/icons.rs`, which checks that every icon has its file and its line in `icons.mjs`; no golden picture changed.

A kit pull request of its own (2026-12-08) made one version of two faults pages had each patched: `FlowText`'s words and link are one line box tall (`height`, replacing Your data's `min-height` and `max-height`) and its lines keep to the top where the flexbox makes fewer lines than the measured paragraph; and `Tabs` left the keyboard focus on the old tab when an arrow key opened another, so the opened tab now takes it, as `Segmented` does.
It added `link-label` to `FlowText` and `more-label` to `SettingRow` and `SettingBlock` (the link's name for a screen reader, its text by default), `strong-words` to `FlowText` (the first words in bold; the paragraph is then laid out word by word and is as tall as its lines), and `live` to `InlineNotice`, a live region (assertive for an error, polite otherwise) so a notice that appears is read out.
`tests/kit.rs` in the gallery checks these on the headless platform; the only new golden pictures are `flow-text`'s.

Microphone (Stage 4) added `font-size` and `font-weight` to `DropDown` (a `select` takes its label's font: the microphone's is 11 px at 760), gave `SettingRow` `wrap-label` (off by default then; every row wraps since, below), and drew `Badge`'s border and `Disclosure`'s line as `Theme.hairline` (both were a literal 1 px, a device pixel too wide at 150 percent in the Windows look); no golden picture changed.
A `Disclosure`'s content takes room while closed when its rows have a least height: put them under `if open:` (Microphone's "Advanced timing").
GitHub backup (Stage 4) added two icons, `git-branch` (the GitHub destination and "Connect GitHub") and `cloud-off` (the "Unavailable" badge), and `focus-visible` on `Button` (a button swapped for another hands the focus on only when it came from the keyboard); no golden picture changed.
`gallery/tests/icons.rs` checks that every icon file is one `web/icons.mjs` writes and one `Icon` draws.

Hotkeys (Stage 4) added the `rotate-ccw` icon, `dense` on `Button` (the Hotkeys toolbar's 26 px buttons: 9 px a side, 11.5 px text; specimen `button-dense`), and `dense` and `label` on `Segmented` (2 px of padding and 22 px options, 28 px in all, the Press and Release choice; specimen `segmented-dense`; `label` is the group's accessible name); no golden picture changed.

Models and language (Stage 4) added two icons, `languages` and `cpu` (it uses Your data's `hard-drive` too); no golden picture changed.

Two kit faults the Windows look found were fixed for every page (2026-12-12).
`SettingRow` (and `SettingBlock`) always wrap a name too long for the row, as today's `.settings-row strong`; `wrap-label` is gone (it was off by default, so Developer's hotkeys row in the Compact window read "Load my productio…").
`FlowText` puts a "More" that follows the words on the line they end, as a More inside a wrapped paragraph already was; it drew it 1 CSS px lower, 1 to 2 device pixels at 100 to 150 percent.
The `card` specimen's two Mores moved up that pixel; Developer's and Models and language's golden pictures were refreshed for the same reason, and Developer's look no longer excuses either fault.

Local AI (Stage 4) added `blocked` to `SettingBlock` (the amber "Not used while Use local AI is off." under a stacked row's words, as `SettingRow`'s, a `SpokenLabel` read by a screen reader as today's `role="note"`), the `wand` icon (Lucide's `wand-2`), and a `Badge` whose preferred height is its 18 px (a flexbox measuring a line of badges took 15 px), with the gallery's `setting-block` and `section-heading` specimens and their golden pictures; no existing golden picture changed.
It also drew `Kbd`'s border, height, width and label offset as `Theme.hairline` (a literal 1 px, a device pixel too wide at 150 percent in the Windows look), so every key cap is smaller by 0.4 logical px at 125 percent and 0.67 at 150 percent, on Hotkeys, Home and Local AI alike; at 100 percent nothing moves and no golden picture changed.

Assistants added the `plug` icon, its sidebar entry's; no golden picture changed.

Stats added the `chart` icon (Lucide's `chart-no-axes-column`), its sidebar entry's; no golden picture of the kit changed.

Timeline added five icons: `timeline` (Lucide's `chart-no-axes-gantt`, its sidebar entry's), `pencil`, `ellipsis`, `chevron-left` and `chevron-right`; no golden picture of the kit changed.

Listening added the `ear` icon, its sidebar entry's; no golden picture of the kit changed.

Recorded calls added the `headphones` icon, for the tip on the card that asks about a call; no golden picture of the kit changed.

The red confirm button of a dialog is a `Button` of kind `stop` since 2026-12-28.
It was a component of its own, with the square corners and thin text the Tauri app's window gives it.

## Pictures

`native/gallery` draws every control in every state and theme headless and compares them with its golden pictures (`cargo test` there; see its `tests/golden.rs`).
A new control or state gets a line in the gallery's `SPECIMENS` (`src/lib.rs`) and a cell in `ui/gallery.slint`.
The golden pictures are drawn on Linux in bundled fonts, so they are the same on every machine and they are the gate.
On Windows the kit is drawn in Segoe UI (the font today's window shows there, and the owner's choice of 2026-12-08) and Consolas, which come with Windows and cannot be bundled, so no golden picture shows them: the Windows proofs (`.github/workflows/native-proofs.yml`) upload pictures of the real window to look at.

A stroked `Path` is cut off at the path's own bounds by the software renderer, so a stroke that must show whole (the check mark) is drawn as its filled outline.

## Accessibility

A control carries its role and name on its root (`accessible-role`, `accessible-label`), and the part inside that takes the focus forwards it (`forward-focus`).
A kit component that is not a control says nothing about its role on its root: Slint 1.19 turns every use of a component whose root sets `accessible-role: none` into a nameless element of the accessibility tree (UI Automation says "region"), which a screen reader then stops on.
`accessible-role: none` belongs only on a built-in `Text` or `Image` inside a component, where it removes that element from the tree.
