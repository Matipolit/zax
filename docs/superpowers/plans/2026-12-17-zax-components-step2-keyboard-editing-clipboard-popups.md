# zax components, step 2: keyboard, editing, clipboard, popups — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Foundations 7–10 of the components design: keys reach the focused view, text can be selected and edited (with Kapelle's styling hook), copied and pasted, and views can open popups.

**Architecture:** Every behaviour lives in `Ui` and `Driver`, testable headless; the Wayland side
(`wayland.rs`, `xkb.rs`, the run loop) only turns protocol events into `Driver` calls and `Ui`
requests into protocol requests. The editor is an edit state on a text node, using the node's own
Parley layout for movement and geometry. A popup is a layer whose surface is an `xdg_popup`: it
reuses layers' damage, painting and surfaces, with its own root laid out at its content's size.

**Tech Stack:** Rust 2024, `ash`, `wayland-client` 0.31 / `wayland-protocols` 0.32, Parley 0.14
(`Cursor`, `Selection`), new: `xkbcommon` 0.9.

**Spec:** `docs/superpowers/specs/2026-12-17-zax-components-design.md` (foundations 7–10, anti-goals,
non-goals).

## Global Constraints

- Priorities, strictly: power (zero work when idle), then input-to-screen latency, then throughput.
- A still window wakes 0 times a second. Allowed to run unprompted: the caret blink while a field
  has focus (and the window has the keyboard), a key repeat while a key is held, a tooltip's delay.
- A key press is drawn in the next frame; no animation delays a response.
- Damage stays exact: the caret, a selection, a popup repaint the pixels they touch, no more.
- No new heavy dependencies: `xkbcommon` only (spec, Constraints).
- Not in this round: an input method, Tab navigation, selecting across text blocks, primary
  selection, right-to-left.
- Never `cargo clean`. Commit per task on `components-step2`.

## Review Focus

1. Key repeat after focus loss: the window losing the keyboard (or the key's release arriving while
   a popup holds the grab) must stop the repeat; a repeat that never stops costs power forever.
2. Editing in a scaled or scrolled text, and in a text inside a layer or popup: caret and selection
   rectangles must be damaged and drawn where the text is, at its zoom.
3. Text replaced from outside (the value signal set by the app, e.g. cleared after sending) while
   the caret is past its new end: the selection must clamp, never index out of bounds.
4. A popup whose anchor is removed (its row scrolled out of a virtualized list, its view rebuilt)
   while open: the popup closes; nothing panics.
5. Paste of a large text or from a client that never closes the pipe: the event loop never blocks
   and the window stays responsive.

---

### Task 1: Keys reach the focused view

**Files:**
- Create: `src/keys.rs`
- Modify: `src/ui.rs` (node `on_key`, window key handlers, `focused()`, `window_active`), `src/app.rs` (`Driver` key routing, repeat), `src/view.rs` (`Modifier::OnKey`, `ViewExt::on_key`, `Cx::on_key`, `Cx::window_active`), `src/lib.rs`, `src/widgets.rs` (caret blink needs window focus)
- Test: `src/tests.rs`

**Interfaces:**
- Produces:
  - `pub enum Key { Char(char), Enter, Tab, Backspace, Delete, Escape, Left, Right, Up, Down, Home, End, PageUp, PageDown, Other(u32) }` (`Char` holds the keysym's character as the layout gives it: `'a'`, with Shift `'A'`).
  - `pub struct Mods { pub shift: bool, pub ctrl: bool, pub alt: bool, pub logo: bool }` (Default, Copy, Eq).
  - `pub struct KeyEvent { pub key: Key, pub mods: Mods, pub text: Option<String>, pub repeat: bool }` with builders `KeyEvent::typed(&str)` (text and `Char` of its first char), `KeyEvent::key(Key)`, `.shift()`, `.ctrl()`, `.alt()`, and `fn is(&self, key: Key, mods: Mods) -> bool` (exact mods).
  - `pub(crate) type KeyHandler = Rc<RefCell<dyn FnMut(&KeyEvent) -> bool>>`.
  - `ViewExt::on_key(self, f: impl FnMut(&KeyEvent) -> bool + 'static)`: runs while it or a view inside it has the focus; true = handled.
  - `Cx::on_key(&self, f)`: window-level, runs for keys no view handled.
  - `Cx::window_active(&self) -> Signal<bool>`: whether the window has the keyboard.
  - `Driver::key(&mut self, ev: &KeyEvent) -> bool`; `Driver::key_down(&mut self, code: u32, ev: KeyEvent, repeats: bool, now: Instant) -> bool`; `Driver::key_up(&mut self, code: u32)`; `Driver::set_key_repeat(&mut self, rate: u32, delay: Duration)` (rate per second, 0 = none); `Driver::keyboard_focus(&mut self, on: bool)`; `Driver::modifiers(&mut self, mods: Mods)`.
  - `Ui::focused(&self) -> Option<NodeId>`, `Ui::mods(&self) -> Mods`.
- Order of a key: the focused node's own handlers, then the built-in editing of the focused node (Task 4; a no-op here), then each ancestor's handlers from the nearest up, then the window's. The first true stops it. Handlers run with the `Ui` unborrowed, each in the scope that made it.

- [ ] **Step 1: Write the failing tests** in `src/tests.rs`:
  - `a_key_goes_to_the_focused_view_then_its_ancestors_then_the_window`: a column with `.on_key` logging "outer", holding a focusable field with `.on_key` logging "inner" and returning false; `cx.on_key` logging "window". Click the field, `d.key(&KeyEvent::key(Key::Enter))` → log `["inner", "outer", "window"]`; with inner returning true → `["inner"]`.
  - `without_focus_a_key_goes_to_the_window_only`.
  - `a_held_key_repeats_after_the_delay_at_the_rate_and_stops_on_release`: `set_key_repeat(25, 600 ms)`, `key_down(30, typed("a"), true, t0)`; `next_deadline() == Some(t0 + 600ms)`; `run_timers(t0 + 600ms)` dispatches one event with `repeat: true`; next deadline `+40 ms`; `key_up(30)` → `next_deadline()` is None.
  - `losing_the_keyboard_stops_a_repeat_and_the_caret`: field focused, `keyboard_focus(false)` → no deadline (no repeat, no blink); `keyboard_focus(true)` → blink deadline again.
  - `a_key_that_doesnt_repeat_sets_no_timer` (`repeats: false`).

- [ ] **Step 2: Run them**: `cargo test --lib tests::` — Expected: FAIL to compile (no `KeyEvent`).

- [ ] **Step 3: Implement** `src/keys.rs`, the routing in `Driver::key`, repeat state on `Driver` (`repeat: Option<Repeat { code, event, next: Instant, period }>`, included in `next_deadline` and fired by `run_timers`: one event per call, next = max(next + period, now)), `window_active` signal created in `Driver::new` inside the driver's scope (true), set false by `run` until the first `wl_keyboard` enter. `text_field`'s blink effect reads `focus && window_active`.

- [ ] **Step 4: Run** `cargo test` — Expected: PASS, all suites.

- [ ] **Step 5: Commit** `keys: the focused view, its ancestors, then the window; repeat only while held`.

### Task 2: xkb and `wl_keyboard`

**Files:**
- Create: `src/xkb.rs`
- Modify: `Cargo.toml` (`xkbcommon = "0.9"`), `src/wayland.rs` (`wl_keyboard`, input serial, `Input::Key`, `Input::KeyRelease`, `Input::Modifiers`, `Input::KeyboardFocus`, `Input::RepeatInfo`), `src/app.rs` (run loop maps them onto `Driver`)
- Test: `src/xkb.rs` (unit)

**Interfaces:**
- Consumes: Task 1's `KeyEvent`, `Mods`, `Driver` key methods.
- Produces: `pub(crate) struct Keyboard` with `fn from_names(layout: &str, variant: &str) -> Keyboard` (tests), `fn from_fd(fd: OwnedFd, size: u32) -> Option<Keyboard>`, `fn set_compose(&mut self, table: Option<xkb::compose::Table>)`, `fn modifiers(&mut self, depressed, latched, locked, group) -> Mods`, `fn press(&mut self, code: u32) -> Option<(KeyEvent, bool /*repeats*/)>` (`code`: the evdev code, +8 inside; `None` while a compose sequence is in progress or for a bare modifier), `fn release(&mut self, code: u32)`.
- `State.serial`: the serial of the latest key or button press (Task 6 and 7 use it).

- [ ] **Step 1: Write the failing tests** in `src/xkb.rs`: `a_letter_types_itself` (us: code 30 → `Char('a')`, text "a"); `shift_types_the_capital`; `ctrl_gives_the_letter_and_no_text` (Ctrl+A → `Char('a')`, ctrl, text None); `named_keys_have_names` (14 → Backspace, 28 → Enter, 105 → Left, 111 → Delete); `a_dead_key_composes_with_the_next` (layout `us`, variant `intl`, compose table from the system locale or a buffer `<dead_acute> <e> : "é"`: code 40 then 18 → one event, text "é"); `modifiers_dont_type` (42 → None).
- [ ] **Step 2: Run** `cargo test --lib xkb` — Expected: FAIL (no module).
- [ ] **Step 3: Implement** `Keyboard` with `xkbcommon` (keymap from the compositor's fd, `KEYMAP_FORMAT_TEXT_V1`; compose table from `LC_ALL`/`LC_CTYPE`/`LANG`, else "C"; `key_repeats`), keysym → `Key` (`keysym_to_utf32` for `Char`, lowercase letters for Ctrl shortcuts stay as the layout gives them), text only without Ctrl/Alt/Logo and not a control character. Wire `wl_seat` keyboard capability, `wl_keyboard` events, and the run loop.
- [ ] **Step 4: Run** `cargo test` — Expected: PASS. Then `cargo build --release --example gallery`.
- [ ] **Step 5: Commit** `keyboard: wl_keyboard through xkb, with compose and the compositor's repeat`.

### Task 3: Selecting text

**Files:**
- Create: `src/ui/editing.rs` (edit state, selection, marks, pointer and key handling)
- Modify: `src/ui.rs` (`TextNode.edit`, painting marks, extent includes marks, press with click count and mods, drag), `src/text.rs` (`SpanStyle.hidden` for Task 5 is not here), `src/widgets.rs` (`Text::selectable()`, `Rich::selectable()`), `src/app.rs` (`Driver::press` counts clicks)
- Test: `src/tests.rs`

**Interfaces:**
- Produces:
  - `pub enum EditMode { Select, Edit { multiline: bool } }`; `Ui::set_editing(&mut self, id, mode, colors: (Color /*caret*/, Color /*selection*/))` (a text node only; makes it take the pointer, cursor `Text`).
  - `Ui::selection(&self, id) -> Option<Range<usize>>` (bytes), `Ui::set_selection(&mut self, id, Range<usize>)`, `Ui::selected_text(&self, id) -> Option<String>`.
  - `Ui::press_n(&mut self, x, y, clicks: u8)`; `Ui::press` stays (one click). `Driver::press` counts clicks: same place (within 4 logical px) within 400 ms of the last press → 2, 3, then back to 1. `Driver::press_at(&mut self, now: Instant)`.
  - Selection drawn as rectangles in the selection colour under the glyphs, from `Selection::geometry` on the node's layout; the caret (Task 4) above them. Marks are kept as physical rects relative to the text origin (`EditState.marks`); a change damages old ∪ new, scaled by zoom and clipped like glyphs.
- Mouse: a press on it focuses it and sets the caret at the point; Shift+press extends; 2 clicks select the word, 3 the line (`hard_line_from_point`); moving with the press held extends (`extend_to_point`). Keys (focused, select mode): Ctrl+A selects all; Shift+arrows extend (Task 4 shares the movement code).

- [ ] **Step 1: Write the failing tests**: `dragging_across_selectable_text_selects_it` (selection is the bytes between the points, `selected_text` the words); `a_double_click_selects_a_word_and_a_triple_click_its_line`; `shift_click_extends_the_selection`; `ctrl_a_selects_everything`; `a_selection_damages_only_its_rectangles` (damage after a drag is within the text's lines touched, not the window); `a_selection_in_a_scaled_view_is_drawn_scaled` (rect widths ×zoom); `clicking_elsewhere_clears_nothing_but_the_focus` (the selection stays drawn? — rule: losing focus hides the selection); `selectable_text_shows_the_text_cursor`.
- [ ] **Step 2: Run** — Expected: FAIL to compile.
- [ ] **Step 3: Implement.** Rule: a text without focus draws no selection (its marks go, damaged).
- [ ] **Step 4: Run** `cargo test` — Expected: PASS.
- [ ] **Step 5: Commit** `selection: click, drag, double and triple click, shift-click, ctrl+a`.

### Task 4: Editing

**Files:**
- Modify: `src/ui/editing.rs`, `src/ui.rs` (key entry point `edit_key`), `src/app.rs` (`Driver::key` calls it between the focused node's and its ancestors' handlers), `src/widgets.rs` (new `editor(value: Signal<String>)` view with `.multiline()`, `.placeholder(..)`, `.size(TypeSize)`; caret blink)
- Test: `src/tests.rs`

**Interfaces:**
- Produces: `Ui::edit_key(&mut self, ev: &KeyEvent) -> bool`; `Ui::set_edit_value(&mut self, id, Signal<String>)` (two-way: an edit sets it; an outside `set` replaces the text and clamps the selection); `Ui::set_edit_activity(&mut self, id, Signal<u32>)` (bumped on every edit or caret move: the blink restarts, the caret shows); `Ui::set_caret_on(&mut self, id, bool)` (the blink's phase, damages the caret only); `Ui::caret_rect(&self, id) -> Option<LRect>` (logical, window).
- `pub fn editor(value: Signal<String>) -> Editor` in `widgets.rs`: a text node in edit mode, the theme's body size and `text` colour, caret `accent`, selection `accent_soft`.
- Keys: printable text inserts (replacing the selection); Enter inserts "\n" when multi-line, else unhandled; Backspace / Delete remove the selection or the cluster before / after (Ctrl: the word); Left / Right (Ctrl: by word; Shift: extend; a selection without Shift collapses to its side); Up / Down by line (multi-line; else unhandled); Home / End (line), Ctrl+Home / Ctrl+End (text). Tab, Escape, PageUp/Down unhandled.
- After an edit the text is shaped at once (broken at its last width) so the next key in the same batch moves through the new layout; the layout pass then lays it out as any text change (damage: the glyph prefix diff, plus old and new marks).
- The caret: 2 physical-px-wide... rule: 2 logical px wide, the line's height, radius 1, drawn above the glyphs; shown while focused, the window active, and the blink phase on.

- [ ] **Step 1: Write the failing tests**: `typing_inserts_at_the_caret_and_sets_the_value`; `typing_over_a_selection_replaces_it`; `backspace_and_delete_remove_one_character_or_the_selection` (incl. "é" and an emoji as one); `ctrl_backspace_removes_a_word`; `arrows_move_by_character_and_ctrl_arrows_by_word`; `shift_arrows_extend_and_plain_arrows_collapse`; `up_and_down_move_between_lines_of_a_multiline_editor`; `enter_breaks_the_line_only_when_multiline` (single-line: unhandled, a window handler sees it); `home_and_end_go_to_the_line_ends`; `setting_the_value_from_outside_replaces_the_text_and_clamps_the_caret`; `a_typed_key_damages_the_changed_glyphs_and_the_caret_not_the_window`; `a_blink_damages_only_the_caret`; `an_unfocused_editor_runs_no_timer`; `two_keys_in_one_batch_both_land` (two `d.key` without `update` between).
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` — Expected: PASS.
- [ ] **Step 5: Commit** `editing: insert, delete, move by character, word and line, two-way value`.

### Task 5: The styling hook

**Files:**
- Modify: `src/text.rs` (`SpanStyle.hidden`: shaped at size 0, no glyphs, no decor), `src/ui/editing.rs` (restyle on text change and on caret line change), `src/widgets.rs` (`Editor::styling(f: impl Fn(&str) -> Vec<StyleRun> + 'static)`, flags → spans with the theme), `src/lib.rs`
- Test: `src/tests.rs`, `src/text.rs`

**Interfaces:**
- Produces: `pub struct StyleRun { pub range: Range<usize> /*bytes*/, pub flags: u16 }` and flag constants identical to Kapelle's `composer_style`: `STRONG 1<<0, EMPHASIS 1<<1, STRIKE 1<<2, CODE 1<<3, LINK 1<<4, CODE_BLOCK 1<<5, SYMBOL 1<<6, BLOCK_SYMBOL 1<<7, HEADING_SHIFT 8, HEADING_MASK 0b111<<8` in `pub mod style_flags`.
- Mapping (theme): STRONG weight 600; EMPHASIS italic; STRIKE strike; CODE inline code (`code` background, mono 0.9); LINK `link` colour + underline; CODE_BLOCK mono; heading level 1/2/3 → size ×1.5/1.3/1.15, weight 600; BLOCK_SYMBOL `text_faint`; SYMBOL on the caret's hard line → `text_faint`, off it → hidden.
- `Ui::set_styler(&mut self, id, Styler)` with `pub(crate) type Styler = Rc<dyn Fn(&str, Range<usize> /*the caret's hard line*/) -> Vec<(Range<usize>, SpanStyle)>>`: called when the text changes or the caret moves to another hard line; the widget caches the hook's runs per text.
- A run is revealed if its start is within the caret's hard line (start ≥ line start and ≤ line end), as Kapelle's rule.

- [ ] **Step 1: Write the failing tests**: in `text.rs` `a_hidden_span_takes_no_width_and_draws_nothing`; in `tests.rs` `symbols_off_the_caret_line_are_hidden_and_shown_dimmed_on_it` (text "**a**\nb", caret on line 2: the `**` glyphs are absent, width of line 1 equals "a" bold alone; caret to line 1: present, colour `text_faint`); `the_hook_runs_once_per_text_change_not_per_caret_move`; `moving_within_a_line_restyles_nothing`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test` — Expected: PASS.
- [ ] **Step 5: Commit** `styling hook: Markdown runs drawn as typed, symbols hidden off the caret's line`.

### Task 6: Clipboard

**Files:**
- Modify: `src/ui/editing.rs` (Ctrl+C / Ctrl+X / Ctrl+V), `src/ui.rs` (`copy_request`, `paste_request`), `src/app.rs` (`Driver::take_copy`, `Driver::wants_paste`, `Driver::paste`; run loop), `src/wayland.rs` (`wl_data_device_manager`, data device, source, offers; pipe polled in `wait`)
- Test: `src/tests.rs`

**Interfaces:**
- Produces: `Driver::take_copy(&mut self) -> Option<String>`; `Driver::wants_paste(&mut self) -> bool` (taken); `Driver::paste(&mut self, text: &str)` (into the focused editor, as typed text; newlines dropped in a single-line one → replaced by spaces).
- Wayland: `Window::set_clipboard(&mut self, text: String)` (a data source offering `text/plain;charset=utf-8`, `text/plain`, `UTF8_STRING`, set with `State.serial`; `send` writes from a thread so a slow reader never blocks the loop; `cancelled` destroys it); `Window::request_paste(&mut self) -> bool` (receive into a pipe whose read end is non-blocking and polled by `wait`; data arriving is read as it comes, at EOF the text goes to `Driver::paste`); a paste requested while one is reading replaces it.

- [ ] **Step 1: Write the failing tests**: `ctrl_c_copies_the_selection`; `ctrl_x_copies_and_removes_it`; `ctrl_v_asks_for_the_clipboard_and_pasting_inserts_it`; `copying_selectable_text_works_without_editing`; `pasting_into_a_single_line_editor_keeps_one_line`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** (headless part, then the Wayland part).
- [ ] **Step 4: Run** `cargo test` — Expected: PASS; `cargo build --release --examples`.
- [ ] **Step 5: Commit** `clipboard: copy through a data source, paste through a watched pipe`.

### Task 7: Popups

**Files:**
- Create: `src/ui/popups.rs`
- Modify: `src/ui.rs` (popup roots: `ctx_of`, `placed`, layout, rasterizing, hits by surface), `src/ui/layers.rs` (popup rect), `src/view.rs` (`ViewExt::popup`), `src/app.rs` (`Driver::pointer_surface`, `Driver::popup_dismissed`, Escape closes a grabbed popup; run loop creates `xdg_popup`s), `src/wayland.rs` (`new_popup`, positioner, configure, `popup_done`, `reposition`, pointer enter per surface), `src/lib.rs`
- Test: `src/tests.rs`, `src/ui.rs`

**Interfaces:**
- Produces:
  - `pub struct Popup { side: Side, align: Align, gap: f32, grab: bool, input: bool, radius: f32 }` with `Popup::below()`, `Popup::above()`, `Popup::right()`, `.align_start()/.align_center()/.align_end()`, `.gap(f32)`, `.grab()` (a menu: keyboard to it, a click outside dismisses), `.no_input()` (a tooltip), `.radius(f32)`; `pub enum Side { Below, Above, Right, Left }`, `pub enum Align { Start, Center, End }`.
  - `ViewExt::popup<V: View>(self, open: Signal<bool>, spec: Popup, content: impl Fn() -> V + 'static)`: while `open`, the content is built (in a scope disposed on close) on a raised card (theme `raised`, `border`, `shadow_float`, spec radius) in a popup anchored to this view. Opening: opacity 0 → 1 (`motion.quick`), the card from scale 0.97 and 4 px toward the anchor (`motion.gentle`); closing: opacity → 0 in 90 ms, then the popup is removed. A dismissal (compositor `popup_done`, Escape on a grabbed popup, the anchor removed) sets `open` false.
  - `Ui::open_popup(&mut self, root: NodeId, anchor: NodeId, spec: PopupSpec)`, `Ui::popups(&self) -> Vec<NodeId>`, `Ui::popup_info(&self, id) -> Option<PopupInfo { anchor: [i32; 4], size: (i32, i32), margin: i32, spec, buffer: (u32, u32), alpha }>`, `Ui::popup_configured(&mut self, id, x: i32, y: i32)`, `Ui::popup_dismissed(&mut self, id)`, `Ui::popup_origin(&self, id) -> (f32, f32)` (its surface's top-left, window logical), `Ui::set_pointer_surface(&mut self, Option<NodeId>)`.
  - A popup's surface is its card plus a margin for its shadow and slide (`margin`, logical, from `shadow_float`'s reach + 4); its window geometry and input region are the card. All its coordinates are window-logical, as layers'; the card's place is the anchor's side and alignment plus `gap` until the compositor configures another (flip, slide).
- Headless: `Driver::pointer_surface(Some(popup))` then `pointer_move(x, y)` in window coordinates.

- [ ] **Step 1: Write the failing tests**: `opening_a_popup_builds_its_content_below_its_anchor` (card x = anchor x, y = anchor bottom + gap; `popups()` has it; the window isn't damaged); `a_popup_paints_into_its_own_surface_only`; `a_popup_is_as_large_as_its_content`; `the_pointer_in_a_popup_reaches_its_views` (click on a popup button runs it); `closing_fades_then_removes_it_and_disposes_its_content`; `a_dismissed_popup_sets_open_false`; `escape_dismisses_a_grabbed_popup`; `removing_the_anchor_closes_the_popup`; `a_configured_position_moves_the_card` (`popup_configured` to another place: `bounds` follow, nothing repainted in the window); `an_idle_open_popup_wants_no_frames`.
- [ ] **Step 2: Run** — Expected: FAIL.
- [ ] **Step 3: Implement** the tree part, then the Wayland part: in the run loop each popup root gets an `xdg_popup` (parent: the window's `xdg_surface`) with a positioner (anchor rect, size, anchor edge and gravity from side and align, offset by gap, constraint adjustment flip on the side's axis and slide on both), `set_window_geometry(margin, margin, w, h)`, an input region of the card (none for `no_input`), a viewport for fractional scale, an alpha modifier; `grab` with `State.serial`; drawn only after its first configure; `reposition` (xdg_wm_base v3+) when its size or anchor rect changes.
- [ ] **Step 4: Run** `cargo test` — Expected: PASS; `cargo clippy --all-targets` clean.
- [ ] **Step 5: Commit** `popups: xdg_popup surfaces anchored to views, faded and slid in, dismissed by the compositor`.

### Task 8: The text field, the gallery, measurements

**Files:**
- Modify: `src/widgets.rs` (`text_field` becomes a single-line `editor` with its placeholder and focus border), `examples/gallery.rs` (a section "Keyboard and popups": a field, a multi-line editor with a small Markdown styler, selectable text, a button opening a menu-like popup, a tooltip-like popup on hover after 600 ms), `examples/heavy.rs` or `benches` (typing cost: one key into a 2 KB and a 20 KB draft, release, E-core), `README.md`, `PERF_LEDGER.md`, `docs/superpowers/specs/...` (status)
- Test: `src/tests.rs`

- [ ] **Step 1:** Tests: `the_text_field_types_and_hides_its_placeholder`; the demo tests still pass.
- [ ] **Step 2:** Gallery section; `GALLERY_PART=3` shows it alone; `GALLERY_POPUP=1` opens the popup at start for screenshots.
- [ ] **Step 3:** Measure: typing latency in CPU time per key (shape + layout + paint build) for 2 KB and 20 KB; idle with a focused field and the window unfocused: 0 wake-ups (`tools/sample.py`); with the window focused: the blink only (2 wake-ups a second).
- [ ] **Step 4:** Screenshots dark/light at 1 and 1.25 in headless KWin, popup open.
- [ ] **Step 5: Commit** `gallery: keyboard, editing and popups; the text field types`.
