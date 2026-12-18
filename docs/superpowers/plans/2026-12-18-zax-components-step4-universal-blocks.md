# zax components, step 4: the universal blocks — implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The blocks any app shows content with: stripes, panels (one view, or spread over list
rows), disclosures, code blocks, and Markdown, all in zax; nothing of Kapelle's own.

**Architecture:** Two foundations first: per-corner radii in the one pipeline (a rectangle's unused
`uv` carries four radii) with a stripe decoration, and a clipboard handle and line tints for text.
Then each block is a builder in `src/components/`, as in step 3. Markdown is parsed by
pulldown-cmark into a small block tree (pure, tested alone), and drawn as one text node per
paragraph or list item; when the source changes and the tree keeps its shape (a reply streaming),
only the texts' spans are set, so only the paragraph that changed is shaped.

**Tech Stack:** Rust 2024; new: `pulldown-cmark` 0.13 (default features off, as Kapelle has it).

**Spec:** `docs/superpowers/specs/2026-12-17-zax-components-design.md` ("Blocks (universal; step
4)", "Markdown in zax", "Scale: what a block may cost", anti-goals).

## Global Constraints

- Priorities, strictly: power (zero work when idle), then input latency, then throughput.
- A still window wakes 0 times a second; the only timer here is a code block's 1.5 s check after
  copying.
- Every value from the theme; the design lint (`ZAX_LINT=1`) finds nothing in the gallery.
- One node and one text layout per paragraph or list item, never per span, word or line; a code
  block is one text layout. Streaming into the last paragraph shapes that paragraph alone.
- Markdown options as Kapelle's: strikethrough and task lists on; tables shown as their source
  text; raw HTML and images dropped. Kapelle's link rules stay in Kapelle: `.link_for_code(hook)`
  and `.on_link(f)`.
- No new dependency but `pulldown-cmark`. Shader changes are compiled with `--features shaders`
  and the SPIR-V committed.
- The machine is shared: check cost by counts (shapes, nodes, layout passes, wake-ups), not times.
- Never `cargo clean`. Commit per task on `components-step4`.

## Decisions (the builder's calls the spec leaves open)

- Per-corner radii: `BoxStyle::corners: Option<[f32; 4]>` (top-left, top-right, bottom-right,
  bottom-left), `ViewExt::corners([f32; 4])`; a shadow keeps the uniform radius. The lint reads a
  box with corners by its largest.
- A stripe is 3 px (a decoration, like a border, not spacing), full height, at the left edge
  inside the box, rounded ends: `ViewExt::stripe(color)`.
- `Cx::clipboard() -> Clipboard` (Clone, 'static) with `copy(&self, text)`: what a handler copies.
- Line tints: `pub struct LineTint { pub first: usize, pub count: usize, pub color: Color }`, lines
  counted by `\n` (a text's paragraphs); drawn behind the glyphs across the text's whole width.
- `panel(children)`: a column on `sunken`, radius MEDIUM, padding 12, gap 8, no border.
  `.panel_part(PanelPart::{First, Middle, Last, Only})` on any view: `sunken` with the corners of
  that part of a panel.
- `disclosure(header, body)`: `.open(Signal<bool>)` (two-way); the header row (chevron, then the
  header view, gap 8) toggles it on click; the body is built on first open and kept after closing,
  taking no place while closed.
- `code_block(code)`: `.lang(…)` (header says `text` when empty), `.spans(…)` (coloured spans
  instead of plain), `.tints(…)`, `.wrap()` (wrap instead of scrolling sideways). On `sunken`, a
  hairline border, radius MEDIUM; header (language, small dim; a small ghost "Copy" button whose
  icon cross-fades to a check for 1.5 s); a hairline; the code in mono at the small size, selectable,
  its last line's `\n` not shown.
- `markdown(source)`: `.size(TypeSize)` (body unless told), `.on_link(f)`, `.link_for_code(hook)`.
  Blocks 12 apart; headings bold at the type scale's heading steps; list items with a marker
  column (`•`, `N.`, or a task box) 24 wide, items 4 apart; quotes with a `text_faint` stripe and
  16 inset; rules a separator; fenced code a `code_block`; tables their source in mono.

## Review Focus

1. Streaming: appending to the last paragraph (or the last list item, or inside a code fence)
   updates the text in place: no node rebuilt, one paragraph shaped; a change that alters the
   shape (a new paragraph, a list starting) rebuilds without panicking or leaking nodes.
2. Markdown that is malformed or partial (an unclosed fence, a `**` without its end, a list item
   with nothing after its marker, deep nesting): renders something sensible, never panics.
3. A disclosure toggled quickly (open, close before it finished, open): the height retargets; the
   body is built once; closed, it costs nothing and takes no place.
4. A code block's copy clicked twice within 1.5 s: one check, its timer restarted; left alone it
   goes back and settles (no timer, no frames).
5. Corner radii and stripes in a scaled or scrolled view: drawn and damaged where the box is.

---

### Task 1: Corners and stripes

**Files:** Modify `shaders/ui.wgsl` (+ `ui.spv`, its hash), `src/render.rs` (`Instance::quad_corners`),
`src/ui.rs` (`BoxStyle::corners`, `Decor::stripe`, `set_corners`, `set_stripe`, emit, extent),
`src/ui/lint.rs`, `src/view.rs` (`Modifier::{Corners, Stripe}`, `ViewExt::{corners, stripe}`),
`src/component_tests.rs`.

- [ ] **Step 1: Failing tests:** `a_box_with_corners_draws_each_its_own_radius` (the box's quad
  carries the four radii, physical); `a_stripe_is_drawn_down_the_left_edge_inside_the_box` (a quad of
  its colour, 3 px wide, the box's height, at its left); `a_stripes_colour_change_repaints_only_the_box`.
- [ ] **Step 2–4:** run (FAIL), implement (shader: kind 0 with a non-zero `uv` takes the radius of
  the corner its pixel is nearest), compile the shader (`cargo build --features shaders`), run all.
- [ ] **Step 5: Commit** "corners and stripes".

### Task 2: A clipboard for handlers, line tints for text

**Files:** Modify `src/view.rs` (`Cx::clipboard`, `Clipboard`), `src/ui.rs` (`set_line_tints`, emit,
damage), `src/text.rs` (paragraph spans for line rows, if needed), `src/lib.rs`, tests.

- [ ] **Step 1: Failing tests:** `a_clipboard_handle_copies_from_a_click` (a button copying "hello" →
  `take_copy() == Some("hello")`); `line_tints_cover_their_lines_across_the_whole_width` (lines 1..3
  of a 4-line text tinted: one quad from line 1's top to line 2's bottom, as wide as the text's box);
  `changing_line_tints_repaints_only_the_text`.
- [ ] **Steps 2–4**, **Step 5: Commit** "a clipboard for handlers, line tints for text".

### Task 3: Panels and disclosures

**Files:** Create `src/components/blocks.rs`; modify `src/components/mod.rs`, `src/lib.rs`, tests.

- [ ] **Step 1: Failing tests:** `a_panel_is_a_sunken_column_rounded_at_its_ends`;
  `panel_parts_round_only_their_ends` (First top corners, Last bottom, Middle none, Only all);
  `a_disclosure_builds_its_body_on_first_open` (body text absent until opened);
  `a_disclosure_opens_to_its_bodys_height_and_turns_its_chevron` (settled: height = measured,
  rotation 90); `a_closed_disclosure_keeps_its_body_and_takes_no_place` (closing: height 0, the next
  view right under the header, body not rebuilt on reopening: built once);
  `a_disclosure_toggled_mid_way_retargets_and_settles`.
- [ ] **Steps 2–4**, **Step 5: Commit** "panels and disclosures".

### Task 4: Code blocks

**Files:** Modify `src/components/blocks.rs`, tests.

- [ ] **Step 1: Failing tests:** `a_code_block_shows_its_language_or_text`;
  `copying_puts_the_code_on_the_clipboard_and_shows_a_check_for_a_while` (take_copy is the code; a
  deadline 1.5 s on; after it, back and settled); `copying_twice_restarts_the_check`;
  `a_code_blocks_last_newline_isnt_a_line`; `a_long_line_scrolls_sideways_unless_wrapped`;
  `a_code_blocks_tints_and_spans_are_drawn`; `a_code_block_is_one_text_layout`.
- [ ] **Steps 2–4**, **Step 5: Commit** "code blocks".

### Task 5: Markdown, parsed

**Files:** Modify `Cargo.toml` (`pulldown-cmark`), create `src/components/markdown.rs` (the model and
parser), tests in it.

**Interfaces:** `pub(crate) enum Md { Para(Vec<Span>), Heading(u8, Vec<Span>), List { start:
Option<u64>, items: Vec<MdItem> }, Quote(Vec<Md>), Rule, Code { lang: String, text: String },
Table(String) }`, `pub(crate) struct MdItem { task: Option<bool>, blocks: Vec<Md> }`,
`pub(crate) fn parse(source: &str, code_link: Option<&dyn Fn(&str) -> Option<String>>) -> Vec<Md>`.

- [ ] **Step 1: Failing tests:** `inline_styles_become_spans` (bold, italic, strike, code, link,
  nested emphasis in a link); `headings_lists_and_quotes_nest`; `tight_and_loose_items_both_hold_paragraphs`;
  `task_items_and_list_starts`; `a_fence_is_code_with_its_language`; `a_table_is_its_source`;
  `html_and_images_are_dropped`; `inline_code_becomes_a_link_when_the_hook_says`;
  `partial_markdown_never_panics` (unclosed fence, `**a`, `- `, 50 nested quotes, empty).
- [ ] **Steps 2–4**, **Step 5: Commit** "markdown: parsed into blocks".

### Task 6: Markdown, drawn

**Files:** Modify `src/components/markdown.rs`, `src/components/mod.rs`, `src/lib.rs`, tests.

- [ ] **Step 1: Failing tests:** `markdown_draws_a_text_per_paragraph_and_item` (node count, text
  count); `headings_take_the_type_scales_steps`; `a_quote_has_a_stripe`; `a_fence_is_a_code_block`;
  `links_call_on_link`; `streaming_into_the_last_paragraph_shapes_it_alone` (no node rebuilt: same
  ids; one shape); `a_new_paragraph_rebuilds_and_frees_the_old_nodes` (node count back to n);
  `markdown_text_is_selectable_within_a_paragraph`; `the_gallerys_markdown_keeps_the_design_rules`.
- [ ] **Steps 2–4**, **Step 5: Commit** "markdown: drawn, updated in place while streaming".

### Task 7: The gallery, pictures, idle

**Files:** `examples/gallery.rs` (a "Blocks" section, `GALLERY_PART=6`; the hand-made disclosure in
"Motion" replaced by `disclosure`), `README.md`, `PERF_LEDGER.md`.

- [ ] **Step 1:** The section: a Markdown sample (headings, a paragraph with every inline style and a
  link, nested and task lists, a quote, a rule, a fence), a code block with a language, one with diff
  tints, a wrapped one; a panel; three list-like rows as panel parts; two disclosures.
- [ ] **Step 2:** `ZAX_LINT=1` over the gallery: no findings. **Step 3:** screenshots dark and light,
  scale 1 and 1.25; fix what looks wrong. **Step 4:** idle: the section left still, 0 wake-ups.
- [ ] **Step 5:** `cargo test`, `cargo clippy --all-targets` clean; commit "gallery: the universal blocks".
