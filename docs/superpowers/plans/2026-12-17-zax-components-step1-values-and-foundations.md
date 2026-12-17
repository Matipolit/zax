# zax components, step 1: design values and foundations 1–6. Implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give zax one set of design values read from Plasma, plus six drawing foundations every
component will need: shadows, icons, scale and rotation, clipping and measured size, styled text, and
cursor shapes. A gallery example shows all of them.

**Architecture:**
- A new `theme` module builds every colour from the accent in OKLCH. It replaces the flat `Theme` in
  `view.rs`.
- Shadows and rotated icons extend the one quad shader. A shadow is quad kind 2; rotation goes in
  `params.w` of the glyph kind.
- Scale becomes a zoom factor carried down the placement walk (`Ctx`/`Placed`), so that painting,
  damage and hit-testing all see transformed boxes.
- Clipping generalises the scroll area's clip.
- Styled text becomes ranged Parley styles on the one text node kind, with decorations (code
  backgrounds, underlines) made alongside its glyph quads.
- The cursor shape is a property of nodes. The run loop sets it on the pointer when the shape under
  it changes.

**Tech Stack:** Rust 2024, ash (Vulkan), wayland-client/-protocols, Parley 0.14, swash/zeno, Taffy 0.17.

**Spec:** `docs/superpowers/specs/2026-12-17-zax-components-design.md` (sections "The design language",
"Plasma input", "Foundations" 1–6, "How it is checked").

## Global Constraints

- Priorities: power, then input latency, then throughput. A still window wakes 0 times a second and
  draws nothing, whatever any foundation is showing.
- One pipeline (`shaders/ui.wgsl`): instanced quads. There is no second pipeline or render pass.
- Damage stays exact. Any pixel a shadow, a scaled view, a rotated icon or a text decoration can
  touch is counted in its node's extent and `sub`.
- Every gap, padding and size is a multiple of 4 logical px. Type sizes are 12/13/15/18/22, with line
  heights on the 4 px grid.
- Radii are 6/10/14/full. Spacing is 4, 8, 12, 16, 24, 32.
- Motion presets:
  - `quick`: a 120 ms ease-out tween
  - `standard`: a critically damped spring, about 300 ms
  - `gentle`: a spring, about 450 ms, with slight overshoot
- New crates: none in this step. Icons are rasterized with `swash::zeno`, which is already a
  dependency.
- Commits happen only when the user asks. The "Commit" steps below mean: stop at a clean, tested
  state. Commit only if the user has said to.
- After every task:
  - `cargo test` passes, with `check_placement` running in every layout.
  - `cargo clippy --all-targets` is clean.

## Review Focus

- **Scale 1.25.** A shadow, a scaled view or a rotated icon at fractional display scale leaves no
  stale pixel at its edges after it moves or animates. Tests run at scale 1.25 and compare damage
  against the old and new extents.
- **A scaled subtree containing a list or a scroll area.**
  - Rows show where they paint.
  - The pointer reaches what it is over.
  - Covered by `a_list_inside_a_scaled_view_paints_and_hits_its_rows` in Task 3.
- **An animated measure.** A height animated toward its measured content must not feed back:
  measure, then layout, then measure again. Covered by `measuring_costs_at_most_one_more_pass` in
  Task 5.
- **Hovering a link inside a list row far down a virtualized list.** The link geometry is in the
  row's own coordinates, so a scrolled list still hit-tests it. Covered by
  `a_link_in_a_scrolled_list_is_found_under_the_pointer` in Task 6.
- **No Plasma config, or a broken one** (a missing file, junk values, a colour with three of four
  fields). Zax still starts, with defaults. Covered by `broken_kdeglobals_falls_back` in Task 1.

---

### Task 1: Design values and Plasma input

**Files:**
- Create `src/theme.rs`. It holds `Theme`, the palette builder, OKLCH, and the `kdeglobals` parser,
  with unit tests at the bottom.
- Modify:
  - `src/view.rs`: remove the old `Theme`; `Cx::theme` returns `&Theme` from `crate::theme`.
  - `src/widgets.rs`, `src/app.rs`, `src/lib.rs`, `src/tests.rs`, `examples/*.rs`: move to the new
    field names.

**Interfaces:**

- Produces `pub struct Theme`. Every field is `pub`.
  - Modes and fonts:
    - `dark: bool`
    - `ui_font: String`
    - `mono_font: String` (family names; `""` means the generic family)
  - Colour roles, each a `Color`:
    - `canvas`, `surface`, `sunken`, `raised`
    - `border`, `border_strong`
    - `text`, `text_dim`, `text_faint`
    - `accent`, `on_accent`, `accent_soft`
    - `positive`, `negative`, `warning`, `link`
    - `hover`, `pressed`: overlays, which are `text` at alpha 0.06 and 0.10
  - Values:
    - `type_scale: TypeScale`
    - `shadow_rest: Shadow`
    - `shadow_float: Shadow`
    - `motion: Motion`
- `pub struct TypeScale`:
  - `caption: TypeSize`
  - `small: TypeSize`
  - `body: TypeSize`
  - `title: TypeSize`
  - `heading: TypeSize`
- `pub struct TypeSize { pub size: f32, pub line: f32 }`. The values are 12/16, 13/20, 15/24, 18/24
  and 22/28.
- `pub mod space { pub const XS: f32 = 4.0; S = 8; M = 12; L = 16; XL = 24; XXL = 32 }`
- `pub mod radius { SMALL = 6; MEDIUM = 10; LARGE = 14; FULL = 9999 }`
- `pub struct Motion`:
  - `quick: Transition` (`Transition::tween(120, Ease::Out)`)
  - `standard: Transition` (`Spring { response: 0.3, damping: 1.0 }`)
  - `gentle: Transition` (`Spring { response: 0.45, damping: 0.8 }`)
- `#[derive(Clone, Copy, Debug, PartialEq)] pub struct Shadow { pub offset: (f32, f32), pub blur: f32, pub spread: f32, pub color: Color }`.
  `blur` is the Gaussian sigma in logical px. Task 2 consumes this.
- `impl Theme`:
  - `pub fn new(accent: Color, dark: bool, ui_font: &str, mono_font: &str) -> Theme`
  - `pub fn plasma() -> Theme`, which reads `$XDG_CONFIG_HOME/kdeglobals`, falling back to
    `~/.config/kdeglobals`
  - `pub fn light(self) -> Theme`
  - `pub fn dark(self) -> Theme` (the same accent and fonts in the other mode)
  - `Default` is `Theme::new(rgb(0x3b82f6), true, "", "")`
- `pub(crate) struct Plasma { accent: Option<Color>, window: Option<Color>, font: Option<String>, fixed: Option<String> }`
  and `pub(crate) fn parse_kdeglobals(text: &str) -> Plasma`.
- `pub fn oklch(l: f32, c: f32, h: f32) -> Color` and `pub fn to_oklch(c: Color) -> (f32, f32, f32)`,
  with `h` in degrees.
- `pub fn contrast(a: Color, b: Color) -> f32`: the WCAG ratio.
- `Options::default().theme` becomes `Theme::plasma()`. The `Driver` and tests keep
  `Theme::default()`.
- The lib exports `Theme`, `TypeSize`, `Shadow`, `Motion`, `space`, `radius`, `oklch`.

**How the palette is made:**
- Neutrals take the accent's hue at chroma 0.012.
- Dark-mode lightness: canvas 0.18, sunken 0.155, surface 0.215, raised 0.25, border 0.30,
  border_strong 0.38, text 0.93, text_dim 0.72, text_faint 0.55.
- Light-mode lightness: canvas 0.985, sunken 0.955, surface 1.0, raised 1.0, border 0.90,
  border_strong 0.82, text 0.22, text_dim 0.45, text_faint 0.60.
- Status colours use fixed hues (positive 145°, negative 25°, warning 75°) at C 0.15, L 0.75 dark or
  0.52 light.
- `accent` is the given colour. In light mode, its lightness is clamped down until it reaches 3:1
  against canvas.
- `on_accent` is the canvas colour or near-white, whichever contrasts more with the accent.
- `accent_soft` is the accent at alpha 0.22 in dark mode, 0.16 in light.
- `link` is the accent's hue at the text lightness of `text_dim`.
- Shadows:
  - dark: rest `(0,1) blur 2 a 0.35`, float `(0,8) blur 12 a 0.45`
  - light: rest `(0,1) blur 2 a 0.10`, float `(0,8) blur 14 a 0.16`
  - black, spread 0

These are starting values. Task 8's screenshots judge them.

**Plasma rules:**
- The accent is `[General] AccentColor` if present, else `[Colors:Selection] BackgroundNormal`.
- Dark mode means the relative luminance of `[Colors:Window] BackgroundNormal` is below 0.5.
- The fonts are the first comma-separated field of `[General] font=` and `fixed=`.
- A colour is `r,g,b` or `r,g,b,a` in 0–255. Anything else counts as missing.
- A missing file or missing keys fall back to the `Default` values.

- [ ] **Step 1: Write the failing tests** in `src/theme.rs`:
  - `oklch_round_trips`: `to_oklch(oklch(0.7, 0.1, 40.0))` is within 1e-3 of its input, and white
    gives L≈1, C≈0.
  - `kdeglobals_gives_accent_mode_and_fonts`:
    - Parse a sample that contains this user's sections (Selection `254,128,25`, Window `29,32,33`,
      `font=Ubuntu Sans,10,…`, `fixed=JetBrainsMonoNL Nerd Font Mono,10,…`).
    - `Theme::from_plasma_text(&sample)` gives:
      - accent `[254/255, 128/255, 25/255, 1]`
      - `dark == true`
      - `ui_font == "Ubuntu Sans"`
    - `AccentColor=1,2,3` in `[General]` wins over Selection.
  - `broken_kdeglobals_falls_back`:
    - `""`, `"garbage\n[General]\nAccentColor=12,13"` and `"[Colors:Window]\nBackgroundNormal=x"`
      all give the default accent, `dark == true` and empty fonts.
    - This needs `pub(crate) fn from_plasma_text(text: &str) -> Theme`, which `plasma()` calls.
  - `text_roles_contrast_on_canvas`, for both modes and for accents blue, Gruvbox orange `0xfe8019`
    and yellow `0xfabd2f`:
    - `contrast(text, canvas) >= 7`
    - `text_dim >= 4.5`
    - `text_faint >= 3`
    - `contrast(on_accent, accent) >= 3`
    - each of positive, negative and warning `>= 3` on canvas
  - `neutrals_lean_toward_the_accent`: the hue of `surface` is within 5° of the accent's hue (for a
    chromatic accent).
  - `the_rhythm_is_four`: every `space::*` value, every `line`, and every radius other than `FULL`
    is a multiple of 4, except `radius::SMALL` (6) and `radius::MEDIUM` (10), which the spec fixes.
    The test lists those two exceptions by name.
- [ ] **Step 2:** Run `cargo test theme::`. It fails to compile because the module is missing.
- [ ] **Step 3:** Implement `src/theme.rs` as specified. Move the widgets:
  - `background` becomes `canvas`
  - `dim` becomes `text_dim`
  - `button` becomes `surface`
  - `button_hover` becomes `surface` with the `hover` overlay
  - `font_size` becomes `type_scale.body.size`

  Blending an overlay over a colour is `pub fn over(base: Color, overlay: Color) -> Color` in
  `theme.rs`. `Ui::background` is set from `theme.canvas` where the driver creates the `Ui`.
- [ ] **Step 4:** Run `cargo test` and `cargo clippy --all-targets`. Everything passes.
- [ ] **Step 5: Commit** (see Global Constraints).

### Task 2: Linear sampling and shadows

**Files:**
- Modify:
  - `shaders/ui.wgsl`: quad kind 2, a blurred rounded rectangle
  - `src/render.rs`: `Instance::shadow`; the sampler becomes `LINEAR`
  - `src/ui.rs`: `BoxStyle.shadow`; `emit`, `extent_with` and `update_sub`; `set_shadow`
  - `src/view.rs`: the `.shadow(…)` modifier

**Interfaces:**
- Consumes `theme::Shadow`.
- Produces:
  - `BoxStyle { …, pub shadow: Option<Shadow> }`
  - `Ui::set_shadow(&mut self, id: NodeId, shadow: Option<Shadow>)`, a paint-class change. Unlike
    other paint changes, it also refreshes `sub` up the ancestors: call a new
    `fn refresh_sub_up(&mut self, id: NodeId)` that recomputes `update_sub` from `id` to the root.
  - `ViewExt::shadow(self, s: impl IntoProp<Option<Shadow>>)` (needs
    `IntoProp<Option<Shadow>> for Shadow` and `for Option<Shadow>`).
  - `Instance::shadow(shape: Rect, radius: f32, sigma: f32, color: Color) -> Instance`:
    - The quad's `rect` is `shape` outset by `ceil(3·sigma)` physical pixels.
    - `params = [radius, sigma, 2.0, 0.0]`.
    - `uv.xy` holds the shape's own `x0, y0` and `uv.zw` its `x1, y1`, so the shader knows the shape
      inside the larger quad.
- The shadow's shape is the node's box, moved by `offset` and grown by `spread` (logical × scale).
  It is drawn before the background.
- `fn shadow_extent(&self, n: &Node, r: Rect) -> Rect` gives the pixels it can touch. It is unioned
  into `extent_with`, and its logical equivalent into `update_sub`.

**Shader:** kind 2 computes Evan Wallace's closed-form rounded-box shadow: four Gaussian samples
along y of an erf-integrated row, with the erf approximation
`s - s / (1 + (0.278393 + (0.230389 + 0.078108·a²)·a)·a)^4`. Coverage is multiplied into
`color.a`. Pixels inside the shape still draw: the background covers them.

**Sampler:** switch to LINEAR for min and mag. Unscaled glyphs sit on whole pixels with 1:1 texels,
so they sample identically. Scaled and rotated quads (Tasks 3 and 4) need it.

- [ ] **Step 1: Write the failing tests** in `src/ui.rs` tests:
  - `a_shadow_paints_past_the_box_and_is_damaged_whole`, at scale 1.25:
    - A 100×40 box at (50,50) gets `Shadow { offset: (0, 8), blur: 12, spread: 0, color }`.
    - `ui.extent(id)` contains the box snapped and outset by `ceil(36·1.25)` below.
    - `take_damage()` after `set_shadow(None)` covers that same extent.
    - Painting emits a kind-2 instance before the background quad.
  - `a_shadow_counts_in_its_parents_subtree_bounds`:
    - A shadowed child sits at the bottom of a column inside a scroll area that is scrolled so only
      the shadow's tail shows.
    - Damage over the tail paints the child (visits.painted counts it).
  - `changing_a_shadow_repaints_without_layout`: `needs_layout()` is false after `set_shadow`, and
    `visits.placed == 0` after `layout()`.
- [ ] **Step 2:** Run `cargo test shadow`. It fails to compile.
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** Run `cargo test` and clippy. Everything passes. Run `tools/shot.sh` with the demo
  and see it unchanged: glyphs are as sharp as before linear sampling.
- [ ] **Step 5: Commit.**

### Task 3: Scale about the centre

**Files:**
- Modify:
  - `src/ui.rs`: `Node.scale`, `Node.placed_scale`; `Ctx.zoom`, `Placed.zoom`; `placed`,
    `child_ctx_at`, `text_origin`, `extent_with`, `emit`, `update_sub`, `damage_sub`,
    `paint_walk`, `raster_walk`, `hit_walk`; `set_scale`
  - `src/ui/lists.rs`: anywhere a list range comes from a window or surface `y`, divide by zoom
  - `src/ui/scrolling.rs`: offsets in the child context are multiplied by zoom
  - `src/render.rs`: `Instance::scaled(self, zoom: f32) -> Instance`, which scales `rect` about the
    origin and `params.x` (radius) and `params.y` (border or sigma) by `zoom`
  - `src/view.rs`: `Modifier::Scale`, `ViewExt::scale(impl IntoProp<f32>)`

**Interfaces:**
- Produces:
  - `Ui::set_scale(&mut self, id: NodeId, s: f32)`. It is transform-class, like `set_offset`, with
    the same list `touched` push and `mark_parent_dirty`. Nothing is laid out again.
  - `ViewExt::scale`.
  - `Animatable` already covers `f32`, so `cx.animated(…)` feeds it.
- Rules:
  - A node's placed box:
    - Its unzoomed centre is
      `c = ctx.origin + (loc + placed_offset + size/2)·ctx.zoom`.
    - Its box is `c ± size/2 · ctx.zoom · placed_scale`.
    - Its `zoom` is `ctx.zoom · placed_scale`.
  - Children are placed at `origin + loc·zoom`, with size `size·zoom`.
  - `sub` stays in the node's own unscaled coordinates. Wherever it is used, it is
    `sub.scale(p.zoom)` (a new `LRect::scaled(k)`, about the origin) translated to the box.
  - In `update_sub`, a child with `scale ≠ 1` contributes its `sub` scaled by its own scale about
    its centre.
  - Glyph and spinner instances get `Instance::scaled(zoom)` relative to their origin before the
    offset.
  - A layer under a scaled node ignores the scale. This is documented on `.scale()`.
- `moved` in `place` compares `zoom` too.

- [ ] **Step 1: Write the failing tests**, at scale 1.25:
  - `scaling_repaints_old_and_new_extent_without_layout`:
    - A 100×100 box at (100,100) with a 50×50 child at (10,10) is set to `set_scale(id, 0.5)`.
    - `visits.placed` counts only the scaled node's moved-whole visit, and its children are not
      entered.
    - `bounds(id) == (125,125,50,50)`.
    - `bounds(child) == (130,130,25,25)`.
    - The damage covers both the old and the new extents.
  - `the_pointer_reaches_a_scaled_view_by_its_scaled_box`:
    - Under `scale(0.5)`, a point in the old box outside the new one hits nothing.
    - A point inside the new one hits the child.
  - `scaled_text_draws_scaled_glyphs`:
    - The text's glyph instances under `scale(2.0)` have twice their unscaled width (±1 px).
    - The extent covers them.
  - `a_list_inside_a_scaled_view_paints_and_hits_its_rows`:
    - A 50-row list in a scroll area, all inside `scale(0.5)`.
    - Painting a damage over the area's centre paints the rows drawn there and no others (compare
      against `bounds`).
    - `hit` at a row's centre finds that row.
- [ ] **Step 2:** Run the tests. They fail.
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** Run `cargo test` (including `check_placement`) and clippy. Everything passes. Run
  the mutation checks from earlier (scratchpad `mutate*.py`) to see that they are still caught.
- [ ] **Step 5: Commit.**

### Task 4: Icons, with rotation

**Files:**
- Create:
  - `tools/lucide.py`: fetches the listed Lucide SVGs from `https://unpkg.com/lucide-static@latest/icons/<name>.svg`
    into the scratchpad, turns `path`, `circle`, `rect`, `line`, `polyline` and `polygon` into SVG
    path strings, and writes `src/icons_data.rs`
  - `src/icons_data.rs`: generated and committed, with Lucide's ISC licence notice at its top
  - `src/icons.rs`: the `Icon` enum and rasterizing
- Modify:
  - `src/text.rs`: `Atlas::icon(&mut self, icon: Icon, px: u32) -> GlyphSlot`, cached in an
    `icons: HashMap<(Icon, u32), GlyphSlot>`. It is built with `zeno::Mask` from each path,
    stroked at width `2·px/24` with round caps and joins, scaled `px/24`, into a `px×px` image
    placed with the shelf packer
  - `src/ui.rs`: `Kind::Icon { icon, color, rotation }`; `new_icon`, `set_icon_color`,
    `set_rotation`
  - `shaders/ui.wgsl`: glyph kind with `params.w ≠ 0` samples rotated about the quad's centre
  - `src/render.rs`: `Instance::glyph_rotated(rect, uv, color, radians)`
  - `src/widgets.rs`: the `icon` view
  - `src/lib.rs`: exports

**Interfaces:**
- Produces:
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub enum Icon`, with one variant per spec
    icon:
    - `ChevronRight`, `ChevronDown`, `Check`, `X`, `Plus`, `Copy`, `ArrowUp`, `Square`
    - `Terminal`, `File`, `FilePen`, `Search`, `Globe`, `Users`
    - `CircleHelp`, `CircleAlert`, `CircleCheck`, `CircleX`, `Octagon`
    - `Paperclip`, `Settings`, `PanelLeft`, `Sparkles`, `Shield`, `Clock`, `Ellipsis`,
      `CornerDownLeft`

    `Ellipsis` is Lucide's current name for more-horizontal. Each variant has
    `fn paths(self) -> &'static [&'static str]`.
  - `pub fn icon(icon: Icon) -> IconView`, with:
    - `.size(f32)`: default 16, logical; the node's box is size×size
    - `.color(impl IntoProp<Color>)`: default `text_dim`
    - `.rotation(impl IntoProp<f32>)`: degrees, clockwise
  - `Ui::new_icon(icon: Icon, size: f32, color: Color) -> NodeId`
  - `Ui::set_rotation(id, degrees)`, which is paint-class
- The icon is rasterized at `round(size·scale)` physical px, when it is first painted or placed in
  view (as text rasterizes). A rotation change damages only the icon's box.
- Rotation is drawn within the box. Ink farther than size/2 from the centre can be cut at angles
  that aren't multiples of 90°; this is documented. Lucide's glyphs keep within that for the
  chevrons and arrows the components rotate.

- [ ] **Step 1: Write the failing tests:**
  - `icons_rasterize_once_per_size`:
    - Two `Icon::Copy` nodes at 16 and one at 20, at scale 1.25.
    - After layout, the atlas holds two icon slots, of 20×20 and 25×25.
    - Each slot has some nonzero coverage.
  - `every_icon_has_ink`: every variant (iterate `Icon::ALL`) rasterized at 24 px has nonzero
    coverage, so no path failed to parse.
  - `rotating_an_icon_damages_only_its_box_and_lays_nothing_out`: after `set_rotation(id, 90.0)`,
    the damage equals `extent(id)` and `needs_layout()` is false.
  - `a_hidden_icon_is_never_rasterized`: an icon inside `visible(false)` leaves the atlas without
    its slot.
- [ ] **Step 2:** Run the tests. They fail.
- [ ] **Step 3:** Run `python3 tools/lucide.py` and check `src/icons_data.rs`. Then implement the
  rest.
- [ ] **Step 4:** Run `cargo test` and clippy. Everything passes.
- [ ] **Step 5: Commit.**

### Task 5: Clipping and measured size

**Files:**
- Modify:
  - `src/ui.rs`: `Node.clips: bool`, `Node.measure: Option<Signal<(f32, f32)>>`; `child_ctx_at`
    clips children to the node's box when `clips`, and narrows `reach` the same way;
    `update_sub` treats a clipping node like a scroll area (its `sub` is its box plus its own
    shadow); `place` sets `measure` when `size` changes
  - `src/view.rs`: `Modifier::Clip` and `Modifier::Measure`
- Docs: `.measure` explains that the signal is set after the layout pass that changed the size.

**Interfaces:**
- Produces:
  - `ViewExt::clip(self)`
  - `ViewExt::measure(self, into: Signal<(f32, f32)>)`, which takes the logical width and height
    from layout, before offset or scale
  - `Ui::set_clip(id, bool)`, `Ui::set_measure(id, Signal<(f32, f32)>)`
- A measured node sets its signal (no-op if equal) whenever placement gives it a new size. It also
  sets it on its first placement. The effects then run in `Driver::update`'s next loop iteration.

- [ ] **Step 1: Write the failing tests:**
  - `a_clipping_box_cuts_its_children_to_its_bounds`:
    - A 100×40 clip box holds a 100×200 child.
    - The child's instances are clipped to the box.
    - Damage below the box paints nothing of the child.
    - `hit` below the box doesn't reach the child.
  - `measuring_reports_the_laid_out_size`: a text in `.measure(sig)` makes `sig.get()` equal to
    `bounds(text)`'s size after `Driver::update`.
  - `measuring_costs_at_most_one_more_pass`:
    - A disclosure-shaped view: a clip box whose height is bound to the measured height of its
      content, through `cx.animated(…, Transition::None)`.
    - Change the content's text so it wraps to two lines.
    - Count layout passes (a `Visits.passes` counter incremented in `Ui::layout` when it runs). One
      `Driver::update` makes exactly 2 passes.
    - A second `update` with nothing changed makes 0.
- [ ] **Step 2:** Run the tests. They fail.
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** Run `cargo test` and clippy. Everything passes.
- [ ] **Step 5: Commit.**

### Task 6: Styled text and links

**Files:**
- Modify:
  - `src/text.rs`: `TextStyle` and `SpanStyle`; `shape` takes a style and spans; `TextBlock`
    gains `decor: Vec<Instance>` (code backgrounds, underlines, strikes) and
    `links: Vec<(Rect, u16)>` (physical rects relative to the origin, with the index of their
    link); `rasterize` makes `decor` and `links` and counts them in `ink`
  - `src/ui.rs`: `TextNode` holds `style: TextStyle` and `spans: Vec<Span>` instead of
    size and colour; `emit` draws `decor` before the glyphs; link hover state
    `hovered_link: Option<(NodeId, u16)>`; clicking a link
  - `src/widgets.rs`: `text` uses the theme's UI font and its line heights; the new `rich` view
  - `src/lib.rs`: exports

**Interfaces:**
- Produces:
  - `#[derive(Clone, Debug, PartialEq)] pub struct Span { pub text: String, pub style: SpanStyle }`
  - `#[derive(Clone, Debug, Default, PartialEq)] pub struct SpanStyle`, with fields:
    - `weight: Option<u16>`
    - `italic: bool`
    - `size: Option<f32>`
    - `color: Option<Color>`
    - `mono: bool`
    - `background: Option<Color>`
    - `underline: bool`
    - `strike: bool`
    - `link: Option<String>`
  - `pub fn span(text: impl Into<String>) -> Span`, with chaining:
    - `.bold()`, which is weight 600
    - `.weight(u16)`
    - `.italic()`
    - `.size(f32)`
    - `.color(Color)`
    - `.code()`: mono at 0.9 of the size beside it, background `sunken` set at build time from the
      theme, radius `radius::SMALL`/2
    - `.underline()`
    - `.strike()`
    - `.link(target)`: colour `link`
  - `pub fn rich(spans: impl IntoProp<Vec<Span>>) -> Rich`, with:
    - `.size(TypeSize)`
    - `.color(…)`
    - `.on_link(impl FnMut(&str) + 'static)`
  - `pub(crate) struct TextStyle { family: String, mono_family: String, size: f32, line: f32, color: Color }`
  - `Ui::new_rich(spans: Vec<Span>, style: TextStyle) -> NodeId`
  - `Ui::set_spans(id, Vec<Span>)`, which is layout-class like `set_text`
  - `Ui::set_on_link(id, Rc<RefCell<dyn FnMut(&str)>>, Scope)`
  - `Ui::new_text` keeps its signature and builds one unstyled span
- Links:
  - `pointer_move` over a text with links finds the link rect under the pointer. On a change it
    damages the old and new link rects; a hovered link draws a 1 px underline in its colour.
  - The cursor (Task 7) is `Pointer` over a link.
  - Press then release on the same link calls `on_link(target)` instead of `on_click`.
- Code backgrounds are one rounded rect per run per line, from the run's `offset`/`advance` and
  the line's `min_coord`/`max_coord`. They are inflated by 2 px horizontally.

- [ ] **Step 1: Write the failing tests:**
  - `spans_take_their_own_weight_size_and_colour`:
    - `rich([span("a"), span("B").bold().color(red), span("c").size(30)])`.
    - The glyph instances of the "B" run carry red.
    - The block's height is set by the 30 px run.
  - `inline_code_gets_a_background_behind_its_glyphs_and_inside_its_ink`:
    - A decor quad exists.
    - Its rect contains the code run's glyph rects.
    - It is emitted before them.
    - The extent covers it.
  - `hovering_a_link_underlines_it_and_damages_only_the_link`:
    - Pointer onto the link's rect: the damage is within the link rect plus its underline.
    - An underline quad is emitted.
    - Pointer off: the underline is gone.
  - `clicking_a_link_calls_on_link_with_its_target`: press and release over the link call the
    handler with `"https://example.com"`. Press on the link and release elsewhere call nothing.
  - `a_link_in_a_scrolled_list_is_found_under_the_pointer`:
    - Row 30 of a `for_rows` list holds a link, and the list is scrolled to it.
    - Hovering the link's on-screen position underlines it.
  - `text_uses_the_theme_font_and_line_height`:
    - A theme with `ui_font = "DejaVu Sans"` (installed here; `fc-match` resolves it) and body
      15/24.
    - Two lines of text are 48 px tall.
- [ ] **Step 2:** Run the tests. They fail.
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** Run `cargo test` and clippy. Everything passes. Run `examples/heavy --bench` on
  core 9:
  - "stream a word" stays within 10% of the ledger's 0.075–0.096 ms
  - "open at end" stays within 10% of 65–74 ms

  Spans must not slow plain text.
- [ ] **Step 5: Commit.**

### Task 7: Cursor shapes

**Files:**
- Modify:
  - `src/ui.rs`: `Node.cursor: Option<CursorShape>`; `Ui::cursor(&self) -> CursorShape`, which
    gives the hovered link's `Pointer`, else the cursor of the topmost hit node that has one, else
    `Default`; `Ui::set_cursor`
  - `src/wayland.rs`: keep the enter serial; `Window::set_cursor(CursorShape)`, a no-op without
    the protocol
  - `src/app.rs`: after input, if `ui.cursor()` differs from the last one set, call
    `win.set_cursor`; `Driver::cursor()` for tests
  - `src/view.rs`: `ViewExt::cursor(CursorShape)`
  - `src/lib.rs`: export

**Interfaces:**
- Produces `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub enum CursorShape { Default, Pointer, Text, Grab, Grabbing, NotAllowed }`.
  These map to `wp_cursor_shape_device_v1::Shape`.

- [ ] **Step 1: Write the failing tests** (Driver-level, in `src/tests.rs`):
  - `the_cursor_follows_the_view_under_the_pointer`: a row with `text("x").cursor(Text)` and a box
    with `.cursor(Pointer)` gives `Text`, `Pointer`, then `Default` over the background.
  - `a_link_shows_the_pointer`.
  - `the_cursor_is_not_set_again_while_it_stays`: the app-side cache is a pure function
    `fn cursor_change(last: &mut Option<CursorShape>, now: CursorShape) -> Option<CursorShape>`,
    tested directly.
- [ ] **Step 2:** Run the tests. They fail.
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** Run `cargo test` and clippy. Everything passes.
- [ ] **Step 5: Commit.**

### Task 8: Gallery, screenshots, idle check

**Files:**
- Create `examples/gallery.rs`, built from the theme only:
  - swatches of every colour role, labelled
  - the type scale
  - surface, raised-with-rest-shadow and raised-with-float-shadow cards
  - every icon, labelled
  - a chevron that turns 90° on click (`gentle`)
  - a box that scales to 0.96 while pressed (`quick`)
  - a disclosure made of clip, measure and animated height (`standard`)
  - a rich paragraph with bold, italic, strike, inline code and a link that logs its target
  - cursor regions

  `GALLERY_LIGHT=1` uses `Theme::plasma().light()`.
- Modify:
  - `tools/shot.sh`: also builds `gallery`
  - `README.md`: the theme, the foundations, and what's left for step 2
  - `PERF_LEDGER.md`: the Task 6 bench line

- [ ] **Step 1:** `cargo build --release --example gallery`, and run it on the desktop once to see
  it open.
- [ ] **Step 2:** Take screenshots of dark and light at scales 1 and 1.25:
  `SHOT_EXAMPLE=gallery SHOT_SCALE=1 tools/shot.sh <scratchpad>/gallery-dark-1.png`, and so on. Read
  each picture. Adjust the colour steps, shadows and line heights in `theme.rs` until it looks
  finished, keeping Task 1's contrast tests green.
- [ ] **Step 3:** Check idle cost: the gallery left still for 10 s under `tools/sample.py` (via
  `tools/measure.sh`) shows 0 wake-ups/s and 0% CPU.
- [ ] **Step 4:** Run `cargo test` and clippy. Everything passes. Show the screenshots to the user.
- [ ] **Step 5: Commit.**
