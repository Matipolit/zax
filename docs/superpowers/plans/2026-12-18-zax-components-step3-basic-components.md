# zax components, step 3: the basic components — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The spec's "Basic" components, built on the step 1 and 2 foundations: buttons, icon
buttons, tooltips, chips, badges, separators, toggles, segmented choices, menus and selects, state
marks, elapsed times, banners, text inputs and areas, selectable text.

**Architecture:** The components live in a new `src/components/` module, one file per family, each
a builder (like `button` today) that builds `Ui` nodes and binds them to signals with effects and
`motion::animated`. What they need from the tree that it lacks (a disabled state, tabular figures,
a caret kept in view inside a scroll area, hairline sizes in the lint) is added to `Ui`, `text`
and `lint` first. Everything is tested headless through `Driver`.

**Tech Stack:** Rust 2024; Parley 0.14 (font features), Taffy 0.17 (flexbox, block); no new crates.

**Spec:** `docs/superpowers/specs/2026-12-17-zax-components-design.md` ("Basic" components table,
anti-goals, design language, "How it is checked").

## Global Constraints

- Priorities, strictly: power (zero work when idle), then input latency, then throughput.
- A still window wakes 0 times a second with any component in any state. Allowed to run unprompted:
  a spinner while something runs, the caret blink while a field has focus, `elapsed` while active
  (only at the instant its text changes), a key repeat, a tooltip's delay while the pointer rests.
- No looping or pulsing decoration; no animation delays a response (a press shows at once, easing
  comes after).
- Every colour, size, radius, gap and timing comes from the theme (`space`, `radius`, `type_scale`,
  `motion`, colour roles). Sizes, paddings and gaps on the 4 px grid; borders 1 px; nested rounded
  boxes concentric (`radius::inside`). The design lint (`ZAX_LINT=1`) reports nothing for the gallery.
- Damage stays exact: a component's change repaints the pixels it touches.
- No new dependencies.
- This round the machine is shared with other work: wall-clock timings are not reliable. Check cost
  by counts (wake-ups in `tools/sample.py`, `frames_wanted`, timer deadlines, damage areas, layout
  passes), never by comparing milliseconds.
- Never `cargo clean`. Commit per task on `components-step3`.

## Decisions (the builder's calls the spec leaves open)

- Components go in `src/components/{mod,buttons,tooltip,chips,controls,menus,status,fields}.rs`;
  `widgets.rs` keeps the base views. `text_field` becomes `text_input` (spec name) and moves to
  `fields.rs`; the old name goes (gallery, demo, tests, README updated).
- `Tone { Neutral, Accent, Positive, Negative, Warning }` in `components/mod.rs`, with
  `Tone::color(&Theme) -> Color` and `Tone::soft(&Theme) -> Color` (its colour at alpha 0.14).
- Disabled is a `Ui` node state: a disabled node and everything under it take no press, click or
  focus, still take hover (a disabled button's tooltip still shows), and show the default cursor.
  Components that can be disabled fade to opacity 0.45 with `quick`.
- Buttons size to their content (no 120 px minimum): height 36, small 28; minimum width = height.
- `segmented` gives every choice the same width (the widest label's); the pill slides by `.offset`
  (no layout per frame), its width the track's inner width / n.
- `state_mark`: running = spinner, needs you = `CircleHelp` in `accent`, done = `Check` in
  `positive`, failed = `CircleX` in `negative`, stopped = `Octagon` in `warning`; 16 px.
- `elapsed(since: SystemTime, …)`: converted to the reactive clock once per change of `since`, so
  timers run on `reactive::now()` (testable through `run_timers`); it also pauses while not shown.
- A chip and a banner play their appearing animation when built; a state mark only on change.
- Menus take the keyboard: Up/Down move the highlight, Enter or Space chooses (Escape already
  closes a grabbing popup). The highlight follows the pointer too.

## Review Focus

1. Idle: every component, left in any state (a tooltip shown, a menu open, a toggle just flipped,
   elapsed inactive or scrolled out of view), wants no frames and has no timer once settled.
2. A popup's anchor going away while open or pending (a tooltip's view removed during its 600 ms
   delay, a select rebuilt with fewer options while its menu is open, the selected index out of
   range): nothing panics, nothing stays open.
3. Input during an animation (a toggle clicked twice inside its slide, a segmented choice changed
   mid-slide): the animation retargets from where it is, and the final state is the last input's.
4. A disabled control: a click on it, or on something inside it, runs nothing; a disabled select
   doesn't open; re-enabled, it works again.
5. A text area whose value is replaced from outside (cleared after sending) while scrolled and
   tall: its height shrinks back, its scroll returns to the top, the caret clamps; nothing panics.

---

### Task 1: What the components need from the tree

**Files:**
- Create: `src/components/mod.rs` (module, `Tone`), `src/component_tests.rs`
- Modify: `src/ui.rs` (node `enabled`, `set_enabled`, press/release/focus/cursor skip disabled),
  `src/text.rs` (`SpanStyle::tabular`, `Span::tabular`, the Parley property), `src/ui/lint.rs`
  (a size of 1 is a hairline), `src/widgets.rs` (`Spinner::size`), `src/lib.rs`, `src/tests.rs`
  (helpers `pub(crate)` for the new test module)

**Interfaces:**
- Produces: `Ui::set_enabled(&mut self, id: NodeId, on: bool)`, `Ui::is_enabled(&self, id) -> bool`
  (false if it or an ancestor is disabled); `pub enum Tone` with `color`, `soft`; `Span::tabular()`;
  `spinner().size(px: f32)`; `crate::component_tests` with access to `tests.rs`'s helpers.

- [ ] **Step 1: Write the failing tests** (in `src/component_tests.rs`):
  - `a_disabled_view_takes_no_click_or_press_but_still_hover`: a box with `.on_click` counting,
    `.pressed(p)`, `.hovered(h)`, disabled through `set_enabled`; a click → count 0, `p` never true;
    pointer over it → `h` true; re-enabled, a click → count 1.
  - `inside_a_disabled_view_nothing_takes_a_click`: a clickable child of a disabled box → 0 clicks.
  - `a_disabled_text_field_takes_no_focus`.
  - `a_hairline_is_on_the_grid`: a 1 px tall box in a column → `design_lint` reports nothing; a
    2 px one → reported.
  - `tabular_figures_give_every_digit_one_width`: `rich(vec![span("1111").tabular()])` and
    `span("8888").tabular()` measure the same width (and the Parley style for a tabular span
    carries the `tnum` feature, checked on the style builder).
  - `a_spinner_takes_its_size`: `spinner().size(16.0)` lays out 16 × 16.
- [ ] **Step 2: Run** `cargo test component_tests` — expected: FAIL (missing items).
- [ ] **Step 3: Implement** the items above. Press: `takes_pointer` still finds the node, but
  `press_n` neither marks pressed nor focuses a node that `!is_enabled`; `release` returns no
  handler for it; `pointer_move` sets the cursor to Default over it. Tabular: Parley's
  `StyleProperty::FontFeatures` with `tnum` on the span's range.
- [ ] **Step 4: Run** `cargo test` — expected: all pass.
- [ ] **Step 5: Commit** "components: a disabled state, tabular figures, hairlines, spinner size".

### Task 2: Buttons and icon buttons

**Files:**
- Create: `src/components/buttons.rs`
- Modify: `src/widgets.rs` (old `Button` removed), `src/lib.rs`, `src/component_tests.rs`

**Interfaces:**
- Produces: `button(label: impl IntoProp<String>) -> Button` with `.primary()`, `.ghost()`,
  `.danger()`, `.small()`, `.icon(Icon)`, `.enabled(impl IntoProp<bool>)`;
  `icon_button(Icon) -> IconButton` with `.small()`, `.enabled(…)`, `.tooltip(impl IntoProp<String>)`
  (Task 3's modifier, applied for it). Both take `.on_click` and every `ViewExt` modifier.
- Looks: neutral = `surface` with a `border` hairline; primary = `accent`, label `on_accent`;
  danger = `negative`, label whichever of `canvas`/`text` contrasts more; ghost = no background.
  Hover and press lay `theme.hover`/`theme.pressed` over the base; the colour eases with `quick`;
  the press shows at once (no tween toward pressed: the tween is from pressed back). Radius MEDIUM,
  padding x 16 (small 12), icon 16 then gap 8, label body (small: small).

- [ ] **Step 1: Write the failing tests:**
  - `a_button_eases_to_its_hover_colour_and_settles`: hover → background changes over frames,
    reaches `over(surface, hover)`, then `frames_wanted` false.
  - `a_press_shows_at_once`: the frame after a press has the pressed colour exactly.
  - `a_primary_button_is_the_accent`, `a_ghost_button_has_no_background_until_hovered`.
  - `a_disabled_button_runs_nothing_and_fades`: `.enabled(false)` → click counts 0, opacity 0.45
    once settled; the enabled signal set true → a click counts 1, opacity 1.
  - `an_icon_button_is_square`: 36 × 36, small 28 × 28.
  - `a_buttons_label_and_icon_damage_only_the_button` on hover.
- [ ] **Step 2: Run** — FAIL. **Step 3: Implement.** **Step 4: Run** `cargo test` — pass.
- [ ] **Step 5: Commit** "components: buttons in four kinds and two sizes, icon buttons".

### Task 3: Tooltips

**Files:**
- Create: `src/components/tooltip.rs`
- Modify: `src/view.rs` (`Modifier::Tooltip(Prop<String>)`, `ViewExt::tooltip`), `src/component_tests.rs`

**Interfaces:**
- Produces: `ViewExt::tooltip(self, text: impl IntoProp<String>) -> Styled<Self>`: after the pointer
  rests 600 ms on the view (hovered and not pressed), a `Popup::above().align_center().no_input()`
  with `radius::SMALL`, caption text on `raised`, padding x 8 y 4. Leaving or pressing closes it
  and cancels a pending delay; an empty text shows nothing.

- [ ] **Step 1: Write the failing tests:**
  - `a_tooltip_waits_for_the_pointer_to_rest`: hover → `next_deadline` 600 ms on, no popup yet;
    `run_timers` there → a popup open (`open_popups()` or equivalent count 1).
  - `leaving_before_the_delay_cancels_it`: hover, leave → no deadline.
  - `a_press_closes_a_tooltip`.
  - `a_shown_tooltip_costs_nothing`: after it opens and its animation settles, no deadline, no
    frames wanted.
  - `a_tooltips_view_removed_during_the_delay_opens_nothing`.
- [ ] **Steps 2–4** as Task 2. **Step 5: Commit** "components: tooltips".

### Task 4: Chips, badges, separators

**Files:**
- Create: `src/components/chips.rs`
- Modify: `src/lib.rs`, `src/component_tests.rs`

**Interfaces:**
- Produces: `chip(label) -> Chip` with `.on_remove(impl FnMut() + 'static)` (an `X` icon button,
  small, inside the pill's end) and `.icon(Icon)`; pill radius FULL, height 28, `surface` with a
  `border` hairline, small text. Appears: scale 0.9 → 1 and opacity 0 → 1 with `gentle` when built.
  `badge(text) -> Badge` with `.tone(Tone)` (default Neutral) and `.dot()` (an 8 px circle, no
  text): height 20, padding x 8, caption text in the tone's colour on its `soft`.
  `separator() -> Separator` (1 px `border`, stretched across a column) with `.vertical()` (in a row).

- [ ] **Step 1: Write the failing tests:**
  - `a_chip_appears_and_settles`: built → scale and opacity animate to 1, then no frames wanted.
  - `a_chips_remove_button_calls_on_remove`.
  - `a_badges_tone_colours_its_text_and_background`; `a_dot_badge_is_8_px`.
  - `a_separator_is_a_hairline_across_its_column` (width = column's, height 1) and `.vertical()`.
- [ ] **Steps 2–4.** **Step 5: Commit** "components: chips, badges, separators".

### Task 5: Toggles and segmented choices

**Files:**
- Create: `src/components/controls.rs`
- Modify: `src/lib.rs`, `src/component_tests.rs`

**Interfaces:**
- Produces: `toggle(on: Signal<bool>) -> Toggle` with `.enabled(…)`: a 36 × 20 pill track
  (`border_strong` off, `accent` on, colour eased `quick`) and a 16 px knob inset 2, sliding
  `standard` by `.offset`. A click flips `on`. `segmented(options: impl IntoIterator<Item = impl
  Into<String>>, selected: Signal<usize>) -> Segmented` with `.enabled(…)`: a `sunken` track,
  radius MEDIUM, padding 4; choices of equal width, height 28, radius `inside(MEDIUM, 4)`; the pill
  (`raised`, `shadow_rest`) behind the chosen one slides `standard` by offset; labels `text` when
  chosen, `text_dim` otherwise, eased `quick`. A click on a choice sets `selected`.

- [ ] **Step 1: Write the failing tests:**
  - `a_toggle_flips_on_click_and_its_knob_slides_then_settles`.
  - `a_toggle_clicked_twice_mid_slide_ends_where_it_started`.
  - `setting_a_toggles_signal_from_outside_moves_it`.
  - `segmented_choices_share_one_width`: labels "A" and "Longer" lay out equal widths.
  - `choosing_a_segment_slides_the_pill_without_a_layout_pass` (layout pass count unchanged during
    the slide; the pill ends under the chosen choice).
  - `a_selected_index_out_of_range_shows_no_pill_and_does_not_panic`.
- [ ] **Steps 2–4.** **Step 5: Commit** "components: toggles and segmented choices".

### Task 6: Menus and selects

**Files:**
- Create: `src/components/menus.rs`
- Modify: `src/view.rs` (`ViewExt::menu`), `src/lib.rs`, `src/component_tests.rs`; the gallery's
  hand-made `menu_row` goes in Task 10

**Interfaces:**
- Produces: `MenuItem`: `item(label) -> MenuItem` with `.icon(Icon)`, `.checked(impl IntoProp<bool>)`,
  `.enabled(…)`, `.on_select(impl FnMut() + 'static)`; `MenuItem::separator()`.
  `ViewExt::menu(self, open: Signal<bool>, items: impl Fn() -> Vec<MenuItem> + 'static)`: while
  `open`, a grabbing popup below the view (align start) listing the items: rows with icon 16
  (`text_dim`), label, and a `Check` at the end when checked; rows radius `inside(LARGE, 4)`, the
  card padding 4, min width 200 or the anchor's width. The highlighted row's background eases to
  `hover` (`quick`). Choosing an item runs it and closes the menu. The list takes the focus when it
  opens: Up/Down move the highlight (skipping separators and disabled items), Enter/Space choose.
  `select(options: impl IntoIterator<Item = impl Into<String>>, selected: Signal<usize>) -> Select`
  with `.small()`, `.enabled(…)`: a neutral button showing the chosen option and a `ChevronDown`;
  a click opens the menu of options with a check on the chosen one; choosing sets `selected`.

- [ ] **Step 1: Write the failing tests:**
  - `a_menu_lists_its_items_and_choosing_one_runs_it_and_closes`.
  - `arrow_keys_move_the_highlight_and_enter_chooses` (separator and disabled skipped).
  - `the_highlight_follows_the_pointer`.
  - `a_select_shows_its_choice_and_sets_it_from_the_menu` (check on the chosen row).
  - `a_disabled_select_does_not_open`.
  - `a_select_with_its_choice_out_of_range_shows_nothing_chosen`.
  - `an_open_menu_settles` (no frames, no deadline once its animation ends).
- [ ] **Steps 2–4.** **Step 5: Commit** "components: menus and selects".

### Task 7: State marks and elapsed times

**Files:**
- Create: `src/components/status.rs`
- Modify: `src/lib.rs`, `src/component_tests.rs`

**Interfaces:**
- Produces: `pub enum Status { Running, NeedsYou, Done, Failed, Stopped }`;
  `state_mark(status: impl IntoProp<Status>) -> StateMark`: 16 px, the marks as in Decisions; on a
  change the new mark scales in from 0.6 and fades in (`gentle`), once; built, no animation.
  `elapsed(since: impl IntoProp<SystemTime>, active: impl IntoProp<bool>) -> Elapsed` with `.ago()`
  and `.size(TypeSize)`: `text_dim`, tabular figures; text `42 s` / `14 min` / `3 h 12 min`, ago
  `just now` (under a minute) / `14 min ago`; negative durations are 0 s. While active and shown it
  sets one timeout for the instant its text next changes (Kapelle's `Elapsed.qml` rule:
  `nextChange`), else none. Pure `fn describe(d: Duration) -> (String, String)` and
  `fn next_change(d: Duration, ago: bool) -> Duration` are unit-tested.

- [ ] **Step 1: Write the failing tests:**
  - `describe_matches_kapelle` (0 s, 59 s, 60 s → 1 min, 3 h 12 min; ago forms) and
    `next_change_matches_kapelle` (41.3 s → 0.7 s; 125 s → 55 s; ago under a minute → to 60 s).
  - `elapsed_wakes_only_when_its_text_changes`: active → one deadline, at the change; running the
    timers there changes the text and sets the next one.
  - `inactive_or_hidden_elapsed_sets_no_timer`.
  - `a_state_mark_shows_its_status` (spinner node for Running, icon colour for the others).
  - `a_state_mark_animates_only_on_change_and_settles`.
- [ ] **Steps 2–4.** **Step 5: Commit** "components: state marks and elapsed times".

### Task 8: Banners

**Files:**
- Modify: `src/components/status.rs`, `src/lib.rs`, `src/component_tests.rs`

**Interfaces:**
- Produces: `banner(text: impl IntoProp<String>) -> Banner` with `.tone(Tone)` (default Warning),
  `.action(label: impl IntoProp<String>, f: impl FnMut() + 'static)` (a small ghost button at its
  end), `.shown(impl IntoProp<bool>)` (default true): a row with the tone's icon (`CircleAlert`;
  Positive `CircleCheck`), the text, the action; on the tone's `soft` over `surface`, a hairline in
  the tone's colour at alpha 0.3, radius MEDIUM, padding 12. Showing (built shown, or shown turning
  true): its height grows from 0 to its measured height, clipped, while it fades in and slides down
  8 px (`standard`); hiding reverses.

- [ ] **Step 1: Write the failing tests:**
  - `a_banner_grows_in_and_settles`; `hiding_a_banner_shrinks_it_to_nothing`;
  - `a_banners_action_runs`; `a_banners_tone_picks_its_icon_and_colours`.
- [ ] **Steps 2–4.** **Step 5: Commit** "components: banners".

### Task 9: Text inputs, text areas, selectable text

**Files:**
- Create: `src/components/fields.rs`
- Modify: `src/widgets.rs` (`TextField` moved and renamed), `src/ui/editing.rs` and
  `src/ui/scrolling.rs` (keep the caret in view), `src/lib.rs`, `examples/demo.rs`, `README.md`,
  `src/tests.rs` (renamed uses), `src/component_tests.rs`

**Interfaces:**
- Produces: `text_input() -> TextInput` (today's field: `.value`, `.placeholder`, `.autofocus`, plus
  `.enabled(…)`), its border colour easing `quick`; `text_area() -> TextArea` with `.value`,
  `.placeholder`, `.autofocus`, `.max_lines(n: usize)` (default 8), `.styling(hook)`,
  `.enabled(…)`: a multi-line editor in a vertical scroll area inside the same field box; its height
  is its text's (min one line), up to `max_lines` lines, following with `standard`; past that it
  scrolls. `selectable(content: impl IntoProp<String>) -> Text` (`text(…).selectable()`).
  In `Ui`: after an edit or a caret move in an editing text inside a scroll area, the scroll area
  scrolls (at once) the least that shows the caret's line.

- [ ] **Step 1: Write the failing tests:**
  - `a_text_inputs_border_eases_to_the_accent_on_focus`.
  - `a_text_area_grows_with_its_lines_up_to_max_lines_then_scrolls`.
  - `typing_past_the_bottom_of_a_text_area_keeps_the_caret_in_view`.
  - `clearing_a_text_area_from_outside_shrinks_it_and_scrolls_to_the_top`.
  - `a_disabled_text_input_takes_no_focus`.
  - existing field tests renamed to `text_input`.
- [ ] **Steps 2–4.** **Step 5: Commit** "components: text inputs, growing text areas, selectable text".

### Task 10: The gallery, pictures, idle

**Files:**
- Modify: `examples/gallery.rs` (a "Components" section; the hand-made menu and tooltip replaced
  by `menu`/`tooltip`; `GALLERY_PART=4` shows the components alone), `README.md` (the component
  list), the spec's status line, `PERF_LEDGER.md` (idle numbers)

- [ ] **Step 1:** The section shows: buttons (four kinds, small, with icon, disabled), icon buttons
  with tooltips, chips (one removable), badges in every tone and a dot, separators, a toggle,
  segmented, a select and a menu, state marks for every status (and one cycling on click), elapsed
  in both forms (active), a banner with an action and a button to show and hide it, a text input,
  a text area, selectable text.
- [ ] **Step 2: Run** `ZAX_LINT=1` over the gallery (all parts) — expected: no findings.
- [ ] **Step 3: Screenshots** with `tools/shot.sh` (`SHOT_EXAMPLE=gallery GALLERY_PART=4`), dark and
  light (`GALLERY_LIGHT=1`), scale 1 and 1.25; a menu open (`SHOT_CAPTURE=-f`). Look at each; fix
  what looks wrong (spacing, contrast, alignment).
- [ ] **Step 4: Idle:** `tools/sample.py` on the gallery's components part left still 10 s —
  expected 0 wake-ups apart from the running state mark's spinner and active elapsed (which the
  sample's breakdown names); with those hidden (scrolled away), 0.
- [ ] **Step 5:** `cargo test`, `cargo clippy --all-targets` clean. Commit "gallery: the basic
  components".
