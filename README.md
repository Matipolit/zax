# zax

A small UI toolkit for Wayland and Vulkan, for personal use, with one goal: maximum performance
on this laptop (Iris Xe, KDE Plasma, Mesa). Its priorities, in strict order:

1. **Power**: no work at all while nothing changes; only the changed pixels when something does.
2. **Input-to-screen latency**, unless it costs power.
3. **Heavy content at high frame rates**, unless it costs power or latency.

Where it isn't clear which way a choice goes, measured package power decides. No accessibility,
no other platforms, no backward compatibility. Its first real user is Kapelle's window
(`kapelle --zax`).

## Running

```sh
cargo run --release --example demo                      # a counter, a spinner, a text field
cargo run --release --example list                      # 300 rows in a scroll area; a button adds 100
cargo run --release --example layers                    # a drawer sliding on a spring, as a layer (or --no-layer)
cargo run --release --example heavy                     # a Kapelle-sized thread of 1,350 rows (--stream: the last row grows)
cargo run --release --example heavy -- --bench          # the same, headless: times scrolling, streaming, the pointer
ZAX_STATS=1 cargo run --release --example demo          # a line per frame: what it redrew and told
ZAX_DEBUG_DAMAGE=1 cargo run --release --example demo   # tints what each frame redrew, for 250 ms
ZAX_FIFO=1 ZAX_IMAGES=3 cargo run --release --example demo  # FIFO with 3 swapchain images instead of mailbox with 4
cargo test
tools/shot.sh out.png --spin --focus                    # a picture, in a KWin with no monitor
SHOT_EXAMPLE=list tools/shot.sh out.png                 # the same, of the list
tools/measure.sh                                        # what it costs; see below
tools/measure-layers.sh                                 # a sliding drawer, as a layer and drawn in the window
```

The demo takes `--spin` (the spinner turns), `--focus` (the caret blinks) and `--size WxH`.

Building needs no shader compiler and no Wayland development package (`libwayland-client.so`
is loaded at run time). The SPIR-V of `shaders/ui.wgsl` is kept in `shaders/ui.spv`; after
changing the WGSL, build once with `--features shaders`, which compiles it with naga (the build
says so if the two disagree).

## Writing a UI

```rust
use zax::{Cx, Options, View, ViewExt, button, column, row, spinner, text, text_input};

fn demo(cx: &mut Cx) -> impl View + use<> {
    let count = cx.signal(0);
    let spinning = cx.signal(false);
    column((
        text("zax").size(24.0),
        row((
            button("Click me").on_click(move || count.update(|c| *c += 1)),
            text(move || format!("Clicked {} times", count.get())),
        ))
        .gap(16.0)
        .align_center(),
        row((
            button(move || if spinning.get() { "Stop" } else { "Spin" })
                .on_click(move || spinning.update(|s| *s = !*s)),
            spinner().visible(spinning),
        ))
        .gap(16.0),
        text_input().placeholder("Click to focus; the caret blinks"),
    ))
    .padding(24.0)
    .gap(12.0)
}

fn main() {
    zax::run(Options { title: "demo".into(), ..Options::default() }, demo).unwrap();
}
```

- **The view function runs once.** It builds the nodes, and nothing is rebuilt or compared
  afterwards.
- **Properties.** A widget property takes a constant, a `Signal`, or a closure. A dynamic one
  becomes an effect: when a signal it read changes, only that closure runs again, and it sets that
  one property of that one node.
- **Signals are `Copy`:** move them into as many closures as needed.
- **Widgets:** `column`, `row`, `text` (`.size`, `.color`, `.dim`, `.selectable`), `rich`,
  `icon`, `spinner`, `editor(value)`, `for_each(items, key, view)` and `for_rows(rows, view)`.
- **Components** (`src/components/`, all in `GALLERY_PART=4` and `5` of the gallery), every value
  from the theme:
  - `button(label)` (`.primary()`, `.ghost()`, `.danger()`, `.small()`, `.icon()`, `.icon_end()`,
    `.enabled()`) and `icon_button(icon)`: hover and release ease, a press shows at once.
  - `.tooltip(words)` on any view: after the pointer rests 600 ms; a press closes it.
  - `chip(label)` (`.icon()`, `.on_remove()`), `badge(text)` (`.tone()`, `.dot()`),
    `separator()` (`.vertical()`).
  - `toggle(signal)`, `segmented(options, index)`: knob and pill slide by offset.
  - `.menu(open, items)` on any view (`item(label)` with `.icon()`, `.checked()`, `.enabled()`,
    `.on_select()`, `.tooltip()`, `.detail()` or `.detail_colored()` at its end, `.bold()`;
    `MenuItem::separator()`), taking the keyboard; `select(options, index)`.
  - `state_mark(status)` (running, needs you, done, failed, stopped), `elapsed(since, active)`
    (`.ago()`): it wakes only when its text changes, and never while inactive or hidden.
  - `banner(text)` (`.tone()`, `.action()`, `.shown()`): grows open and closed.
  - `text_input()` (`.value`, `.placeholder`, `.autofocus`, `.enabled`), `text_area()`
    (`.max_lines`, `.styling`): grows with its lines, then scrolls, keeping the caret in view;
    `selectable(text)`. Both fields take `.suggest(source)`: completions for the word at the
    caret (`suggestion(label)` with `.hint()` in a column of its own, `.detail()`, `.insert()`,
    `.acts()`: taken with Enter, Enter goes on to the field, a command sent at once), in a popup
    beside that word that scrolls when long; Up and Down, Enter or Tab, Escape, or a click, and
    the field keeps its focus.
  - Both fields: `.size(TypeSize)`, `.on_focus(f)`, `.on_blur(f)`, `.select_on_focus()`, and
    `.control(FieldControl::new())` to drive them (`focus()`, `select_all()`, `caret_to_end()`,
    `select(range)`, `insert(text)`, `focused()`); `cx.text_focus()` says whether any field has
    the keyboard. Ctrl+Z and Ctrl+Shift+Z (Ctrl+Y) take back and redo a word of typing, a run of
    Backspace or a paste at a time; Shift+Insert pastes, Ctrl+Insert copies, Shift+Delete cuts.
    The caret blinks at Plasma's rate and rests, lit, after 10 s without typing.
    A right press on a field opens its editing menu (Undo, Redo, Cut, Copy, Paste, Select all).
  - `code_editor(value)` (`.control()`, `.wrap()`, `.lines()`, `.indent()`, `.caret()`,
    `.tab_stops()`, `.numbers()`, `.tints()`): an editor of code that scrolls both ways or wraps, its lines
    numbered (`src/ui/numbers.rs`: drawn for the lines in view alone). `.lines()` takes a
    `LineStyler`, given a line and the state the one before ended in: a key colours its line, and
    those below only while that state is another. Tab and Shift+Tab indent, Enter keeps the
    indentation, Page Up and Down move the caret (in any editor that scrolls). Its selection shows
    without the keyboard too, for a find field; `FieldControl` reads it (`selection()`) and
    changes the text (`replace(range, text)`). zeditor is made of it.
  - Tab and Shift+Tab move the keyboard through the fields and what takes a click
    (`.tab_stop(bool)` to say otherwise): what Tab came to shows a ring, and Space or Enter
    clicks it.
- **Blocks** (`GALLERY_PART=6` and `7`):
  - `markdown(source)` (`.size()`, `.on_link()`, `.link_for_code()`, `.highlight()`, `.italic()`,
    `.color(c)` or `.dim()` for all its text, `.end_mark(on)`: an accent `▍` after its last text
    while a reply streams): paragraphs, headings,
    lists and task lists, quotes, rules, fences, inline styles and links; tables (a column per
    column, as wide as its widest cell, scrolling sideways when wider than the block; the head
    bold on `sunken`, every other row tinted).
    One text per paragraph or item; a new source changes only the blocks that changed (a reply
    streaming sets their texts; a list growing an item builds that item alone).
  - `code_block(code)` (`.lang()`, `.spans()`, none showing it plain, `.tints()`, `.wrap()`,
    `.size(px)`): a copy button whose icon turns to a check for 1.5 s; the code selectable,
    scrolling sideways unless wrapped. `.bare()`: the code alone, no header, frame or padding (a
    diff inside something that frames it).
  - `disclosure(header, body)` (`.open()`): its body built on first open, growing to its height.
  - `panel(children)`, and `.panel_part(part)` for a panel spread over a list's rows;
    `.corners([…])`, a radius per corner; `.stripe(color)`, a bar down a view's side.
  - `cx.clipboard().copy(text)` from a handler; `selected()` says what is selected (its text, and
    for one text where in it), `clear_selection()` clears it; `cx.scale()`, the window's scale; `LineTint`s behind a text's lines.
- **App plumbing** (first used by qtforti, a tray app):
  - `cx.channel(handler)`: a `Sender` for other threads; what they send reaches `handler` on the
    UI thread at the loop's next update, waking it through an eventfd (nothing polls).
  - `cx.window()`: `show(token)` (raised with an xdg-activation token), `hide()` (unmapped, its
    state kept; nothing in it is in view, so spinners and clocks stop), `quit()`, `shown()`;
    `cx.on_close(f)` decides what a close request does (hide to a tray instead).
  - The window too: `set_title(t)`, `set_fullscreen(on)` / `toggle_fullscreen()` and
    `fullscreen()` (a signal, from the compositor's configure), `set_maximized`, `maximized()`;
    `screenshot(path, done)` draws it whole, popups and layers on it, into a PNG.
  - `.on_drop(|d: Dropped| …)`: files (`paths`), links (`urls`) or text dragged from another
    window and let go on it; `.drop_hover(signal)` says whether a drag it (or a view in it)
    would take is over it, for a "drop here" overlay.
  - The primary selection: what is selected (a text, a field, a selection group) goes there as
    Qt puts it, on the release; a middle press on a field pastes it at that point;
    `cx.clipboard().set_primary(text)` for a selection a view makes on its own.
  - `switch(key, build)`: a view built again whenever its key changes (a page per state); it is
    laid out as its view is (grow, shrink, least and most size), unless told otherwise.
  - `screens(base, [screen(view).open(…).on_back(…)])`: pages and questions over a window. The
    topmost open screen has the pointer, the keyboard and Tab; what it covers stays built but is
    inert (`.inert(on)`: no pointer, focus or keys), and what a whole screen covers isn't drawn.
    Escape goes back, as does a press beside a `.card()`; the keyboard returns where it was.
  - `text_input().password()`; `.elide()` on `text` and `rich`, or `.elide_middle()` (a path
    keeps its file name); `strokes(lines)`, lines through points with round caps and joins
    (graphs).
  - `.wrap()` on a row: its children flow onto more lines (chips).
  - A selectable text that loses lines at its start (a log's tail) keeps its selection on the
    same characters, and a scroll area scrolled away from its end keeps the same lines in view.
  - `image(data)`: a picture from `ImageData::from_rgba(w, h, pixels)` (the app decodes; cheap
    to clone, `Send`), as large as its pixels unless shrunk by its column, `max_width`,
    `max_height` or a size, its corners its `radius`. `.fit(Fit::Contain | Cover | Fill |
    Zoom { zoom, center })`: a viewer drives `Zoom` from signals (`fit_zoom`, `clamp_center`),
    which repaints its box and lays nothing out. Textures are made on the frame that first
    paints a picture, with smaller copies for drawing it small, and freed when no view holds it
    (or, past 256 MB, the least recently drawn). `cargo run --example pictures`.
  - `.background_gradient((top, bottom))`: a fade from top to bottom.
  - Spinners all step on one clock and wake the loop together. `Theme::reduced_motion` (Plasma's
    `AnimationDurationFactor=0`, or the app's own) stops them and makes animated values jump.
- **Chat parts, general** (`GALLERY_PART=8`):
  - `.selection_group()` on any view: one selection runs across the selectable texts it holds (a
    drag, Shift and a press, by words or lines after a double or triple press); Ctrl+A takes them
    all, Ctrl+C copies the parts a blank line apart (rows far from the view too), Escape or a
    press elsewhere clears it.
  - A selection dragged past its scroll area's top or bottom scrolls it, faster further out.
  - `pick_list(rows, selected, key, view)`: rows picked by key; the pointer tints a row, and one
    highlight slides to the row chosen; Up, Down, Home and End once it has the focus.
  - `.popup(…)` with `Popup::…().at_text(byte)` stands beside a byte of its view's text.
  - A `for_each` keeps, moves, inserts and removes item views by key, and gives each item a
    `Signal` of its value, so an item whose value changes updates in place. Any change to the
    `Vec` still compares every item to find what changed.
  - **`Rows<T>`** keeps each item in a signal of its own: `set(i, v)`, `update(i, f)`,
    `insert(i, v)`, `push(v)`, `remove(i)`, as Kapelle's `RowOp::{Set, Insert, Remove}` arrive.
    A `for_rows` shows them: changing a row touches that row and nothing else; inserting or
    removing touches the rows around it, not the whole list.
  - Both are **lists**: they stack their views top to bottom at their width (with `.gap()` and
    `.padding()`), each laid out by Taffy on its own (`src/ui/lists.rs`). A row that changes is
    laid out alone; the rows after it move, without being laid out or entered.
  - **In a scroll area, a list lays out only the rows near the view:** within a viewport above or
    below what shows. The others stand at an estimate (the average of the rows laid out) and cost
    nothing: no layout, no glyphs, no place. When rows above the view change height (an estimate
    made good, a row growing), the scroll offset moves by as much and what shows stays still,
    through a fling or a wheel glide too. The scrollbar is an estimate until the list has been
    seen. An offset doesn't bring a row far down the list near: nearness goes by its place.
- **`scroll(content)`** clips its content to its own box and scrolls it vertically;
  `.horizontal()` scrolls sideways instead (the content keeps its own width), and `.both()`
  scrolls both ways, each axis with its own physics and scrollbar. The physics follow iOS
  (`src/scroll.rs`, from `reports/Scrolling physics and overscroll.md`).
  - **`.tracked()`**: its scrollbar always 8 px wide over a faint track, the thumb as short as a
    twentieth of it (a long chat or file).
  - **`.follow_end()`** opens at the end and stays there as the content grows, while the view
    rests there: a chat being written. Scrolling away stops following; back at the end it starts
    again.
  - **`.control(ScrollControl::new())`** drives it from a handler (`to_end()`, `to_start()`,
    `to_y(y)`, `to_row(i, align)` for a row of the list it shows and `to_view(node, align)`, 0
    the top, 0.5 centred, 1 the bottom: a far row lands exactly, its neighbours laid out on the
    way) and says whether it is within half its height of its end (`near_end()`, a signal
    set only when that changes): a chat's "newest" button.
  - **Nesting**, as browsers do it (`src/ui/scrolling.rs`): a touchpad gesture attaches each
    axis, at its first push that way, to the innermost area under the pointer that can still move
    in that direction. It stays with that area until the fingers lift. An inner list at its end
    passes the next gesture to the outer one, never part of the current one. Across a sideways
    strip, vertical swipes move the page. The wheel chooses per notch.
  - **Scrollbars:** the thumb can be dragged (it follows the pointer in proportion, from where
    it was grabbed). A click on the track glides a page toward the click. A bar widens and
    brightens while the pointer is over it or drags it, and takes a 12-pixel strip along the edge
    away from what's under it.
  - **Touchpad:** content follows the fingers 1:1. Past an edge, Apple's rubber band
    `(1 − 1/(x·0.55/d + 1))·d` takes over, d being the viewport.
  - **Lifting the fingers:** a fling that slows by 0.998 per millisecond (iOS, Firefox), from
    the content's velocity over the last 150 ms. Resting 100 ms before lifting flings nothing.
  - **Flinging into an edge:** the fling hands its velocity at the moment of impact to a
    critically damped spring (stiffness 100, as GTK 4 and iOS reimplementations use). It bounces
    and settles without oscillating. The bounce's peak passes through the rubber band, so hard
    flings don't fly far out.
  - **Releasing a stretch:** it springs back. Velocity further outward is dropped; velocity back
    in is kept.
  - **Touching the touchpad** (the `zwp_pointer_gestures_v1` hold gesture) catches a fling or a
    bounce where it shows, with no jump. So does scrolling again.
  - **Mouse wheel:** three lines a notch, gliding by an exponential approach. It moves in its
    first frame and lands in about 0.2 s; quick notches extend the glide.
  - **Power:** every motion is a closed form of time, so it looks the same at any frame rate. A
    fling stops at 20 px/s, where its tail would move less than a pixel a frame. A settled area
    asks for no frames.
  - **Timing** (`src/clock.rs`): animations are worked out for when the frame will be on
    screen, not when it is drawn.
    - Each frame asks `wp_presentation` when it was shown. That gives the output's refresh
      period and the typical lag from commit to screen.
    - A prediction is now plus that lag, snapped to the refresh grid.
    - `ZAX_STATS=1` prints the measured lag; in the headless KWin it settles near 6.5 ms.
- **Animation** (`src/motion.rs`):
  - `cx.animated(target, transition)` is a signal that follows `target` (a value, a signal or a
    closure) smoothly. It goes from where it is, keeping its velocity when redirected, and is
    exactly the target once done.
  - **Values:** numbers, pairs and colors. Colors blend in linear light, so a fade doesn't sag
    through a darker middle.
  - **Transitions:** `Transition::spring()` (critically damped), `bouncy()`, or any
    `Spring { response, damping }` in SwiftUI's terms; `tween(ms, Ease)` with linear, out,
    in-out or CSS cubic-bézier curves; `Glide { rate }`.
  - **Frames:** animations run as frame tasks, evaluated at the predicted presentation time. They
    belong to their scope, and once settled they ask for no frames.
- **`.offset((dx, dy))` and `.opacity(a)`** take any of those, and change no layout.
  - **In the window:** the subtree is placed again without running Taffy, and opacity multiplies
    its quads' alpha. Fully transparent, it paints and damages nothing.
- **`.layer()`** puts a view and its subtree on a Wayland subsurface of its own, with its own
  swapchain, damage history and partial redraw (`src/ui/layers.rs`).
  - **Moving and fading** are applied by the compositor (`wl_subsurface.set_position`,
    `wp_alpha_modifier_v1`), with nothing redrawn. A frame where only layers moved commits the
    window without a new buffer.
  - **Clipping:** scroll areas and the window's edges crop a layer with `wp_viewport`. Wayland
    clips nothing to a window, so without this a layer moved outside would show on the desktop.
    A layer with nothing inside is hidden.
  - **Window size:** the window declares its own geometry, or KWin would count its layers in and
    grow the window.
  - **Limits:**
    - Layers float above everything not in a layer.
    - They move in whole logical pixels (steps of 1.25 physical pixels at this scale).
    - No rounded-corner clipping by a parent.
    - Each costs a swapchain.

  For when it pays, see the measurement below.
- **Decoration on any view:** `background`, `border` and `radius` work on any view, text
  included, and text is drawn inside its padding.
  - Give it a height, or `.grow(1.0)` in a column; the window's root fills the window's height.
    A box is at least as large as what it holds (as in CSS), except one that grows: so every
    column between a scroll area and the window grows (or has a height), or the column takes
    the content's height and the area has nothing to scroll.
  - Scrolling re-places the content without running Taffy, and damages only the scroll area.
  - Content scrolled out of view paints nothing, damages nothing, and takes no pointer input.
  - Clipping happens in the vertex shader, which shrinks each quad to its clip, so clipped pixels
    are never shaded.
  - A thin scrollbar shows the position, drawn over the content. It can't be dragged yet.
- **Modifiers on every view** (`ViewExt`):
  - layout: `padding`, `padding_xy`, `gap`, `size`, `width` and `height` (values or signals),
    `min_width`, `min_height`, `max_width`, `grow` (which also lets it be smaller than what it
    holds along the way it grows), `align_center`, `align_start`, `justify_center`,
    `justify_between`
  - paint: `background`, `border`, `radius`, `shadow`, `visible` (hidden keeps its space),
    `clip`
  - transform (nothing laid out again): `offset`, `scale`, `opacity`, `layer`
  - input: `on_click`, `on_key`, `hovered`, `pressed`, `cursor` (with resize, grab, move and
    zoom shapes); `on_secondary_click(f)`, `on_middle_click(f)`, `on_button_press(button, f)`
    (a `Click`: the button, where from its corner, the modifiers; no focus moves, no selection
    is cleared); `context_menu(|| items)`, a menu at the pointer on a right press, its items
    made as it opens (`cx.clipboard().copy_selection()` for a Copy); `on_drag(f)`, a `Drag`
    told its start, moves and end, keeping the pointer past its box while held (a splitter);
    `on_wheel(f)`, offered the wheel with its modifiers before any scroll area (true takes it:
    Ctrl+wheel zooming).
  - The wheel scrolls Plasma's `WheelScrollLines` of 20 px a notch (`Theme::wheel_step`), Ctrl or
    Shift a page, Alt sideways.
  - `popup(open, Popup::below(), || view)`: a popup beside it while `open` holds;
    `Popup::at(point)` at a point of it, flipped to stay on screen
  - `measure`: its laid-out size into a signal, for a box that animates toward its content's
    height. If what reads it changes layout, one more pass follows in the same update.
- **Design values** (`theme`): every colour role (canvas, surfaces, borders, three text
  strengths, accent, status, link, code, hover and press overlays) is made in OKLCH from one
  accent, with the neutrals leaning toward its hue. Then type sizes on a 4 px grid, spacing,
  radii, two shadows and three motion presets. `Theme::plasma()` (the default) reads the accent,
  light or dark, and the fonts from Plasma's `kdeglobals` once at start; `.light()` and `.dark()`
  give the other mode. Tests hold the text and status colours to WCAG contrast in both modes.
- **The design lint** (`src/ui/lint.rs`, `ZAX_LINT=1`): a box inside a rounded box has the
  concentric radius (`radius::inside(outer, inset)`), padding, gaps and sizes sit on the 4 px grid,
  borders are hairlines, and text takes the type scale's sizes and line heights. A test holds the
  widgets to it.
- **Shadows:** a blurred rounded rectangle worked out in closed form in the one shader, counted
  in damage and in subtree bounds, so a shadow reaching into view from something scrolled out
  still paints.
- **Icons:** `icon(Icon::Copy)`, 27 of Lucide's line icons (`tools/lucide.py` writes them into
  `src/icons_data.rs`), stroked into the glyph atlas once per size when first shown, tinted, and
  turned with `.rotation(degrees)` in the shader (a paint change). `icon(filled(path))` fills an
  SVG path on a 24-unit grid instead (a brand's logo), tinted the same way.
- **Styled text:** `rich(vec![span("Read "), span("the guide").link("…"), span(" first.")])`.
  Spans take weight, italic, size, colour, monospace, inline code (on a rounded background),
  underline, strike and links; a link underlines while hovered, shows the pointer, and hands its
  target to `.on_link`. All of it is one text layout, one node. `text` takes the theme's font and
  line height.
- **Cursor shapes:** `.cursor(CursorShape::Text)`, set through `wp_cursor_shape_v1` only when the
  shape under the pointer changes.
- **Keys** (`src/keys.rs`, `src/xkb.rs`): `wl_keyboard` read through xkbcommon with the locale's
  compose table (dead keys). A key goes to the focused view's `.on_key` handlers, then to its
  editing, then to the views around it from the nearest out, then to `cx.on_key` (shortcuts).
  A held key repeats at the compositor's rate: a deadline exists only while it is held, and
  losing the keyboard drops it. `cx.window_active()` says whether the window has the keyboard:
  the caret blinks only then.
- **Text is its paragraphs** (`src/text.rs`): each shaped, broken, rasterized, painted (only those
  in the damage) and damaged on its own. A change is made in place: the paragraphs before and
  after it stay where they are in memory, what says where each one is on the screen and in the
  text is in flat arrays, and only the paragraphs that changed or show are gone to. A key typed
  into 20,000 lines costs 0.25 ms, into 100,000 lines 1.3 ms (P-core).
- **Selecting and editing** (`src/ui/editing.rs`, `src/ui/caret.rs`): an edit state on a text
  node, moving through its paragraphs' Parley layouts and stepping over the line break between
  two. `text(…).selectable()` and `rich(…).selectable()`: drag, double click
  for a word, triple for the line, Shift+click, Ctrl+A, Ctrl+C. `editor(value)` edits too (two-way
  with `value`; `.multiline()`, `.placeholder()`): typing, Backspace and Delete (Ctrl: a word),
  arrows by character, word (Ctrl) and line, Home and End, Shift to select, Ctrl+X and Ctrl+V. The
  selection is `accent_soft` behind the glyphs, the caret a 2 px accent bar; each repaints its own
  pixels only. `.styling(hook)` takes Kapelle's composer runs (`zax::style`): bold, italic, struck,
  code, links, code blocks and headings draw as typed; Markdown's symbols show dimmed on the
  caret's line and take no space off it.
- **Input reaches the screen at once:** a key, a click or a paste is drawn and committed when it
  arrives, even with a frame callback pending (mailbox: the compositor shows the newest buffer at
  its next refresh); timers and animations still wait for the callback. Measured on a headless
  KWin (`tools/latency.sh`, keys through `examples/poke.rs` and KWin's fake input): zax takes
  0.4–1.6 ms from the key to the commit; to the screen, 12 ms median typing at 30 ms a key, which
  is KWin's next 60 Hz refresh; typing 8 ms apart, 14–19 ms against 38–39 ms when waiting for the
  callback (`ZAX_PACED_INPUT=1`). `ZAX_STATS=1` prints each input's time to the screen.
- **Clipboard:** copying offers the text through a `wl_data_source` (written from a thread, so a
  slow reader never holds the loop); pasting reads the offer through a pipe the event loop polls,
  never waiting on it. A view with `.on_paste_image(f)` around the focused field takes an image
  on a clipboard that has no text instead (PNG first, then JPEG, WebP, GIF): `f` gets its type
  and bytes.
- **Popups** (`src/ui/popups.rs`): `xdg_popup` surfaces the compositor places beside their anchor
  (flipped or slid to stay on screen). A popup is a layer outside the window's tree: its own root,
  laid out at its content's size, painted into its own surface with a margin for its card's shadow.
  It fades in (through the compositor) while its card slides and grows from 0.97; it fades out
  before it goes. `Popup::below().grab()` is a menu (it takes the keyboard; a click outside or
  Escape dismisses it), `.no_input()` a tooltip.
- `cargo run --release --example gallery` shows all of this; `GALLERY_LIGHT=1` in light,
  `GALLERY_PART=3` the keyboard section alone.
- **Timers.** `cx.interval`, `cx.timeout` and effects belong to the scope they're made in and
  stop with it. An effect's rerun disposes what its previous run made. That's how the spinner and
  the caret stop costing anything once hidden or unfocused.

## How a change reaches the screen

1. **The change.** Setting a signal marks the effects that read it. After the loop has handled an
   iteration's input and timers, it reruns them once each, in the order they were made
   (`reactive.rs`). Each sets one property of one node in the tree (`ui.rs`).
2. **Damage.** Every property has a class.
   - A paint change (colors, visibility, the spinner's step) repaints the node where it is and
     damages exactly that.
   - A layout change (text, font size, style) marks the node in Taffy, and marks it and its
     ancestors dirty. The next layout pass goes down only along dirty paths and into nodes whose
     size changed. A node that only moved is damaged where it was and where it is, as a whole,
     without being entered: what it holds keeps its place within it.
   - Scrolling changes the scroll area's offset and damages its viewport. Nothing is placed again.
     Content growing below the view repaints only the scrollbar.
   - New text damages only from its first changed glyph: a word streamed into a paragraph
     repaints that word, not the paragraph.
   - Glyph quads are made only for text in view: when it is placed where it shows, or after a
     scroll, fade or move brings it into view. Text never drawn has none; its damage and
     culling use its layout box with an em around it.
   - A setter that changes nothing damages nothing.
   - Nodes keep their position relative to their parent and the bounds of their whole subtree.
     Painting and hit-testing work out window positions, clips and opacity on the way down, and
     skip every subtree outside the damage or away from the pointer.
   - Text is shaped once per content change; a new width only re-breaks its lines.
3. **When to draw.** The run loop (`app.rs`) sleeps in `poll` on the Wayland connection with no
   timeout unless a timer is due. It draws only when something is damaged, and at most once per
   frame callback. While a frame is pending, timers wait too, so a hidden window wakes for nothing
   but input.
4. After acquiring a swapchain image, `DamageHistory` works out what that image lacks: this
   frame's damage plus that of every frame since the image was last drawn. That's the image's
   "buffer age", tracked here rather than asked of the driver. An image it doesn't know, or one
   older than 8 frames, is drawn whole.
5. The renderer keeps the image's content (it goes from `PRESENT_SRC` with `LOAD`, not
   `UNDEFINED` with `CLEAR`). For each damaged rectangle, at most 4, it clears it and draws only
   the primitives under it, scissored to it.
6. The present carries the frame's damage in `VkPresentRegionsKHR`
   (`VK_KHR_incremental_present`), which Mesa turns into `wl_surface.damage_buffer`. The
   compositor then repaints only that, and can pass it on to the panel.

Other parts:
- `wayland.rs` speaks the protocol directly, without winit: xdg-shell, server-side decorations,
  fractional-scale with viewporter, cursor-shape, and frame callbacks.
- `text.rs` lays out with Parley and rasterizes each glyph once with swash, at quarter-pixel
  horizontal positions, into a 1024² atlas. Only the atlas's changed rows are uploaded.
- One pipeline draws everything as instanced quads: a rounded rectangle (filled or a border, by
  signed distance) or a glyph.

## Measured

`tools/measure.sh`, 2026-12-17, release build, Iris Xe (Mesa 26.2), in a headless
`kwin_wayland --virtual` at scale 1.25. The window is 1100×720 logical (1375×900 buffer), Kapelle's
ledger window. Each row is 8 s after 3 s.

| scene | mode | demo CPU % | demo wake-ups/s | demo GPU render % | KWin CPU % |
|---|---|---|---|---|---|
| idle | whole | 0.00 | 0.0 | 0.000 | 0.00 |
| idle | told | 0.00 | 0.0 | 0.000 | 0.00 |
| idle | zax | 0.00 | 0.0 | 0.000 | 0.00 |
| caret | whole | 0.12 | 4.5 | 0.025 | 0.12 |
| caret | told | 0.00 | 4.7 | 0.024 | 0.12 |
| caret | zax | 0.00 | 6.0 | 0.017 | 0.12 |
| spinner | whole | 0.25 | 24.6 | 0.151 | 0.62 |
| spinner | told | 0.50 | 36.4 | 0.148 | 1.00 |
| spinner | zax | 0.37 | 24.9 | 0.135 | 0.62 |

The modes:
- **whole:** every frame drawn whole, no damage told.
- **told:** drawn whole, damage told.
- **zax:** only the damage redrawn, and told.

Steady-state frames redraw 0.4–0.7% of the window.

What the table shows, and what it doesn't:
- **The win so far is in frames, not pixels.**
  - Idle is exactly zero: no CPU and no wake-ups.
  - The caret costs about 5 wake-ups a second. Kapelle's ledger measured the Breeze caret under
    Qt at 8% of a core and 990 wake-ups a second, though in a window with far more in it.
  - Partial redraw saves little GPU time here (0.151% → 0.135%), because the demo is a handful
    of quads and a whole redraw on this GPU is already nearly free. It should start paying off
    with heavy content, like a long chat full of glyphs.
- **The compositor side isn't measured yet.** The headless KWin composites on the CPU, and the
  KWin CPU column is within the noise of an 8-second sample. What reporting damage saves KWin on
  the desktop, and the panel's partial refresh (PSR2 selective update), need a run on the real
  session with package power. That's in `/sys/class/powercap/intel-rapl:0/energy_uj`, which only
  root can read here.
- **Spinner wake-ups vary between runs** (about 24 or 36 a second), whatever the mode.

### A Kapelle-sized thread

`examples/heavy.rs`: 1,350 rows in Kapelle's mix (messages with a speaker's stripe, wrapped
paragraphs, panels of tool rows, code blocks), 8,649 nodes, kept in `Rows` and shown by `for_rows`
in one scroll area, the last paragraph streaming a word at a time (a new paragraph every 60 words,
as Kapelle's core starts a new block). `--bench` runs it headless at 1200×900, scale 1.25, and times
each step (the change, effects, layout and building what would be drawn; not the GPU). Medians on
an E-core (`taskset -c 9`), where bursty background work lands; 2026-12-17. `PERF_LEDGER.md` has
every step and the experiments that didn't pay.

| step | E-core, before lists and `Rows` | E-core, now | P-core, now |
|---|---|---|---|
| stream a word, following the end (a new paragraph every 60 words) | | 0.075–0.096 ms | 0.047–0.054 ms |
| change a row in the middle (out of view) | 1.64 ms | 0.001 ms | 0.001 ms |
| append a row | 2.54 ms | 0.044 ms | 0.028 ms |
| stream a word into one growing paragraph, in view, before rows were virtual | 1.91 ms (to 1,300 characters) | 0.30 ms (to 3,000) | 0.19 ms |
| scroll 3 px | 0.094 ms | 0.045 ms | 0.032 ms |
| pointer move | 0.028 ms | 0.001 ms | 0.001 ms |
| open the thread at its end (build, lay out, paint) | 243 ms | 65–74 ms | 36–38 ms |
| memory after opening it | | 32 MB (from 74) | |

Before the subtree pass (relative positions, culling), scrolling took 2.48 ms and opening the
thread 432 ms on a P-core. A change to a row out of view now costs nothing until it comes near.

In a window (headless KWin, 30 words a second):
- **The stream out of view:** 2.5% of a core and 36 wake-ups a second, from 14.9% and 46.
- **Following the stream at the end:** 6.5–6.6% of a core, 148–157 wake-ups a second, 0.71% GPU (a frame
  per word, plus the spinner's 12). Most of the pixels are the line wraps: each scrolls the view a
  line, and with 4 swapchain images each such repaint is drawn 4 times (98.6% of the pixels drawn,
  in 9 events in 8 s).
- **Still, at the end:** the spinner on the last row is in view: 1.1%, 35 wake-ups a second. Still
  and scrolled away from it: 0 and 0.

Each streamed word damages that word's pixels, not the paragraph. Screenshots before and after are
identical, but for the scrollbar's length (an estimate while rows are virtual).

What it took, in order of payoff:
- **Lists** lay out each row on its own; Taffy's flex pass over 1,350 rows on every change was the
  largest cost.
- **Subtree bounds and relative positions:** scrolling and drawing visit what is in view; a
  layout pass goes down only where something changed; a list finds the rows under a strip by
  bisection.
- **`Rows`:** a changed row tells its own view; nothing compares the other 1,349.
- **Text:** the glyph scaler is built only for glyphs missing from the atlas (it ran the font's
  hinting setup for every run of every text); Taffy's repeated measures at the same width are
  answered from memory; the glyph cache uses FxHash.
- **Less work in lists of children:** splicing a range instead of replacing all children,
  restacking from the first row whose height changed, and `set_children` in linear time.
- **Glyph quads only for text in view:** opening the thread went from 130 to 106 ms on a P-core and
  from 74 to 56 MB.
- **Rows laid out only near the view:** opening went to 36 ms on a P-core, and 32 MB.

**The bench flatters bursty work.** A word every 33 ms leaves the CPU at a low clock with cold
caches: in the window, the same work takes about 10 times longer than in the bench, so CPU % there
counts cycles, which is what costs energy.

### A sliding drawer: layer or not

`tools/measure-layers.sh`, 2026-12-17, the same headless KWin at scale 1.25: `examples/layers
--cycle` opens and closes a 260×400 drawer every second, on a spring, for 10 s.

| drawer | demo CPU % | wake-ups/s | demo GPU render % | KWin CPU % | window frames drawn | layer frames drawn | frames with only layers moving |
|---|---|---|---|---|---|---|---|
| layer | 1.20 | 73.3 | 0.013 | 3.30 | 12 | 1 | 322 |
| in the window | 4.00 | 143.0 | 0.623 | 6.90 | 500 | 0 | 0 |

- **As a layer,** zax draws the drawer once. The rest is position changes: 48× less GPU work,
  about a third of the CPU and half the wake-ups. The 12 window frames are the button's label
  changing.
- **The headless KWin composites on the CPU,** so its column says little about a desktop KWin's
  GPU work. But it did half as much, not more.
- **For large things that move or fade,** `.layer()` is worth its swapchain. Small hover effects
  stay in the window.

## Not there yet

In rough order:

- **Step 3 of the components** (`docs/superpowers/specs/2026-12-17-zax-components-design.md`):
  buttons in their kinds, toggle, segmented control, chips, badges, state marks, elapsed time,
  menus and selects on the popups, the text input and area.
- **Scrolling by moving kept pixels.** A scroll repaints its whole view, and with 4 swapchain
  images each such repaint is drawn into each of them. Following a stream, that is 98.6% of the
  pixels zax draws (0.71% GPU here). Keeping one retained image that is always current, moving
  its pixels for a scroll and drawing only the strip that comes in, then copying into the swapchain
  image what it lacks, would cut that to slivers. KWin's own work wouldn't change: what shows did
  move.
- **The frame's own cost.** Following a stream, each word is a frame: 6.5% of a core at 30 words
  a second against 2.5% with nothing drawn. Recording, submitting and presenting a frame is now a
  large part of a small update.
- **Reshaping a growing paragraph.** Each word reshapes its whole paragraph: 0.3 ms for 3,000
  characters on an E-core. Kapelle's blocks keep most paragraphs short.
- **Layout transitions** (rows sliding when one is inserted, from their old place to their new
  one) and **enter and exit** animations for `for_each` items: the layout pass already knows both
  places of everything it moves.
- **Automatic layers:** promoting large moving things on their own, once measurements say where
  the line is.
- **More scrolling features:**
  - tuning the constants by feel on this laptop: touchpad gain, fling cut-off, bounce
    stiffness.
- **Messages from other threads** (a proxy that wakes the loop), for Kapelle's service events.
- **Owning the buffers.** dmabuf buffers with explicit sync instead of the Vulkan swapchain,
  then subsurfaces for layers the compositor can put on hardware planes.
- **Frame timing from presentation feedback** (`wp_presentation`): render as late as possible
  before the deadline.
- **Mailbox or FIFO, settled by the heavy scene.**
  - **Found (2026-12-17):** Mesa gives mailbox at least 4 images, so every image is 4 frames
    old. FIFO accepts 3 (`ZAX_FIFO=1 ZAX_IMAGES=3`), which makes each 3 frames old. That's one
    buffer less and about a quarter less redrawn when damage moves. The spinner ran 36 frames in
    3 s either way.
  - **Against FIFO:** acquire or present can block the one thread while KWin holds buffers (most
    likely under direct scanout). It also needs fifo-v1 not to hang a hidden window (KWin has it).
  - **Decision:** mailbox stays the default until a scrolling or streaming scene measures redraw
    area, package power, blocked acquires and input-to-present time in both modes.
  - Owning the buffers would beat both: always the freshest released buffer, 1–2 frames old.
- **A full atlas drops glyphs.** There's no eviction yet.

`research_notes/` and `reports/` hold the research this started from: the Rust UI landscape,
wgpu's damage API, Wayland protocols, and rendering ideas.
