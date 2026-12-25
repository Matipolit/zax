## Inputs
target: zax's CPU side: the tree (`src/ui.rs`), keyed lists (`src/widgets.rs`), text (`src/text.rs`), the run loop
workload: `examples/heavy.rs`: a Kapelle-sized thread, 1,350 rows in a `for_each` over a `Signal<Vec<Row>>`, in a
  scroll area; the last row streams a word at a time (`rows.update`), rows change in the middle, rows are appended
primary metric: CPU time per update (input → effects → layout → what is drawn), p50, on an E-core
  (`taskset -c 9`, where bursty background work lands); check: CPU % and wake-ups in a window streaming at 30 Hz
out of bounds: new heavy dependencies; changes to what is drawn (pixels must stay identical)
budget: until each remaining stage is < 5% of an update or within 2× of its napkin bound

## Baseline (2026-12-17, after the subtree-culling pass)
command: `cargo build --release --example heavy && taskset -c 9 target/release/examples/heavy --bench` (and `-c 2` for a P-core)
machine: i7-1365U (2 P-cores 5.2 GHz, 8 E-cores 3.9 GHz), 32 GB, Linux 7.0, rustc release, powersave governor
noise band: ±5% p50 between runs

| stage (E-core) | p50 ms | P-core p50 ms |
|---|---|---|
| stream a word, end out of view | 1.912 | 0.985 |
| change a row in the middle | 1.641 | 0.822 |
| stream a word, end in view | 2.488 | 1.342 |
| append a row | 2.542 | 1.397 |
| scroll 3 px | 0.094 | 0.063 |
| pointer move | 0.028 | 0.020 |
| build 1,350 rows | 242.8 | 160.9 |

window, `--stream` (30 words/s, end out of view), headless KWin: 14.9% CPU, 46 wake-ups/s; still: 12 wake-ups/s

## Data inventory (hot path)
Node: 8,649 in the thread, 280 B each (2.4 MB: more than an E-core cluster's 2 MB L2); TextNode 632 B, boxed
Row (the app's data): 1,350, ~200 B of text each, cloned whole by `for_each` on every update
Taffy: one node per zax node; the thread's column has 1,350 children, all laid out by flex on any change in one
Instance: 80 B; ~1,500 per full frame of the thread (120 KB)

## Napkin math
A streamed word changes one row: one paragraph reshaped (~2,000 chars: ~100 µs), one row laid out (a handful of
nodes: < 10 µs), the list's positions after it (none for the last row), ~25 instances. Expected ≈ 0.15 ms on a
P-core. Actual 0.985 ms: 6.5× over, nearly all of it work proportional to the 1,350 rows.

## Hotspots (ranked, P-core, stream a word out of view, ~1.07 ms)
1. Taffy, ~540 µs: flex over the 1,350-row column on any row's change (shaping the paragraph is ~150 µs of it)
2. `set_children`, ~245 µs: O(n²) `contains` over old children; Taffy's child list rebuilt; the column dirtied
3. `for_each` diff, ~125 µs: two HashMaps rebuilt (SipHash), 1,350 `Signal::set` with a deep compare
4. placement, ~90 µs: `place_child` over all 1,350 rows of the column (Node is 280 B: a cache line or more each)
5. `for_each` clone, ~70 µs: `list.get()` deep-clones 1,350 rows

## Changes
E-core p50 unless said; "stream" is the realistic stream from change 9 on (paragraphs of 60 words).

### 1. `for_each`: no clone, and nothing but changed items told when the keys stay  [KEPT]
hypothesis: an update clones 1,350 rows, rebuilds two HashMaps and calls `set_children` though only one row changed
predicted: −0.4 ms (clone + diff + set_children ≈ 440 µs P-core)
result: stream out of view 1.912 → 1.210 ms; change in the middle 1.641 → 0.914
why: the common case (same keys, same order) now compares in place and skips the tree entirely
tests: pass

### 2. `set_children` in linear time  [KEPT]
hypothesis: `children.contains` per old child is O(n²): 1.8 M comparisons for 1,350 rows
result: append a row 2.338 → 1.841 ms (the only step that still called it)
files: src/ui.rs (an epoch mark per node instead of a search)

### 3. Lists: each row laid out by Taffy on its own  [KEPT]
hypothesis: Taffy's flex pass over 1,350 children on any row's change is the largest cost (~540 µs P-core)
predicted: Taffy down to one row's layout plus the window's few nodes: −0.4 ms or more
result: stream out of view 1.158 → 0.405; change in the middle 0.907 → 0.155; append 1.841 → 0.446;
  stream in view 1.750 → 1.037. Instance counts unchanged; `examples/list` screenshot pixel-identical
why: a list is a leaf to Taffy measured as its stack; each child is the root of a one-child block wrapper
  laid out at the list's width; the list stacks them and its placement looks only at rows it touched
files: src/ui/lists.rs (new), src/ui.rs, src/widgets.rs

### 4. Content growth repaints the scrollbar, not the viewport  [KEPT]
result: append a row damaged 1,027,144 px → 1,169 px
why: only the offset changing moves what a scroll area shows

### 5. Text damage from the first changed glyph  [KEPT]
hypothesis: a streamed word repaints its whole paragraph (~275 k px)
result: a word damages ~72×18 px (≈1,300 px): ~200× less for the GPU and for KWin
why: the glyphs on screen are kept until the next pass and compared with the new ones
files: src/ui.rs (`TextNode::painted`, `damage_text_change`)

### 6. Bisection over a list's rows for painting and the pointer  [KEPT]
hypothesis: painting tests all 1,350 rows of the list against the damage (~100 µs for 12 visits)
result: scroll 3 px 0.092 → 0.041; pointer move 0.030 → 0.001
why: rows are stacked, so those under a strip are found in O(log n); a per-list `overflow` covers rows
  painting past their box (offsets, ink)

### 7. Measures remembered per width  [KEPT]
hypothesis: Taffy measures a text 6 times a pass at 3 widths, re-breaking its lines each time (~100 µs
  for a 3,000-char paragraph; breaking at width 0 alone ~33 µs)
result, with 8: stream out of view 0.441 → 0.348; in view 0.904 → 0.677; build 278 → 233 ms
files: src/text.rs (`TextBlock::measured`, `size_at`)

### 8. FxHash for the glyph cache  [KEPT, with 7]
why: one lookup per glyph of every text laid out; SipHash's flood resistance buys nothing here

### 9. A realistic stream (harness)
Kapelle starts a new block at a paragraph break: the stream now starts a new row every 60 words.
stream: 0.677 → 0.196 (the same code; the old stage was a 3,000-char paragraph, kept as its own stage)

### 10. `Rows` and `for_rows`  [KEPT]
hypothesis: `for_each` still compares all 1,350 rows (~70–300 µs) to find the one that changed
result: stream 0.196 → 0.095; change in the middle 0.157 → 0.063; append 0.344 → 0.243
why: each row is a signal of its own; a change reruns that row's effects; the list effect runs only on
  inserts and removes
files: src/widgets.rs, src/reactive.rs (`Signal: Hash`)

### 11. Splices and restacking from the first change  [KEPT]
hypothesis: an append rebuilds a 1,350-entry HashMap, walks all children in `set_children`, and scans and
  restacks every row
result: append 0.243 → 0.136
why: `for_rows` matches the unchanged prefix and suffix and splices the middle; lists record their dirty
  rows and restack from the first row whose height or place changed
bug found on the way: removing a node takes it out of its parent; `for_rows` removed before splicing and
  so detached the row after the removed one (a test caught it)

### 12. A resize lays rows out once, at the new width  [KEPT]
result: a narrower window laid every row out twice (old width, then new); now once

### 13. Spinners stop when scrolled out of view  [KEPT]
result: the thread, still: 12 → 0 wake-ups/s, 0.12 → 0% CPU
why: a node's `shown_signal` now also means in view (within its scroll areas, the window, not fully
  transparent), looked at after layout and scrolling, for watched nodes only; `Driver::update` flushes
  again when layout changed what effects read

### 14. Glyph quads only for text in view  [KEPT] (asked for after the summary below)
hypothesis: opening the thread makes glyph quads for every paragraph (~300 k quads, ~24 MB) though ~20 show
result: open the thread, P-core 130 → 106 ms, E-core 238 → 177–205 ms (two runs); resident 74.5 → 56.5 MB;
  stream a word 0.095 → 0.073 (text below the view gets none); screenshots identical
why: a text gets quads when placed where it shows, or by a pass after layout over what is in view (asked for
  by scrolls, fades, shows and moves); until then its damage and culling use its layout box plus an em
bugs found on the way: an offset on a list's row never moved it (the list looked only at rows it laid out;
  the test-only full check caught it); half an em of margin didn't hold five stacked accents, so it is an em
limit: marks stacked more than an em past their line can show a scroll step late at a view's edge
files: src/ui.rs (`text_ink`, `rasterize_if_in_view`, `rasterize_visible`)

### 15. Following the end  [KEPT] (a feature Kapelle needs; measured for what it costs)
`.follow_end()`: opens at the end, stays there as content grows while it rests there.
window, following 30 words/s: 6.5–6.9% CPU, 148–159 wake-ups/s, 0.71% GPU; KWin 6.0–6.4%. Frame log over
8 s: 332 frames; the 9 line wraps (each scrolls the view a line) are 98.6% of the pixels drawn: each is a
full-viewport repaint, drawn into all 4 swapchain images
bug found on the way: following only acted on a scroller at rest; a spring back (content briefly shorter)
let content grow under it, landed on the old end and unpinned it: the stream went on below the view. Only
in a window (real frame timing); found from a frame log that stopped growing. Following now acts unless the
user is moving the view

### 16. Rows laid out only near the view  [KEPT]
hypothesis: opening lays out and shapes all 1,350 rows though ~20 show
result: open the thread (at its end), P-core 106 → 36–38 ms, E-core ~190 → 65–70 ms; resident 56 → 32 MB;
  changes to rows out of view cost ~1 µs until they come near
why: in a scroll area a list lays out rows within a viewport of what shows; others are stacked at the
  average height; when rows above the view change height the scroll offset moves by as much (anchoring,
  through flings and glides: `Scroller::shift`); placement compares places on screen, so the anchored rows
  repaint nothing
bugs found on the way: rows a list touched twice were placed twice and the second visit, comparing against
  the old frame, repainted a row where it no longer was (older than this change: it cost extra damage
  before); `remove` of a list's row didn't restack the rows after it; a scroll that laid out rows never
  marked the list's path, so placement didn't reach it
cost: the scrollbar is an estimate until the rows have been seen; an offset doesn't bring a far row near

### 17. Styled text costs plain text nothing  [CHECK] (components step 1)
hypothesis: text now carries a style and spans, a brush that knows its span, and decorations made with
  its glyphs; plain text should pay none of it
result: A/B against the commit before, interleaved, 3 runs each, E-core (core 9): open the thread 53–56
  vs 54–61 ms, stream a word following the end 0.088–0.090 vs 0.088–0.094 ms, append a row 0.049 vs
  0.045–0.049 ms: no change beyond noise
why: plain text pushes no ranged styles, has no decorations or links, and its glyph key grew by two
  integers (the variation coordinates' hash and the synthesis flags, which bold in a variable font needs)

### Reverted / not done
- Taffy block layout for the long column instead of flex: −18% of Taffy's time. Lists made it moot.
- Grouping rows into nested columns of 32: Taffy 0.4 → 0.12 ms. Lists do better without changing the tree.

## Final
cumulative (E-core p50): a word into one growing paragraph 1.912 (to 1,300 chars) → 0.30 ms (to 3,000
  chars: ≥6×), and 0.095 ms with Kapelle's paragraph breaks; change a row 1.641 → 0.055 (30×);
  append a row 2.542 → 0.131 (19×); scroll 0.094 → 0.047 (2×); pointer move 0.028 → 0.001 (28×)
window, 30 words/s: 14.9% → 2.5% CPU, 46 → 36 wake-ups/s; still: 12 → 0 wake-ups/s
memory: 74 → 56 MB resident after opening the thread (change 14)
remaining hotspots:
- a streamed word is now one row's text work: shaping the paragraph and Taffy for that row (~70% of it)
- opening a thread: 106 ms P-core / ~190 ms E-core, 56 MB: every paragraph shaped and broken, though ~20
  rows show
after 15 and 16: opening 36 ms / 32 MB; a streamed word followed at the end 0.047 ms (P-core)
top 3 next steps (revised):
1. scroll by moving kept pixels in one retained image (`README`: following a stream, 98.6% of zax's pixels
   are line-wrap repaints drawn 4 times); payoff: most of 0.71% GPU while streaming, and fling scrolling;
   cost: a retained image, copies into the swapchain, moves in the damage model
2. the per-frame cost of recording, submitting and presenting (following: 6.5% CPU against 2.5% with no
   frames)
3. reshaping only what changed in a growing paragraph
earlier list:
1. lay out only the rows near the view (estimated heights, the view held still as they are corrected):
   opening and memory down to the rows in view (~10× on both); cost: a day, and it changes the scrollbar
   (an estimate) — a design decision
2. follow the end while streaming, and scroll by shifting kept pixels: a line's wrap then repaints a strip,
   not the viewport (GPU and KWin); cost: medium (the damage history must learn moves)
3. (done: change 14)

## 18. Typing into the editor (2026-12-17, step 2)

workload: `typing_cost` (`taskset -c 9 cargo test --release --lib typing_cost -- --ignored --nocapture`):
  a multi-line editor styled by a Markdown hook, 200 keys at the end and at the start of a draft of
  2 KB and 20 KB, each key timed through the key, the layout pass and the frame's paint list
found: an edit's value came back through `set_text`, which took any styled text for a changed one:
  every key shaped the whole draft three times (19 ms of shaping a key at 20 KB)
change: an editing node changes only when its text does; a text set from outside is styled before
  its one shape (test: `a_typed_key_shapes_the_text_once`)
result (E-core p50): 2 KB 2.20 → 0.98 ms at the end, 2.39 → 1.09 ms at the start; 20 KB 22.3 →
  9.4 ms and 23.1 → 10.0 ms. What is left is one shape of the whole draft (about 6 ms at 20 KB) and
  its line breaks and glyph quads (about 2 ms).
next: a layout per paragraph would make a key cost its paragraph, whatever the draft's size
idle (headless KWin, `tools/sample.py` 10 s): the gallery's keyboard section with the menu open,
  0 wake-ups, 0% CPU; with the field focused, the caret's blink: 6.1 wake-ups/s, 0.1% CPU

## 19. A layout per paragraph; input drawn at once (2026-12-17, step 2)

change: a text is its paragraphs, each shaped, broken, rasterized, painted and damaged on its own;
  a new text keeps the paragraphs before and after what changed (`TextSystem::reshape`), painting
  goes only through the paragraphs in the damage
typing (`typing_cost`, E-core p50): 2 KB 0.98 → 0.078 ms a key at the end (1.09 → 0.13 at the
  start); 20 KB 9.4 → 0.24 ms (10.0 → 0.30)
the chat scene (`heavy --bench`, interleaved against the commit before): opening, streaming,
  appending and scrolling unchanged (scroll 3 px 0.050–0.052 both, once painting stopped allocating
  a list of the paragraphs in view)
change: a key, a click or a paste is drawn and committed at once, even with a frame callback
  pending; timers and animations still wait for it
latency (headless KWin at 60 Hz, `tools/latency.sh`: keys through KWin's fake input, from the key
  event's time to the frame's presentation): zax's part, key to commit, 0.4–1.6 ms; keys 30 ms apart,
  median 11.9 ms to the screen (11.6 waiting for callbacks: the same, the callback has come);
  keys 8 ms apart, median 14–19 ms against 38–39 ms waiting for callbacks
idle: unchanged, 0 wake-ups still with a menu open; a focused field's blink 5.7 wake-ups/s


## 20. Build time (2026-12-18, step 2)

measured: each build into a fresh target dir (`cargo build --release --example gallery`, `cargo
  test --no-run`), clean and after an edit to one function body in `ui/editing.rs`, on AC
found: an edit rebuilt the release gallery in 20.7 s, 12.3 of them the 344-line example: its LLVM
  IR was 574k lines, 80% of it zax's own generics instantiated in it. `Styled<V>::build` held the
  whole modifier match, nine closures each making an effect, so all of it was compiled for each of
  79 `Styled<...>` types (711 copies of `bind`, `effect`, `rt`, `try_with`); the event loop
  (`run`), `Driver::new` and the reactive runtime's bodies were generic over their closures too
change: those generics only erase their argument and call one non-generic body (same code, run
  once more through a call); Taffy without grid, floats, calc, balanced wrapping and content sizes
  (grid alone was 100k lines of the library's 558k, and content sizes were computed every pass
  and never read); ash without its `Debug` for every Vulkan type; the SPIR-V kept in the
  repository (byte-identical to what release builds embedded) so a build compiles no naga
  (`--features shaders` compiles it after a WGSL change); dev builds: line tables only for
  dependencies, split debug info
result: release gallery after an edit 20.7 → 7.0 s (the example 12.3 → 0.7 s; its IR 574k → 36k
  lines); clean 57.6 → 42.8 s. `cargo test` after an edit 2.9 → 1.5 s; clean 40.6 → 26.0 s.
  `cargo build` after an edit 0.9 → 0.7 s; clean 30.1 → 21.9 s. The gallery binary 9.27 → 6.81 MB
runtime (`heavy --bench`, interleaved, 6 rounds against the commit before): scroll, streaming and
  appending the same (scroll 3 px median of medians 0.0355 ms both); opening 35–55 → 34–37 ms;
  resident memory 32.8 → 28.8 MB
left: the clean build's critical path is the font crates (read-fonts, skrifa, harfrust, swash),
  then the library (about 5–8 s, its IR flat now); `wayland-protocols-plasma`, a dev-dependency
  only `poke` uses, is 5 s of CPU off that path

## 21. The basic components (2026-12-18, step 3)

idle (headless KWin, `tools/sample.py` 10 s, the gallery left still): the first half of the
  components (buttons, icon buttons, chips, badges, separators, toggles, segmented, select, menu)
  0 wake-ups, 0% CPU; the second half 48.6 wake-ups/s, 0.5% CPU, all of it the running state mark's
  spinner (12 frames/s, its 16 × 16 px) and the active `42 s` elapsed time (1 frame/s, its changed
  figures, 15 × 11 px): 123 frames in 9 s by `ZAX_STATS=1`, nothing else drawn
found: a text's colour change dropped its shaping: an eased label colour (a segmented choice's)
  shaped and laid out its text every frame (25 layout passes in one slide); now the glyph quads
  are made again in the new colour and the shaping kept (`a_new_text_colour_recolours_its_glyphs_
  without_shaping_again`)
found: a scroll area whose content shrank under its offset started a spring back to the edge but
  never ticked it: it stayed past its content (`content_that_shrinks_under_the_offset_springs_back_
  to_the_edge`)
timings: not taken this round (the machine was shared); costs were checked by counts

## 22. The universal blocks (2026-12-18, step 4)

idle (headless KWin, `tools/sample.py` 10 s, the gallery's Markdown part and its code, panels
  and disclosures part, left still): 0 wake-ups, 0% CPU both
streaming Markdown (`streaming_into_the_last_paragraph_shapes_it_alone`): a new source of the same
  shape sets the texts and builds nothing: one paragraph shaped, no node made
nodes: one text per paragraph or list item (`markdown_draws_a_text_per_paragraph_and_item`: 7 texts
  for 5 blocks' texts and 2 bullets); a code block is one text layout
timings: not taken (the machine was shared); counts only

## 23. General chat parts (2026-12-18, step 5)

idle (headless KWin, `tools/sample.py` 10 s, left still): the chat parts (a pick list, messages in
  a selection group, a composer with suggestions) 0 wake-ups, 0% CPU; the whole gallery the same
streaming a list (`a_new_list_item_builds_only_that_item`): a new item shapes 2 texts (the item
  and its bullet) and builds that item's nodes alone; before, the list was built again whole
selecting across texts: a drag draws only the members whose part changed; members far from the
  view (not laid out) are selected and copied from their text, nothing laid out for them
  (`ctrl_a_in_a_long_list_copies_the_rows_far_from_the_view_too`: 500 rows)
scrolling while selecting: frames only while the area can still move; held past an area at its
  end, none (`a_selection_held_past_an_area_that_cant_move_wants_no_frames`)
found: a horizontal scroll area fitted its content to its own width: code with spaces wrapped
  instead of scrolling (`a_long_line_with_spaces_scrolls_sideways_too`)
timings: not taken (the machine was shared); counts only

## 24. What Kapelle's window found (2026-12-20)
measured in Kapelle (`zwin::bench`, its PERF_LEDGER.md "The window drawn with zax"): a thread of
  5,000 items (4,295 rows), a sidebar of 180 threads, E-core p50
reactive: disposing N siblings one by one scanned their parent's children (O(N²)), and dropping
  an effect scanned the subscribers of each signal it read; both are counted and dropped lazily
  once half are stale. Switching threads 100.5 → 80.0 ms
lists: `for_rows` makes a row's view when it first comes near the view (a placeholder, stacked at
  the estimate, until then); a few rows inserted near the view are made at once; Ctrl+A in a
  group makes the rest first (`ctrl_a_in_a_long_list_copies_the_rows_far_from_the_view_too` still
  passes). Opening 110.2 → 17.7 ms, switching 80.0 → 11.1 ms, 59,607 → 5,255 nodes, 230 → 102 MB
`Rows::move_row`: a row moved keeps its view (Kapelle's sidebar moved a thread to the top by
  setting every row it passed: 3.21 → 0.37 ms)
fonts: loaded on a thread at `run`'s start (first frame 76.7 → 61.1 ms, median, headless KWin);
  fallback fonts for symbols and emoji found on a thread once the window shows (a streaming
  reply's first word waited 94 ms on `FcFontSort`, now 2.6 ms at worst)
`ZAX_STATS`: how long each step of starting took (window, GPU, views, first frame)

## 25. A long text is changed in place (2026-12-22)
workload: one key in a plain multi-line editor of source lines, in a scroll area (key, layout pass,
  paint list); `taskset -c 9 cargo test --release --lib long_text_cost -- --ignored --nocapture`
  is the same kind of thing kept in the tests
found: a key's cost grew with the text: 1.3 ms at 5,000 lines, 7.2 at 20,000, 60 at 100,000. At
  100,000: `reshape` 36 ms (every `Para` moved into a new Vec twice, a `Wanted` and a `Ghost` made
  for each), damage 8.8 ms (two hash tables of every paragraph), sizes, line breaks and quads
  2.5-4 ms each (a visit to every `Para`). Copying the text itself was about 1% of it
change: `TextBlock` keeps its paragraphs boxed and splices in those that changed; starts, tops,
  sizes per width and inks are flat arrays beside them; an edit says where it is, any other new
  text is compared by bytes, and spans as a list, before any paragraph is looked at; ghosts are
  made, and damage and painting look, only within the band that shows
result (P-core p50, two runs each, interleaved, before → after):
  | lines | a character | Enter | scroll 3 px |
  |---|---|---|---|
  | 1,000 | 0.24 → 0.05 | 0.37 → 0.04 | 0.03 → 0.02 |
  | 5,000 | 1.27 → 0.09 | 2.15 → 0.10 | 0.06 → 0.02 |
  | 20,000 | 7.25 → 0.25 | 11.4 → 0.27 | 0.18 → 0.02 |
  | 100,000 | 60.5 → 1.26 | 66.4 → 1.59 | 1.82 → 0.02 |
  styled drafts (`typing_cost`, E-core p50): 20 KB 0.27 → 0.16 ms at the end, 0.34 → 0.22 at the
  start; 2 KB 0.095 → 0.079, 0.157 → 0.138. The chat scene (`heavy --bench`): unchanged
checked: `a_text_changed_in_place_is_as_one_shaped_anew` (random edits and spans against a shape
  from nothing), `whatever_an_edit_of_a_long_text_changes_on_screen_is_damaged` (every quad that
  changed is in the damage); the damage tests pass on the code before as well
left: opening shapes and rasterizes every line (100,000: 1.7 s, 880 MB), and a new width breaks
  them all; both need lines laid out only near the view. A styling hook still gets the whole text
  on each key

## 26. A view's type is erased at its first modifier (2026-12-25)

measured: Kapelle's window, the app with the most views: its crate's LLVM IR before optimising
  (`--emit=llvm-ir -C no-prepopulate-passes`), the last step of its release build (fat LTO), old
  and new at once, a P-core each; its window's bench (`zwin::bench`) interleaved
found: after §20 each modifier was still a type around the view's (`Styled<Styled<Stack<…>>>`):
  806 copies of `Styled::build`, 264 of `Switch::build` and 233 of `Stack::build`, 131k of the
  crate's 1.91M lines
change: `Styled` holds the view boxed, once, and a list of its modifiers; `switch` erases its key
  and view, its work compiled once per type of key. Breaking: `Styled` and `Switch` take no type
  arguments, and `ViewExt`'s methods want a view that borrows nothing (`'static`)
result: 1.91 → 1.72M lines; the last step 154.9 → 147.8 s; the program 23.69 → 23.20 MB
runtime: the window's bench −0.5% on an E-core (95%: −0.6 to +0.1), −0.1% on a P-core (−0.7 to
  +0.5), 0.6% less memory; `heavy --bench` the same; pictures of the gallery, the demo and the
  list the same to the pixel
left: `Signal::with` and `update`, copied per closure: their shared part is a call already, and
  erasing the rest would put a call through a pointer into every read
