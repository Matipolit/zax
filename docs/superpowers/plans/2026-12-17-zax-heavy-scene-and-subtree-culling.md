# Heavy scene and subtree culling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Kapelle-sized thread (about 1,350 rows) scrolls, streams and takes the pointer with work
proportional to what changed and what shows, not to the size of the tree; measured before and after.

**Architecture:** Nodes keep their position relative to their parent and the bounds of their whole
subtree relative to themselves. Absolute positions, clips and opacity are worked out while walking
down the tree for painting and hit-testing, which skip subtrees outside the damage or away from the
pointer. Scrolling changes only the scroll area's offset and damages its viewport; no node is placed
again. After Taffy, placement descends only along paths marked dirty and into nodes whose size changed.

**Tech Stack:** Rust, Taffy 0.17, Parley; zax's `Ui` (src/ui.rs, src/ui/scrolling.rs, src/ui/layers.rs).

**Spec:** docs/superpowers/specs/2026-12-17-zax-components-design.md, section "Scale: what a block may
cost" and step 0 of "Order of work"; README "Not there yet: Walks over every node".

## Global Constraints

- What is drawn stays pixel-for-pixel what it is today: same snapping (`LRect::snap` of the absolute
  box), glyphs at `round((x + inset) * scale)`, layers at whole logical pixels.
- Damage may grow by at most one physical pixel around a subtree that moved; a paint change in place
  still damages exactly the node's own pixels.
- Idle stays at zero work: nothing here adds a timer, a frame or a wake-up.
- No new dependencies.

## Review Focus

- A node moved by its parent's re-layout but not itself dirty (a row pushed down by an inserted row) must still paint at its new place and damage its old one.
- A text node whose wrap width changes because an ancestor resized (window resize) must re-break its lines even though no node was marked.
- Nested scroll areas: the inner area's content is clipped by both viewports and moves with the outer offset.
- A layer inside a scroll area must follow the scroll (its rect and crop) even though scrolling places nothing.
- Hidden subtrees and fully transparent ones are skipped for painting and hit-testing alike.

Each is pinned by a test in Task 2 or 3; in tests every layout pass is also checked against a full
walk (Task 3, step 1).

---

### Task 1: The heavy scene and a timing harness (baseline)

**Files:**
- Create: `examples/heavy.rs`
- Modify: `src/app.rs` (Driver gains `paint`)

**Interfaces:**
- Produces: `Driver::paint(&mut self) -> PaintStats` where `pub struct PaintStats { pub rects: usize, pub instances: usize, pub area: i64 }`:
  takes the window's damage and builds the batches the run loop would draw, returning what they hold.
- Produces: `examples/heavy.rs` with `--bench` (headless, prints a table) and a windowed mode
  (`--stream` appends a word to the last row every 33 ms).

- [x] **Step 1:** The scene: a scroll area holding 1,350 rows in Kapelle's mix: per turn a user message
  (stripe box + wrapped text), 1–3 agent paragraphs (2–5 wrapped lines), a work panel (background,
  radius) with 1–4 tool rows (a row of a small box, a title, a dim detail), every 7th turn a code block
  (14 px text on a background). Deterministic content from the row index. The last row streams.
- [x] **Step 2:** `--bench` builds it in a `Driver` at 1200×900 physical, scale 1.25, and times, as
  median and max over N runs: build + first layout; one scroll step (`scroll_by` 3 px + `update` +
  `paint`) over 200 steps; one streamed word (`set` on the last row's text + `update` + `paint`) over
  200 words; one pointer move (`pointer_move` across the list) over 500 moves; an idle iteration
  (`update` + `paint` with nothing changed). Prints instance counts and damage area too.
- [x] **Step 3:** Run `cargo run --release --example heavy -- --bench`, record the baseline table in
  the README section "A Kapelle-sized thread".

### Task 2: Relative positions, subtree bounds, culled painting and hit-testing

**Files:** Modify `src/ui.rs`, `src/ui/scrolling.rs`, `src/ui/layers.rs`.

**Interfaces:**
- Node loses `bounds`, `local`, `origin`, `surface`, `clip`, `alpha`, `prims`, `extent`; gains
  `loc: (f32, f32)` (Taffy location), `size: (f32, f32)`, `ink: LRect` (what it paints itself,
  relative, logical) and `sub: LRect` (it and its descendants, relative, logical; a scroll area's is
  its own box and ink).
- `struct Frame { origin: (f32, f32), surface: Option<NodeId>, surface_origin: (f32, f32), clip: Option<Rect>, alpha: f32 }`:
  a node's absolute top-left (logical, window), its surface, that surface's origin, the clip
  (physical, in the surface), the opacity it paints with. `fn frame_of(&self, id) -> Option<Frame>`
  walks the ancestors (O(depth)).
- `fn emit(&self, id, frame: &Frame, scissor: Rect, out: &mut Vec<Instance>, thumbs: &mut Vec<Instance>)`
  makes the node's instances (decor, spinner, glyphs, scrollbar thumbs) with alpha and clip applied.
- `fn own_extent(&self, id, frame: &Frame) -> Rect`: exactly the pixels `emit` can touch.
- `batches_for` walks from the root (or the layer root) and skips a subtree whose `sub`, placed, does
  not meet the scissor and clip, a hidden one, a transparent one, and other surfaces' layer roots.
- `fn hits(&self, x, y) -> Vec<(NodeId, LRect)>`: every shown node reaching the point, topmost first,
  with its absolute box; `hit`, `scroll_areas_at` and `bar_at` use it. Scroll areas pass the point to
  their children only inside their viewport; layers only inside their visible rect.
- Public `bounds(id)`, `extent(id)`, `find_text`, `layers()` keep their meaning.

- [x] **Step 1:** Write the failing tests in `src/ui.rs` tests: `scrolling_places_nothing` (a scroll
  step leaves a placement counter at 0 and damages exactly the viewport),
  `painting_skips_what_is_outside_the_damage` (a visit counter for a one-row damage in a 1,000-row
  list stays under 50), `hit_testing_skips_what_is_away_from_the_pointer` (same bound),
  `a_layer_in_a_scroll_area_follows_the_scroll`, `nested_areas_clip_by_both_viewports`.
- [x] **Step 2:** Implement; run `cargo test`: the existing 137 tests and the new ones pass.
  Where an existing test asserted exact damage around a moved subtree, it may allow the one-pixel
  margin of the global constraint, no more.

### Task 3: Placement only where something moved

**Files:** Modify `src/ui.rs`.

**Interfaces:**
- Node gains `dirty: bool` (it or a descendant changed since the last pass), set up the ancestor
  chain by `layout_changed`, `set_offset`, `set_opacity`, `set_children`, `remove`, `set_layer`.
- `place` descends into a child only if it is dirty, its size or inset changed, or it was never placed;
  a child that only moved has its old and new `sub` damaged and is not descended into.
- After the children, `sub` is recomputed; paint setters that change `ink` refresh `sub` up the chain.

- [x] **Step 1:** In `#[cfg(test)]`, after every `layout()`, a full walk asserts every node's `loc`,
  `size` and inset equal Taffy's and its text is broken at its content width (catches a skipped node).
- [x] **Step 2:** Failing tests: `streaming_into_the_last_row_places_only_its_path` (placement counter
  ≤ depth + 2 for a text change in row 999 of 1,000), `an_inserted_row_moves_the_rows_after_it_without_visiting_their_children`,
  `a_resize_rewraps_text_no_node_marked`.
- [x] **Step 3:** Implement; `cargo test` and `cargo clippy --all-targets --release` clean.

### Task 4: Measure and record

- [x] **Step 1:** `cargo run --release --example heavy -- --bench`: the table after, next to the
  baseline, in the README; the "Walks over every node" item updated (what is left: Taffy's own pass
  over a long column, if the numbers show it).
- [x] **Step 2:** Windowed: `examples/heavy --stream` in headless KWin, `tools/sample.py` CPU and
  wake-ups before/after are not comparable (no baseline binary), so record after only; check the
  screenshot looks the same as before the change (taken in Task 1).
- [x] **Step 3:** Mutation checks: break the dirty-chain marking, the `sub` cull, the scroll clip in
  hit-testing; each must fail a test.
