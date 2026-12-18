# zax components: a design language and the pieces Kapelle's window is made of

Status: approved (2026-12-17). Steps 0 (the heavy scene), 1 (values and foundations 1–6), 2
(foundations 7–10: keyboard, editing, clipboard, popups), 3 (the basic components), 4 (the
universal blocks) and 5 (the general chat parts) are done; step 6, Kapelle's own rows and
composites, is built in the Kapelle project (`crates/app/src/zwin`, `kapelle --zax`, 2026-12-18),
with what it found zax lacking brought back here (tables, `ScrollControl`, highlighting hooks,
absolute views placed in their parent, empty lines' height).

Revised 2026-12-18: zax holds only universal components. What is Kapelle's own (its chat rows:
the message stripe, tool rows, question and approval cards, queued rows; and the composites: the
composer, the model picker, the sidebar) moves to the Kapelle project that will use zax, built
there from zax's parts; there is no such repository yet. What that work finds zax lacks in general
comes back to zax.

Revised 2026-12-18 (step 5): what Kapelle's chat, composer and sidebar need that any app's would
was brought forward into zax: selecting across texts (`.selection_group()`, Kapelle's
ChatSelection: a drag across blocks, copied a blank line apart; this lifts the non-goal of
selecting across text blocks), scrolling while a selection is held past its area, Markdown lists
that grow an item at a time without building the list again, suggestions at a field's caret (the
composer's `/` commands, as general completions), and a list to pick from whose highlight slides
(`pick_list`, the sidebar's selection).

## Intent

Kapelle's window is to move from Qt/QML to zax. Today a zax UI is built from bare boxes and text;
this work gives zax a component library, so the Kapelle window is put together from finished parts
that share one design language, look better than the Qt window does, and move where movement helps.

"Better than the Qt window" is the bar, not "the same as Breeze". zax gets its own look and takes
from Plasma only what the user chose there: the accent colour, light or dark, and the fonts.

The order of work follows what Kapelle's chat needs: read a chat (messages, Markdown, code, the
agent's work, its state), write in it (the composer, the model picker), and move between chats (the
sidebar). The QML this replaces is in `~/Personal-projects/kapelle/crates/app/src/qml` (ChatRow,
ToolRow, ThinkingRow, CodeRow, DiffRow, QuestionRow, ApprovalRow, QueuedRow, StateMark, Elapsed,
Spinner, Composer, ModelPicker, Sidebar); read them for what each part shows and does.

## Goals

- One set of design values that every component uses; no component picks its own colour, size,
  corner or timing.
- The components Kapelle's chat window needs (inventory below), each usable on its own from the
  existing view API (`column`, `row`, `text`, `ViewExt` modifiers, signals).
- Movement where it explains a change: hover and press, opening and closing, choosing, appearing.
- A gallery example showing every component in light and dark, with screenshots to judge it by.

## Non-goals (this round)

- Accessibility, keyboard navigation between controls (Tab order), right-to-left text.
- An input method (zwp_text_input_v3). Dead keys and compose sequences through xkb are in.
- Selecting across several text blocks at once (Kapelle's ChatSelection). Selecting within one
  block and copying it is in. (Brought in by step 5: `.selection_group()`.)
- Syntax highlighting of code. A code block takes coloured spans if given them, so Kapelle's core
  can supply them later.
- Images in the chat, Markdown tables, the primary selection (middle-click paste).
- Following a Plasma colour or font change while running; values are read at start.
- Wiring to Kapelle's service. That is the next project; this one ends with the parts and a gallery.

## Anti-goals: what would make this a failure even if it works

- Any cost at idle. A still window, with any component in any state, wakes 0 times a second and
  draws nothing. The only things that run unprompted: a spinner while something runs, the caret
  blink while a field has focus, the elapsed clock while something runs (once a second, on the
  second), a key repeat while a key is held, a tooltip's delay while the pointer rests on its owner.
- Movement for its own sake: no looping, breathing or pulsing decorations; no animation of text
  arriving from a stream.
- Latency added to input: a key press is drawn in the next frame; no animation delays a response
  (a press shows at once, the colour eases after).
- A look that is a skin of Breeze, or a component that hard-codes a colour or size.

## Constraints (from zax's goals and code)

- Priorities stay strict: power, then input latency, then throughput (see README).
- Everything draws through the one pipeline in `shaders/ui.wgsl`: instanced quads, either a rounded
  rectangle by signed distance or an atlas glyph. New kinds of drawing extend that pipeline; there is
  no second pipeline or render pass.
- Damage stays exact: a change repaints the pixels it touches, including what a shadow or a scaled
  view reaches.
- Animation goes through `cx.animated` and frame tasks (motion.rs); moving things that cover a lot
  use `.layer()` when nothing must draw above them.
- No new heavy dependencies. Allowed new crates: `xkbcommon` (the system library is installed),
  `pulldown-cmark` (Markdown). Icons are rasterized with `swash::zeno`, already a dependency.

## Approaches considered

1. **Native to Plasma**: Breeze colours and metrics read from `kdeglobals`, components shaped like
   Breeze's. It fits beside other KDE apps, but most of the look is Breeze's and the bar "better
   than the Qt window" can't be met by matching it.
2. **zax's own look, taking accent, light/dark and fonts from Plasma** (chosen). Its own palette,
   type scale, corners, shadows and motion, with the neutrals tinted toward the user's accent so
   it harmonises with whatever accent is set (here Gruvbox orange, 254 128 25).
3. **A fixed look with no Plasma input**: simplest, but ignores choices the user made on purpose
   (their accent, their fonts) and needs a second palette kept by hand.

The user picked approach 2.

## The design language

### Principles

1. **Quiet surfaces, one loud colour.** Neutrals carry structure; the accent marks only what is the
   user's to act on or what is the agent's (the primary button, focus, the agent's stripe, a
   selection). Status colours (positive, negative, warning) appear only for status.
2. **Depth by tone first, shadow second.** Surfaces step lighter as they rise (dark mode) or sit on
   a shadow (light mode). Two elevations only: resting cards and floating popups.
3. **One rhythm.** Every gap, padding and size is a multiple of 4 logical pixels. Text sits on line
   heights that are multiples of 4 as well.
4. **Motion explains a change.** Something that opens grows from where it was; something chosen
   slides to its place; a state that changes says so once. Motion never loops (except "running").
5. **Respond at once, settle after.** Input shows in the next frame; easing comes after the
   response, never before it.

### Values (`Theme`, replacing today's flat struct)

- **Colour roles**, each defined for dark and light: `canvas` (window), `surface` (cards, panels),
  `sunken` (the agent's work panel, code), `raised` (popups), `border`, `border_strong`, `text`,
  `text_dim`, `text_faint`, `accent`, `on_accent` (text on accent), `accent_soft` (accent at low
  alpha for selection and hover tints), `positive`, `negative`, `warning`, `link`, plus hover and
  pressed overlays expressed as alpha of `text`.
- **How the colours are made**: in OKLCH. Neutrals take the accent's hue at a small chroma (about
  0.01–0.015), lightness steps fixed per role; status colours keep fixed hues at a lightness that
  passes contrast on `canvas` in both modes. The builder chooses the exact steps and checks them in
  the gallery's screenshots.
- **Type**: the Plasma UI font family and fixed font family (from `kdeglobals`, `[General] font=` and
  `fixed=`; fallback the generic sans-serif and monospace). Five sizes: caption 12, small 13, body
  15, title 18, heading 22 logical px, each with a line height on the 4 px grid; weights 400, 500,
  600. Code is set at 0.9 of the text beside it (as Kapelle does).
- **Spacing**: 4, 8, 12, 16, 24, 32.
- **Radii**: small 6 (chips, inline code), medium 10 (buttons, fields, rows), large 14 (cards,
  popups), full (pills, toggles).
- **Shadows**: `rest` (a 1 px offset, short blur, low alpha) and `float` (a larger offset and blur).
  In dark mode both are weaker and pair with a 1 px top highlight border, as shadows read poorly on
  dark.
- **Motion presets**: `quick` (tween 120 ms, ease-out: hover, press, colour changes), `standard`
  (critically damped spring, ~300 ms: open/close, slide to a choice), `gentle` (spring, ~450 ms,
  slight overshoot allowed: things appearing, popups). These are `Transition` values on the theme.

### Plasma input

Read `~/.config/kdeglobals` once at start: `[General] AccentColor` if set, else
`[Colors:Selection] BackgroundNormal`, as the accent; dark or light from the luminance of
`[Colors:Window] BackgroundNormal`; the font families as above. Missing file or keys: a built-in
blue accent, dark mode, generic families. An `Options` field can override all three.

## Foundations zax needs first

Each of these is missing today and at least one component needs it.

1. **Shadows.** A third quad kind in the shader: a rounded rectangle blurred by a Gaussian of a given
   sigma (closed-form approximation of a blurred rounded rect). The quad extends 3 sigma past the
   shape and its extent counts for damage and culling. Used by the `.shadow(level)` modifier.
2. **Icons.** A built-in set of line icons, stored as SVG path data in the source (taken from
   Lucide, ISC licence, notice kept), rasterized with `swash::zeno` as strokes into the existing
   coverage atlas at the size and scale asked for, tinted like glyphs. An `icon(Icon::Copy)` view
   with size and colour. Set needed: chevron-right, chevron-down, check, x, plus, copy, arrow-up
   (send), square (stop), terminal, file, file-pen, search, globe, users, circle-help,
   circle-alert, circle-check, circle-x, octagon (stopped), paperclip, settings, panel-left,
   sparkles (model), shield (permissions), clock, more-horizontal, corner-down-left.
3. **Rotation and scale.** `.scale(s)` on any view (about its centre, transform class like offset:
   no layout, prims transformed, damage of old and new extent); `rotation` on an icon (the glyph
   quad's texture sampled rotated about its centre) for chevrons turning.
4. **Clipping and measured size.** `.clip()` clips a view's descendants to its bounds (the per-quad
   clip that scroll areas use, generalised). A view's laid-out size as a signal (`.measure(signal)`
   or similar) so a component can animate toward its content's height. Updating such a signal after
   layout may cause one more layout pass in the same frame, never more (a test proves it).
5. **Styled text.** A text view made of spans, each with weight, italic, size, colour, monospace,
   a background (inline code: a small-radius rect behind the run, from Parley's run geometry) and an
   optional link target. Hovering a link changes the cursor and underlines it; clicking calls a
   handler with the target.
6. **Cursor shapes per view.** `.cursor(Shape)`: text (I-beam) over editable and selectable text,
   pointer over links; default otherwise. Set through the existing `wp_cursor_shape_device_v1` only
   when the shape under the pointer changes.
7. **Keyboard.** `wl_keyboard` with an xkb keymap (`xkbcommon`), modifiers, compose sequences, and
   key repeat at the compositor's rate (a timer only while a key is held). Keys go to the focused
   view; unhandled keys go to window-level handlers (`cx.on_key`) for shortcuts.
8. **Editing and selection.** zax's own editor over styled text (Parley's `PlainEditor` styles all
   its text one way, and the composer must not): a text buffer, a Parley layout built with ranged
   styles, and Parley's `Cursor` and `Selection` for movement and geometry. Insert, delete, move by
   character, word and line, Home/End, Shift-selection, Ctrl+A, mouse click, drag and double-click
   selection, the caret drawn as a 2 px rounded rect, the selection as `accent_soft` rects behind
   the glyphs. Multi-line and single-line. The same selection, read-only, for selectable text.
   The editor takes an optional **styling hook**: given the text and the caret's line, it returns
   styled runs (bold, italic, strike, code, link, code block, heading level, symbol, block symbol),
   the same flags as Kapelle's `kapelle_core::composer_style::runs`. A *symbol* run off the caret's
   line is hidden (drawn at no width and no ink); on the caret's line it shows dimmed. This is how
   the composer styles its Markdown as it is typed, as Kapelle's does today; the Markdown rules stay
   in Kapelle's core, zax only draws runs.
9. **Clipboard.** `wl_data_device`: copy (offer text/plain;charset=utf-8) and paste (read the offer
   through a pipe watched in the event loop, never blocking it).
10. **Popups.** `xdg_popup` surfaces positioned against a view with `xdg_positioner` (flip and slide
   on constraint), each drawing its own subtree like a layer does. Menus take a grab (keyboard to
   the popup; a click outside closes it via `popup_done`); tooltips don't. Pointer input is routed by
   the surface it enters. Opening: fade through `wp_alpha_modifier_v1` plus a short slide and scale
   from 0.97 drawn in the popup's own small surface; closing: a quicker fade, then destroy.

## Components

All are functions returning a builder, as `button` does today, and all take the `ViewExt`
modifiers. Every component reads its values from the theme.

### Basic

| Component | Shows | Moves |
|---|---|---|
| `button(label)` with `.primary()`, `.ghost()`, `.danger()`, `.small()`, `.icon(Icon)`, `.enabled(prop)` | filled (accent), neutral surface, transparent; label with optional leading icon | background and text colour ease (`quick`) on hover, press and enabled change |
| `icon_button(Icon)` | a square ghost button, tooltip text optional | as button |
| `chip(label)` with `.on_remove()` | small pill with optional x | appears with `gentle` scale from 0.9 and fade |
| `badge(text)` / `.tone(Positive…)` | tiny status pill or a dot | none |
| `separator()` | hairline in `border` | none |
| `toggle(Signal<bool>)` | pill track with a knob | knob slides (`standard`), track colour eases |
| `segmented(options, Signal<usize>)` | a row of choices on a sunken track | the selection pill slides to the chosen one (`standard`) |
| `tooltip(text)` modifier on any view | a small raised popup after 600 ms rest | popup open/close as above |
| `menu(items)` and `select(options, Signal<usize>)` | a raised popup list with icons, checkmark on the current one, separators; `select` is a button showing the current choice and a chevron | popup open/close; highlighted item background eases |
| `state_mark(Signal<State>)` (running, needs you, done, failed, stopped) | spinner; accent question mark; check, cross, stop octagon in status colours | the new mark scales in from 0.6 with fade (`gentle`) once, on change |
| `elapsed(since, active)` with `.ago()` | Kapelle's forms: `42 s`, `14 min`, `3 h 12 min`; `.ago()`: `just now`, `14 min ago`; `text_dim`, tabular figures | none; while active it wakes only at the moment the shown text changes (Kapelle's Elapsed.qml rule), never in between |
| `banner(text).tone(…)` with optional action | an inline message (error, warning) with icon | slides down and fades in when shown |
| `text_input()` and `text_area()` with `.placeholder`, `.max_lines(n)` | field on `sunken`, border becomes `accent` on focus; area grows with its text up to `max_lines`, then scrolls | border colour eases; area height follows its lines with `standard` |
| `selectable(text)` | read-only text the user can select and copy | none |

### Blocks (universal; step 4)

| Component | Shows | Moves |
|---|---|---|
| `.stripe(color)` on any view | a bar down its left side (a quote's, a speaker's) | none |
| `panel(children)`, and `.panel_part(part)` for a panel spread over list rows | children on `sunken`, its corners rounded only at the panel's ends (`.corners(...)`: a radius per corner) | none |
| `disclosure(header, body)` | a row with a chevron; the body is built on first open | chevron turns 90° and the body grows from 0 to its height, clipped (`standard`); closing reverses |
| `markdown(text)` | the Markdown source of one top-level block (Kapelle's core already splits a message into blocks: `kapelle_core::markdown::blocks`): a paragraph, heading, list, quote or rule, with inline code, bold, italic, strikethrough, task-list boxes and links; selectable within each paragraph or list item | none (streamed text just grows) |
| `code_block(code, lang)` | monospace on `sunken`, a header with the language and a copy button; optional per-line tints (diff added/removed) and coloured spans | the copy button shows a check for 1.5 s after copying, cross-faded |

### Kapelle's own (in the Kapelle project, from zax's parts)

| Component | Shows | Moves |
|---|---|---|
| `message(speaker, content)` | a `.stripe` left of the content: `text_faint` for the user, `accent` for the agent | none |
| `work_panel(rows)` | the agent's work as a `panel` over its rows, text a step smaller and dimmer | none |
| `tool_row(icon, title, detail, counts, state)` | the ToolRow line: icon, title (monospace for commands), detail, +added/−removed, state mark | hover tint eases; opening as `disclosure` |
| `question_card(questions)` | each question with its choices as buttons (single or multiple choice) and a field for another answer; after answering, the answers | choices' selected state eases; the card's height eases when it changes to answers |
| `approval_card(text, actions)` | what wants to run and Allow / Deny buttons; then the outcome | outcome replaces buttons with a cross-fade |
| `queued_row(text)` | a message waiting to be sent, dimmed, with edit and remove | appears with `gentle` |
| `composer(…)` | a `text_area` on a raised card with a soft shadow; chips for attachments above the text; below: the model `select`, option `select`s, permission `segmented` or `select`, and the send button (accent circle with arrow-up; a stop square while the agent runs). Enter sends, Shift+Enter breaks the line. A `/` at the start opens a command popup filtered as you type | card height eases as the text grows; send button eases between enabled, disabled and stop |
| `model_picker(…)` | provider, model and option selects in a row, as Kapelle's ModelPicker | as `select` |
| `sidebar(sections)` | sections (Working, then projects) with headers; thread rows with title, state mark and elapsed; a selected row; hover tints | the selection highlight slides from the old row to the new (`standard`); hover tints ease |

These are compositions of zax's parts and live in the Kapelle project, not in zax. Their data
comes in as signals and closures; nothing in zax knows Kapelle's protocol.

### Markdown in zax, and what stays in Kapelle

`markdown` parses with pulldown-cmark using Kapelle's options (strikethrough and task lists on;
tables not drawn this round, shown as their source text). Raw HTML and images are dropped. Kapelle's
link rules (`kapelle-file:` targets, file paths in inline code becoming links) stay in Kapelle: zax
offers two hooks, `.link_for_code(Fn(&str) -> Option<String>)` to make inline code a link, and
`.on_link(Fn(&str))` for clicks. A list or quote is one view holding one text layout per paragraph
or item, indented; selection stays within one of those layouts.

### Scale: what a block may cost

A real Kapelle thread is about 1,350 rows, streaming while it scrolls. Every block keeps its node
count small: one node and one text layout per paragraph or list item, never a node per span, word
or line; a code block is one text layout.

Step 0 built what a thread of that size needs (see `PERF_LEDGER.md` for the numbers), and the
components build on it:

- **Lists of rows.** `Rows<T>` holds one signal per row; `for_rows(rows, view)` shows them as a
  list that zax stacks itself. Inside a vertical scroll area only the rows within a viewport above
  and below what shows are laid out; the others stand at the average height of those that were.
  Kapelle's chat view is `scroll(for_rows(blocks, block_view)).follow_end()`; the sidebar's
  threads are `for_rows` too. Opening the 1,350-row thread at its end costs 36–74 ms; streaming a
  word into it, under 0.1 ms.
- **Following the end.** `scroll(…).follow_end()` opens at the end and stays there as content
  grows, while the user leaves it there; scrolling away stops following, scrolling back starts it.
  The chat view and a growing work panel use it.
- **Glyphs only on screen.** A text gets glyph quads when it comes into view; components need do
  nothing for this.
- **What this asks of components.** A component's size may change at any time (a disclosure
  opening, a card turning into its answers); the list restacks the rows after it and keeps what
  the user is looking at still. A row's subtree can be large, but each row is laid out alone, so
  a component never reaches outside its row. Two limits:
  - a row far from the view has no layout, so `.offset()` can't slide it into view, and its
    measured size (foundation 4) is not known until it comes near;
  - `.measure()` on a row's content reports only while the row is laid out.

## Order of work

Each step ends with tests, the gallery updated and screenshots taken, and is planned separately.

0. The heavy scene and subtree extents (see Scale), with measurements before and after. Done,
   with virtualized lists, following the end and glyphs only on screen.
1. Values and Plasma input; foundations 1–6 (shadows, icons, transforms, clipping and measuring,
   styled text, cursors).
2. Foundations 7–10 (keyboard, editing and selection with the styling hook, clipboard, popups).
   Done; a key reshapes the whole draft (1 ms for 2 KB, 9.4 ms for 20 KB on an E-core), so a
   layout per paragraph is left for large drafts.
3. Basic components. Done.
4. The universal blocks: stripes, panels (with per-corner radii), disclosures, Markdown, code
   blocks. Done.
5. The general chat parts: selection groups, scrolling while selecting, lists streaming an item at
   a time, suggestions, `pick_list`. Done.
6. (In the Kapelle project, once it exists:) Kapelle's chat rows and composites.

## How it is checked

- Behaviour through the headless `Driver` as today: each component's states, what its input does,
  what it damages, and that it settles (no frames wanted) when still.
- Idle cost: the gallery, left still, measured with `tools/sample.py`: 0 wake-ups, 0 CPU.
- Look: `tools/shot.sh` screenshots of the gallery in dark and light at scale 1 and 1.25, shown to
  the user.
- Mutation checks on the rules that matter (damage of shadows and scaled views, the single extra
  layout pass, popup input routing), as done for layers.

## Left to the builder

- Exact colour steps, line heights and shadow parameters, judged from screenshots.
- The names and exact signatures of builder methods, following the existing ones.
- How styled spans are expressed in Rust (a span builder, a small macro, or a Vec).
- The shadow formula, the icon rasterization cache key, the popup positioner details.
- Which components need a test beyond the ones listed above.
