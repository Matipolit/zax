# zax: a declarative, signal-driven API with Taffy layout

Date: 2026-12-17. Status: approved and implemented (2026-12-17).

## Intent

zax's MVP proved the rendering path. A change to a node damages only its pixels, the frame
redraws only those into the swapchain image's kept content, and KWin is told the damage. Idle
costs zero CPU and zero wake-ups. But the app-facing API is the raw layer underneath: positions
typed by hand, `Option<NodeId>` fields unwrapped everywhere, node ids compared in a click
handler, and every state change copied into the UI by hand (`set_text(count_label, …)`). The
demo's code is about 200 lines for a window of five things. The user found it horrifying.

This design replaces that with a declarative API built on fine-grained signals, laid out by
Taffy. The reason for signals specifically, rather than any nicer API, is zax's first goal,
power. When a signal changes, only the closures that read it run again, and each one updates one
property of one node. zax then knows exactly what changed and whether it affects layout or only
paint. It gets exact damage without rebuilding or comparing the UI tree. The research behind zax
ranked this, "reactive-graph-driven damage", as its most defensible idea: GPUI, egui and iced
can't do it cheaply.

The priorities stay as they are, in strict order: power, then input-to-screen latency, then
heavy content at high frame rates. Where it is unclear which way a choice goes, measured package
power decides.

## Goals

- The demo is written the way the user picked. The window looks and behaves as today: counter,
  spinner, focusable field with a blinking caret, hover. Target code:

  ```rust
  fn demo(cx: &mut Cx) -> impl View {
      let count = cx.signal(0);
      let spinning = cx.signal(false);
      column((
          text("zax").size(24.0),
          text("Only what changes is drawn, and only when it changes.").dim(),
          row((
              button("Click me").on_click(move || count.update(|c| *c += 1)),
              text(move || format!("Clicked {} times", count.get())),
          )),
          row((
              button(move || if spinning.get() { "Stop" } else { "Spin" })
                  .on_click(move || spinning.update(|s| *s = !*s)),
              spinner().visible(spinning),
          )),
          text_field().placeholder("Click to focus; the caret blinks"),
      ))
      .padding(24.0)
      .gap(12.0)
  }

  fn main() { zax::run(Options { title: "zax demo".into(), ..Default::default() }, demo) }
  ```

  The exact names may change if they read better, but the shape stays: no node ids, no
  coordinates, no `Option` fields, no manual state-to-UI sync.
- A change costs work in proportion to what it touches, not to the size of the UI:
  - Clicking the counter reruns one closure (the label's text) and damages only the label's
    old and new box. The button's hover and pressed look damages only the button.
  - A label whose new text is wider damages itself and the siblings it moves; nothing else.
  - A spinner step reruns nothing but the spinner's own paint and damages only its box.
- Lists: a keyed `for_each` over a signal of items builds a view per item. When the items
  change, it inserts, removes and moves only the affected items and leaves the rest untouched:
  not rebuilt, not re-laid-out unless they moved. Kapelle's chat rows (`RowOp::Set/Insert/Remove`
  from `kapelle_core::window`) and the heavy test scene that comes after this both need it.
- The measured costs don't regress. `tools/measure.sh` stays as today, within noise:
  - idle: 0 CPU, 0 wake-ups
  - caret: about 5 wake-ups a second
  - spinner: about 25–36 wake-ups a second, GPU render about 0.13%

## Non-goals (for this step)

- Keyboard input and typing. The text field gets focus and a blinking caret but takes no keys;
  keyboard (xkbcommon, compose keys) is the next feature.
- Scrolling, clipping and virtualized lists: the heavy-scene step.
- Animations and transitions beyond timers (the spinner and caret are timers).
- A theming system: one built-in `Theme` with the demo's colors, nothing configurable beyond it.
- Messages from other threads into the UI (a proxy that wakes the run loop). Kapelle's window
  will need it; it comes with that work.
- A macro DSL. The API is plain Rust: functions, tuples, builder methods.
- Accessibility, other platforms, multiple windows, hot reload (as for zax as a whole).

## Anti-goals: these would make it a failure even if it works

- Any per-change work that walks or rebuilds the whole view tree, or compares an old tree with
  a new one. That's approach B, rejected below. One exception for now: after a layout pass, the
  laid-out nodes may be walked to find whose box changed (see Layout).
- Any work while nothing changes. No polling, and no timer that runs while its widget is hidden,
  unfocused or gone.
- An API that needs `Rc<RefCell<…>>` or a `.clone()` before every closure. Signals are `Copy`.
- Hiding the cost model. It must stay knowable what a given change costs; when a change damages
  more than expected, `ZAX_DEBUG_DAMAGE=1` shows it.

## Constraints

- **The existing layers stay.** `render.rs` (Vulkan), `damage.rs`, `wayland.rs` and `text.rs`
  are kept, and the run loop's pacing rules are kept as they are: draw only when damaged, at most
  once per frame callback, deadlines wait while a frame is pending. The new API sits on top of
  the retained node tree (`ui.rs`), which gains a hierarchy and Taffy layout. Its setters remain
  where damage is worked out.
- **Single-threaded.** The reactive runtime is thread-local; signals are `!Send`.
- **Dependencies:** `taffy` 0.17 (already added to Cargo.toml) for layout. No reactive crate: the
  core is zax's own, because each binding has to know whether it affects layout or only paint,
  which no existing crate models.
- **Platform:** Wayland only, KDE, Rust edition 2024, the toolchain already in use.

## Approaches considered

- **A. Signals, view built once (chosen).** The view function runs once and builds the node
  tree. Each dynamic property is a closure bound to the signals it reads; a change reruns only
  those closures, each of which sets one property of one node.
  - For: exact, classified damage with no tree rebuild and no diff. Work is proportional to
    what changed. It is also the model the research ranked as zax's strongest differentiator.
  - Against: the reactive core is new code with its own subtleties (scope disposal, batching,
    ordering). Closures capture `Copy` signals, which takes some getting used to.
- **B. Elm style, as in iced: state, a `view()` rebuilt on every message, then a diff.**
  - For: the simplest mental model.
  - Against: each change costs work proportional to the whole view. A 1,350-row chat needs
    memoization everywhere to get back what A gives for free. That works against the first
    priority, power.
- **C. Hand-written setters plus widgets and layout, as in Qt.**
  - For: nothing hidden.
  - Against: the app still copies state into the UI by hand, which is the part the user found
    horrifying.
- Immediate mode (egui) was dismissed outright: it reruns the whole UI to find out what changed.

The user picked A, with Taffy for layout.

## Design

### Reactive core (`reactive.rs`)

- **Runtime.** A thread-local runtime holds signals, effects, timers and scopes in arenas
  (slot plus generation).
- **`Signal<T>`.** It is `Copy`.
  - `get()` reads it and records it as a dependency of the effect running at the time.
    `get_untracked()` reads without recording.
  - `with(|v| …)` reads by reference, for values that aren't cheap to clone.
  - `set(v)` does nothing when the value is equal (`T: PartialEq`). `update(|v| …)` always
    notifies.
  - Using a disposed signal panics with a message that says so.
- **Effects.** `cx.effect(f)` runs `f` once right away, then again whenever a signal it read
  last time changes. Dependencies are re-recorded on every run.
- **Batching.**
  - Setting a signal only marks its effects dirty. The run loop reruns dirty effects in one
    flush, after it has handled the input, timers and event handlers of an iteration, and before
    layout and paint. Two sets in one handler cause one rerun.
  - The flush repeats until nothing is dirty. A cap stops an endless cycle, panicking in debug
    and logging in release.
  - Effects run in creation order, which is parent before child.
- **Memos.** `cx.memo(f)` is a derived value that caches its result and notifies only when the
  result changes. It is optional in this step; add it if the demo or `for_each` wants it.
- **Scopes.** Every signal, effect, timer and event handler belongs to the scope that was
  current when it was made. Disposing a scope disposes all of that, child scopes included. A
  `for_each` item and the subtree it built live in one scope, so removing the item disposes it.
  Dropping that subtree's nodes from the tree is the UI side's job.
- **The current scope outside building** *(my call, after the builder check)*. An event
  handler, a timer callback and an effect rerun each run with the scope that owns them as the
  current one: the scope of the node the handler is on, of the timer, or of the effect. Anything
  they make belongs there and goes with it. An effect's rerun first disposes what its previous
  run made, the way a `for_each` item's scope is disposed with the item. So making signals or
  timers inside an effect is safe and doesn't accumulate.
- **Timers.**
  - `cx.interval(period, f)` and `cx.timeout(delay, f)` belong to their scope and can be stopped
    through the handle they return.
  - The run loop asks the runtime for the next deadline, replacing `App::deadline`.
  - Timer callbacks run under the same batching as events.
  - Interval steps follow the clock and skip missed ones, as the demo's spinner does now. A
    hidden window gets no frame callbacks, so deadlines wait while a frame is pending and nothing
    runs.

### Properties and their invalidation class

Builder methods take `impl Into<Prop<T>>`, which is a constant `T`, a `Signal<T>`, or a closure
`Fn() -> T`. A constant is applied once. A signal or closure becomes an effect that calls the
matching node setter. Every setter has a fixed class:

| class | properties | what a change does |
|---|---|---|
| paint | background color, text color, border color, `visible` (keeps its space), caret and spinner state | rebuilds the node's primitives; damages its extent (old ∪ new) |
| layout | text content, font size, size, min/max size, padding, gap, flex settings | marks the node's Taffy node dirty; the next layout pass works out who moved |

Setters stay no-ops when the value is unchanged (as `ui.rs` setters are today).

### Tree and layout (`ui.rs`, with Taffy)

- **Hierarchy.** Nodes gain a parent and children, and each node has a Taffy node. The `Ui` owns
  a `TaffyTree` whose node context identifies the zax node (text nodes are measured).
- **Kinds.**
  - Box: a container with optional background, border and radius.
  - Text: Parley-laid-out text, wrapping at the width Taffy offers.
  - Custom paint: the spinner, and the caret within the text field. It may also simply be boxes;
    left to the builder.
- **Measuring text.**
  - Taffy's measure function lays the text out with Parley at the offered width and returns its
    size.
  - Shaping is cached per node and re-done only when the text, font size or color changes.
    Re-wrapping at a new width re-breaks lines without reshaping.
  - Taffy may measure a node several times per pass, so the measure path caches by width.
- **The layout pass.**
  - It runs only when something layout-class is dirty, or the window size or scale changed.
  - `compute_layout_with_measure` runs from the root at the window's logical size.
  - Then the laid-out nodes are walked to find every node whose absolute box changed. Each one
    has its primitives rebuilt (positions snapped to physical pixels, as now) and its old and
    new extents damaged.
  - A full walk is acceptable in this step. Restricting it to the subtrees Taffy recomputed is a
    later optimization, measured first.
- **Paint order** is tree order: a parent before its children, earlier siblings before later
  ones.

### Views and widgets

- **`View`.** `trait View { fn build(self, cx: &mut Cx) -> NodeId }` (or similar) consumes the
  view description and makes its nodes and effects, once.
- **Children.** Tuples of views are children (implemented for tuple sizes up to about 12), and
  `Vec<impl View>` too.
- **Common builder methods,** available on every view through one wrapper or trait:
  - `.padding()`, `.gap()`
  - `.size(w, h)`, `.width()`, `.height()`, `.min_*` and `.max_*`, `.grow()`
  - `.align_*()` and `.justify_*()` for the common flex cases
  - `.background(prop)`, `.border(width, color)`, `.radius()`
  - `.visible(prop)` (paint class: hidden keeps its space)
  - `.on_click(f)`
- **Widgets:**
  - **`column(children)` and `row(children)`:** flex containers.
  - **`text(prop)`:** with `.size()`, `.color()`, `.dim()` (the theme's dim color), and
    `.wrap()` if wrapping is not the default. The builder decides that default.
  - **`button(label_prop)`:** a box with centered text and its own hover and pressed signals.
    Hover changes only its background (paint class).
  - **`spinner()`:** the demo's eight dots. It runs a 12-per-second interval only while visible;
    an effect on its visibility starts and stops the timer.
  - **`text_field()`:** a bordered box with `.placeholder()`. Clicking it takes focus (border
    in the accent color, caret shown and blinking every 500 ms); clicking elsewhere gives focus
    up and stops the blink timer. It takes no keys yet. `.autofocus(prop)` focuses it when
    built while the prop is true. That's what the demo's `--focus` flag uses, which
    `tools/measure.sh` needs *(my call, after the builder check)*.
  - **`for_each(items: Signal<Vec<T>>, key: Fn(&T) -> K, view: Fn(Signal<T>) -> impl View)`:**
    keyed, with `T: Clone + PartialEq`. *(My call, after the builder check; see below.)*
    - On change it diffs keys, disposes the scopes and nodes of removed items, builds new ones,
      and reorders children with `set_children`.
    - Each item gets a `Signal<T>` that `for_each` makes inside the item's own scope and passes
      to the view function. A kept key's view is never rebuilt. When the value under a kept key
      changes, `for_each` sets that item's signal, and only the effects reading it rerun (an
      equal value reruns nothing).
    - The app hands `for_each` plain data and never makes per-item signals, so removing an item
      disposes everything it owned and nothing leaks.
    - Kapelle's `RowOp::Set/Insert/Remove` all become plain edits of the items `Vec`.

### Input, hover and focus

- **Hit testing** uses the absolute laid-out boxes of nodes that have a click handler or are
  otherwise interactive: the topmost in paint order wins.
- **Hover.** The `Ui` tracks the node under the pointer. It sets the hover signal of the node it
  leaves and the one it enters, if they have one (buttons do). Moving within one node sets
  nothing.
- **Clicks.** Press and release on the same node is a click; its handler runs inside the batch.
- **Focus.** The `Ui` holds the focused node. A click on a focusable node focuses it; a press on
  anything else clears focus. Focus is a signal the text field reads.
- **The cursor** stays the default arrow. Shapes per widget come later.

### The run loop and the public entry point

- **`zax::run(options, build)`.** `build: impl FnOnce(&mut Cx) -> impl View` replaces the
  `App` trait.
- **One iteration of the loop:**
  1. handle input: hover, press and release become handler calls
  2. run due timers, if no frame is pending
  3. flush effects
  4. run layout if it's dirty
  5. if anything is damaged and no frame is pending, draw as today
  6. wait in `poll` until the runtime's next deadline, or with no timeout
- **The raw layer.** `App` and the raw `Ui` node API stop being public. `Options` gets a
  `Default`.
- **Environment variables** keep working as they are: `ZAX_STATS`, `ZAX_DEBUG_DAMAGE`,
  `ZAX_REDRAW`, `ZAX_NO_INCREMENTAL`, `ZAX_FIFO` and `ZAX_IMAGES`.

### Theme

One `Theme` struct holds the demo's current colors, sizes and font size, and widgets read it from
`Cx`. That's all for this step.

## Testing and acceptance

**Unit tests, without Wayland or a GPU:**
- **The reactive core:**
  - dependency tracking and re-tracking: a branch that stops reading a signal stops depending
    on it
  - `set` with an equal value notifies nothing
  - two sets in one batch cause one rerun
  - disposing a scope stops its effects and timers
  - the flush's cycle cap
- **Timers:** next deadline, skipping missed interval steps, disposal.
- **Layout,** on a `Ui` that has no renderer:
  - a column and row tree gets the expected boxes
  - text measures by its content
  - a wider label moves its later siblings, and only they get damage
- **Damage, through the public API,** headless:
  - incrementing the counter damages only the label's old ∪ new box
  - hovering a button damages only that button
  - a spinner step damages only the spinner
  - nothing runs or damages when an unrelated signal changes
- **`for_each`:**
  - insert, remove, move and update-in-place under a key
  - a kept item's nodes are never rebuilt
  - a removed item's scope is disposed: its effects no longer run

**Against the running demo:**
- `tools/shot.sh` shows the same window as today's (`--spin --focus` and `ZAX_DEBUG_DAMAGE=1`
  tint only the spinner and the caret).
- `tools/measure.sh` shows no regression against the README's table (see Goals). The demo's
  `--spin` and `--focus` flags stay.
- `cargo clippy --all-targets` is clean, and the existing tests keep passing.

## Calls made by the designer, not the user

- **`for_each` makes and owns a `Signal<T>` per item and passes it to the view.** The
  alternatives were letting the app make per-item signals, or making the app dispose them by
  hand. With either, signals made outside an item's scope outlive the item, leaking one or more
  per row in a long chat.
- **Handlers, timer callbacks and effect reruns run in their owner's scope,** and an effect's
  rerun disposes what its previous run made.
- **`text_field().autofocus(prop)`** is the public way to start focused, used by the demo's
  `--focus` flag.
- **`visible` keeps its space** (paint class). A layout-class show/hide (`display: none`) is
  left for when something needs it.
- **No proxy for other threads yet;** it comes with Kapelle's window.

## Left to the builder

- How the arenas, ids and generations are built.
- How effects are scheduled within the flush, beyond "creation order, repeat until clean".
- Exact names of builder methods beyond those listed, and the tuple arity.
- How Taffy's measure results are cached, and how custom-painted widgets are represented.
- Whether `memo` lands in this step.
- File and module layout; the existing `ui.rs` may be split.
