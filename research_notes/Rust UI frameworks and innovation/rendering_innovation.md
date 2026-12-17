# Rendering architecture and systems-level innovation opportunities for Rust UI toolkits (as of 2026-12-17)

Scope note: this file leaves out the Wayland protocol inventory and the wgpu damage/partial-present APIs, which other researchers cover. The research used about 17 web searches and fetches. Claims marked "(third-party)" or "(unverified)" come from secondary or self-interested sources. Older material is dated inline.

## 1. 2D GPU rendering: state of the art, and who supports incremental, tiled or retained rendering

### Takeaway
By late 2026 the Rust 2D rendering field has three Vello renderers:
- **Vello classic**: the compute-shader renderer, now described as experimental.
- **Vello CPU**: a CPU renderer.
- **vello_gpu**: renamed from "Vello Hybrid" in September 2026. The CPU builds sparse strips and the GPU rasterizes and composites them.

There are also abstraction layers over the renderers (AnyRender and `imaging`). None of the Rust renderers found here offers retained render layers, tile caching or damage-aware partial re-rasterization as a first-class feature. Caching is limited to glyphs. Incremental rendering is therefore left to the toolkit and the compositor, and that gap is open.

### Cited Findings
**Vello and sparse strips**
- Vello Hybrid has been renamed **vello_gpu**. The commit "vello_gpu: Rename remaining 'hybrid' occurrences (#1918)" landed in September 2026, and vello_gpu v0.5.0 is on crates.io. The CPU processes paths, tiles and schedules sparse strips, and the GPU rasterizes strips and composites. It "does not match the compute-centric vello renderer's raw performance on dynamic and vector-heavy workloads, but … provides excellent performance on workloads such as images, gradients, and filters." It is still described as slightly less mature than Vello CPU. — [crates.io vello_gpu](https://crates.io/crates/vello_gpu); [Vello releases](https://github.com/linebender/vello/releases)
- Sparse-strips releases v0.0.8 through v0.2.0 followed Q1 2026. v0.0.8 added bicubic image sampling and "a front-to-back opaque pass with depth testing to reduce overdraw." PR #1916/#1786 added a `push_clip_rect` integer fast path that skips generic strip generation. — [Vello releases](https://github.com/linebender/vello/releases); [PR #1786](https://github.com/linebender/vello/pull/1786)
- vello_hybrid 0.0.5 (2026-01-08) added non-isolated clipping (`push_clip_path`/`pop_clip_path`). 0.0.6 (2026-01-15) moved to Peniko 0.6. — [vello_hybrid CHANGELOG](https://skia.googlesource.com/external/github.com/linebender/vello/+/ead95f06f4a73cd877e952f5284ab1cff7a2f71d/sparse_strips/vello_hybrid/CHANGELOG.md)
- Issue #1857 (August 2026) asks for non-stateful rendering into a Scene, because the stateful API is cumbersome for library authors. — [vello#1857](https://github.com/linebender/vello/issues/1857)
- Q1 2026 roundup (Raph Levien, 2026-04-19):
  - Hybrid optimizations: fast paths that bypass full coarse rasterization, special-cased rectangles, fixes for heavy gradient use, skipping unneeded work in layer operations, opaque full-tile images, optimized src-over layer blending, and better analytic antialiasing.
  - Hybrid is "roughly beta quality."
  - The planned unified "Vello API" over CPU and Hybrid "ran into more complexity than expected." Two abstractions fill the gap instead: **AnyRender** (part of Blitz, ergonomics-focused, close to canvas) and **imaging** (forest-rs, performance-focused).
  - — [Linebender in 2026 Q1](https://linebender.org/blog/tmil-25/)
- Masonry switched from hardcoded Vello classic to the `imaging` abstraction (xilem#1696), so it can run on Vello CPU without a GPU. — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)
- Vello CPU benchmarks (July 2025, older): "Blend2D is still the clear winner … vello-cpu takes second place in many of the benchmarks, often beating … Skia and Cairo." — [Linebender in July 2025](https://linebender.org/blog/tmil-19/)

**Head-to-head benchmarks (third-party)**
- The Rasterizer project ran a benchmark on Apple Metal. Its author is not neutral, since Rasterizer is their own renderer. Over 20 test files, Vello took 2.2×, Skia Graphite 2.4× and Skia Ganesh 5.0× as long as Rasterizer (geometric mean). Examples:
  - Paris-30K (50,791 draws): Vello 28.09, Graphite 34.58, Ganesh 66.08, Rasterizer 4.94.
  - Scenes under about 1,000 draws: everything finishes under 2 ms, and Graphite is fastest on 5 of 6.
  - So Vello beats Graphite on heavy scenes, and Graphite wins on light, UI-like scenes. — [mindbrix/Rasterizer](https://github.com/mindbrix/Rasterizer)
- FerroUI measured UI workloads on Metal against Skia Graphite. Vello was faster on pointer frames and the effects pages, "but not on scrolling, the text page or the tour." — [FerroUI PR #264](https://github.com/wieslawsoltes/FerroUI/pull/264)

**Rive, Skia and GPUI**
- Rive renderer: no public benchmarks were found. A Rive engineer (HN, March 2024, older) said it takes "an animation-first approach to all path rendering, including text." A comparison table describes it as PLS (pixel local storage) / overdraw-optimized raster, Graphite as "batched command buffers + precompiled PSOs," and Vello as "parallel prefix-sum / GPU compute." — [HN thread](https://news.ycombinator.com/item?id=39768448); [DevCentr rendering engines](https://docs.devcentr.org/general-knowledge/explanation/architecture/graphics-rendering-engines/)
- In 2024 (older), Skia had experimental, off-by-default support for Vello as a backend. — [Vello README](https://github.com/linebender/vello)
- GPUI's renderer "lacks full gradient support, blending, filters" expected of "a renderer in the same class as Vello or Skia" (Raph Levien, 2026-11-21). — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/)

**Idle CPU, power and redraw behaviour**
- egui:
  - Issue #5092: 100% CPU when redrawing after the wgpu 0.20 update. — [egui#5092](https://github.com/emilk/egui/issues/5092)
  - 2022 discussion (older): 1–2% idle CPU in reactive mode and a constant 3% in continuous mode. The demo app uses continuous mode by default. — [egui discussion #1261](https://github.com/emilk/egui/discussions/1261)
- iced: 0.14 made reactive rendering the default. Before that, a mouse move or keypress redrew the whole window. Reported CPU savings of "60–80%" for static UIs are anecdotal. — [byteiota on iced 0.14](https://byteiota.com/iced-0-14-rust-gui-gets-reactive-rendering-time-travel/)
- An audit in a fork found that in multi-window iced, every window still redraws on every message, including cursor moves. It references upstream issues #3320, #3331, #2616, #3496, #3156 and #2659. — [alplabai/iced#46](https://github.com/alplabai/iced/issues/46)
- A real app bug: repeated `request_repaint()` with `vsync: false` on Wayland produced an unthrottled loop at thousands of FPS, using 90–100% of a core while idle. The fix added a test that idle repaint delay stays above 100 ms. — [zapfast PR #33](https://github.com/crmne/zapfast/pull/33)
- Same music player built in egui 0.36.2 and iced 0.14.0 (October 2026, Windows 11):
  - Idle: both under 1% CPU.
  - Playback: egui about 8% CPU, iced 1.9%.
  - Memory: egui 72 MB, iced 143 MB. — [Michael Blaess: egui or iced?](https://www.michaelblaess.de/en/blog/egui-vs-iced/)

### Inferences
- **Open gap: a renderer with retained layers.** All current Vello variants take a full Scene and re-rasterize it. The only cache reported is a "first cut" of glyph caching. A Vello-class renderer with tiles or retained layers would combine vector quality with power-efficient partial updates. Examples: cache sparse-strip output per layer, keep per-tile coverage, or invalidate only the strips that intersect a damage rect. No toolkit has this today.
- **Workload fit.** Vello's strength on heavy vector scenes doesn't help typical UIs much. Graphite wins small scenes, and Vello loses on scrolling and text. A toolkit that optimizes for UI-shaped workloads would play to vello_gpu's strengths (rectangles, images, opaque full tiles, depth-tested front-to-back passes). Typical UI-shaped work means: few paths, many rectangles, glyph quads, cached text, and scrolling by composited offset rather than re-raster.
- **Power use.** Energy problems in Rust UIs mostly come from scheduling defaults, not renderers: continuous mode, repaint loops, and redraw-every-window. Making "zero work when nothing changed" a structural guarantee, enforced by tests and benchmarks, would set a toolkit apart.

### Gaps
- No primary 2026 sources were found for these, so they were not verified this session:
  - Makepad's shader-based renderer
  - femtovg's status
  - Forma, a Google compute renderer believed to be archived
  - Pathfinder, believed unmaintained since about 2020–2021
  - Skia Graphite's own invalidation and caching model
  - Rive renderer internals
- No measured energy benchmarks were found: no joules or battery-drain studies, idle or active, comparing Rust UI toolkits. Only CPU percentages exist.
- Whether vello_gpu or Vello classic has any layer-caching or partial-render API on the roadmap could not be confirmed.

## 2. Incremental and fine-grained invalidation: retained layer trees elsewhere, and reactivity driving damage

### Takeaway
Mature engines split work into paint invalidation, raster invalidation of tiles, and damage, meaning the difference between composited frames. Chrome's cc does this explicitly. WebRender does it with interned primitives and picture-cache tiles. Flutter's Impeller dropped Skia's raster cache entirely, so RepaintBoundary no longer caches pixels under Impeller. Small and hobby projects already connect signals to dirty rects, but no production Rust GUI toolkit was found that carries a reactive dependency graph all the way through layout, paint, tile raster and compositor damage. That is the most concrete novel direction.

### Cited Findings
**Chrome (cc)**
- "Damage is another word for 'draw invalidation'." Invalidation damage comes from raster invalidation, where part of a texture changed. Expose damage comes from layers being added, removed or reordered. cc computes damage in the DamageTracker and sends it with the CompositorFrame. Damage enables partial swap, "which saves power," and lets the display compositor see that only an overlay was damaged. — [How cc Works](https://chromium.googlesource.com/chromium/src/+/lkgr/docs/how_cc_works.md)
- Invalidations arrive through `Layer::SetNeedsDisplay(Rect)`, are tracked to minimize raster and allow partial raster of Tiles, and a PictureLayerImpl owns a sparse set of Tiles. "Invalidation is the difference between two frames' worth of content, and damage is the difference between two CompositorFrames." — [cc/README.md](https://chromium.googlesource.com/chromium/src/+/HEAD/cc/README.md)
- RenderingNG: pre-paint computes property trees and invalidates display lists and GPU texture tiles, and raster turns display lists into tiles. — [RenderingNG architecture](https://developer.chrome.com/docs/chromium/renderingng-architecture)
- Older design doc: the compositor tiles layers, rasterizes per tile, and re-rasterizes only invalid areas. — [GPU Accelerated Compositing in Chrome](https://www.chromium.org/developers/design-documents/gpu-accelerated-compositing-in-chrome/)

**WebRender (Firefox)**
- 2018–2020, older. Picture caching across display lists requires knowing "what did not change." Glenn Watson's **interning** of primitives (#3075) made that possible and also de-duplicates data and reduces CPU→GPU transfer. Later work:
  - Removing local-space clips that caused over-invalidation (#33)
  - Multiple dirty rects (#37)
  - Invalidation-debugging tools (#49)
  - Snapping and rounding fixes that caused spurious invalidation (#50) — [WebRender newsletter #33](https://mozillagfx.wordpress.com/2018/12/13/webrender-newsletter-33/); [#37](https://mozillagfx.wordpress.com/2019/01/24/webrender-newsletter-37/); [#49](https://mozillagfx.wordpress.com/2019/12/05/moz-gfx-newsletter-49/); [#50](https://mozillagfx.wordpress.com/2020/01/14/moz-gfx-newsletter-50/)
- Failure modes seen in production:
  - Slightly different float values in display lists caused extra invalidations. — [Bug 1595680](https://bugzilla.mozilla.org/show_bug.cgi?id=1595680)
  - Choosing the wrong scroll root made tiles not scroll with content, so they "constantly invalidate." — [Bug 1694707](https://bugzilla.mozilla.org/show_bug.cgi?id=1694707)
  - Partial invalidation on Android via EGL_KHR_partial_update applies to picture-cache tiles. — [Bug 1575765](https://bugzilla.mozilla.org/show_bug.cgi?id=1575765)

**Flutter (Impeller)**
- Every Impeller surface returns false from `EnableRasterCache()`, for example `gpu_surface_metal_impeller.mm`. RepaintBoundary and `setIsComplexHint()` therefore have no raster-caching effect, and the suggested workaround is to cache a `ui.Image` by hand. — [pretty_qr_code#74](https://github.com/promops/flutter_pretty_qr/issues/74)
- An on-device test found that a RepaintBoundary around static content changed neither raster time nor memory. Impeller's internal RenderTargetCache keeps entries for 4 frames (`keep_alive_frame_count`) and can't be controlled from Dart. — [flutter#178264](https://github.com/flutter/flutter/issues/178264)
- Under Skia (older), only the lowest-level RepaintBoundary, the leaf PictureLayer, triggered the raster cache, and developers asked for explicit control. — [flutter#32662](https://github.com/flutter/flutter/issues/32662); [flutter#51592](https://github.com/flutter/flutter/issues/51592)
- Several 2026 blog posts still claim RepaintBoundary caches rasterization under Impeller. That contradicts the engine evidence above. — e.g. [pavanrangani.com](https://pavanrangani.com/blog/flutter-4-impeller-rendering-performance)

**Android**
- RenderNode's clip-to-bounds enables "quick-rejection of chunks of the tree as well as better partial invalidation support." Apps check `hasDisplayList()` and re-record only when needed. — [RenderNode API](https://developer.android.google.cn/reference/android/graphics/RenderNode)

**Layer trade-offs (Raph Levien, 2026-11-21)**
- Layers avoid re-rendering but cost RAM, and too many layers can slow things down. Toolkits rely on heuristics or hints such as SwiftUI `.drawingGroup()` and Flutter `RepaintBoundary`. "The core of a UI toolkit is an incremental computation engine." — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/)

**Signals connected to damage (prior art found)**
- **tenui-reactive** (Rust TUI) has a "Two-Lane Invalidation Engine." Paint-only changes skip Taffy layout entirely, for "zero-reflow repaints." — [tenui_reactive docs](https://docs.rs/tenui-reactive/latest/tenui_reactive/)
- **AbstractTUI** (Rust) uses SolidJS-style read-time dependency tracking, so updates "mark exactly the affected UI regions damaged" in a layered compositor. — [abstracttui docs](https://docs.rs/abstracttui/latest/abstracttui/)
- **nish** signals design note: it ports alien-signals.
  - Layout properties mark the node and its ancestors up to the nearest fixed-size box as layout-dirty.
  - Paint properties mark only the node's rect as paint-dirty.
  - Flush order: effects, then bindings, then layout of dirty subtrees, then paint of dirty rects, then one `requestRedraw`. — [nish#2418](https://github.com/amritk/nish/issues/2418)
- **gogpu/ui** (Go) uses Angular- and Leptos-style signals plus a RepaintBoundary widget that caches pixels. — [gogpu/ui on DEV](https://dev.to/kolkov/go-gui-in-2026-gogpuui-v010-22-widgets-gpu-rendering-zero-cgo-1enf)
- **Floem** (Lapce) is "built around reactive primitives inspired by leptos_reactive." No damage-rect integration is documented. — [lapce/floem](https://github.com/lapce/floem)
- "A Critique of GPUI" (zortax blog, about 2026-11-09) argues GPUI's `notify` carries only an entity id, so it re-renders every view not behind a cache boundary. Benchmarks for a single label change at 3,000 rows:
  - GPUI: 8.4 ms
  - egui: about 32 ms
  - zgui, the author's own signals framework: 0.69 ms
  - The author discloses a conflict of interest, and the HN reception was skeptical, calling it an "advert for zgui." — [HN discussion](https://news.ycombinator.com/item?id=50420857); [daily.dev summary](https://daily.dev/posts/a-critique-of-gpui-1kaemgmkx)

### Inferences
- **Novel direction A: reactive dependency graph to tiles to compositor damage.** Signals already know exactly which properties changed. Classify each property by the stage it invalidates:
  - transform or opacity: compositor only
  - color: paint only
  - text or size: layout

  Then map dirty nodes to tile-level raster invalidation and to platform damage rects. That gives Chrome-style invalidation/damage separation with exact, rather than heuristic, invalidation. The hobby projects show the two-lane split works. No one has shown it through to GPU tiles and OS-level partial present in a production GUI.
- **Novel direction B: automatic, measured layerization.** Layer decisions are heuristic everywhere (Flutter hints, SwiftUI `.drawingGroup()`, Chrome's layer squashing). A reactive runtime could observe change frequency per subtree and promote or demote layers using real statistics under a memory budget.
- **Engineering lessons from WebRender.** Spurious invalidation from float jitter, local-space clips, scroll-root choice and snapping is the main way these systems fail in practice. Interning primitives and building invalidation-debugging tools in from the start, such as a "why did this tile repaint?" overlay, matter as much as the architecture.
- **Impeller's lesson.** Flutter removed pixel caching for predictability and moved toward cheap, re-render-everything raster. Retained raster caches are not a clear win on modern GPUs. Damage and partial present give power savings, while raster caching mainly saves GPU time on complex static content. A new toolkit should measure both effects.

### Gaps
- No source was found showing that Leptos, Dioxus, Sycamore or Floem compute pixel damage from signal changes. The search found nothing, so this is likely not done, but it is unconfirmed.
- Nical's personal blog post on picture caching was not located, only newsletter mentions.
- SwiftUI and Core Animation internals (CALayer contents caching, `drawingGroup`) and Android HWUI damage accumulation have no primary sources here.
- Xilem/Masonry's current invalidation granularity (paint vs layout flags per widget) was not verified this session.

## 3. Text stack: Parley, cosmic-text, swash, skrifa/fontations, HarfRust, glyph caching; remaining gaps

### Takeaway
The pure-Rust text pipeline is close to complete as of late 2026:
- fontations (read-fonts and skrifa) for parsing and outlines
- HarfRust for shaping; HarfBuzz itself ships it as an experimental shaper
- Parley for layout, now on ICU4X, with Bevy adopting it
- AccessKit text properties

What is still unsolved is GPU glyph caching and atlases (Glifo is "in development"), accessible rich-text editing, and IME and mobile editing fidelity.

### Cited Findings
**HarfRust (shaping)**
- HarfRust began as a RustyBuzz fork that moved from ttf-parser to read-fonts, so skrifa users don't ship two font parsers. — [harfbuzz/harfrust](https://github.com/harfbuzz/harfrust)
- 0.14.0 matches HarfBuzz 14.5.1 and merges UnicodeBuffer and GlyphBuffer into one Buffer. — [harfrust 0.14.0](https://github.com/harfbuzz/harfrust/releases/tag/0.14.0)
- 0.15.0 matches HarfBuzz 15.0.0 and uses read-fonts 0.46. Each lookup is parsed once and kept, and AAT shaping is 5–13% faster. — [harfrust 0.15.0](https://github.com/harfbuzz/harfrust/releases/tag/0.15.0)
- HarfBuzz ships HarfRust as an "experimental Rust shaper," and the latest version mentioned is 0.16.1. HarfBuzz 15.2.0 was released 2026-11-19. — [HarfBuzz releases](https://github.com/harfbuzz/harfbuzz/releases)
- Limitations: no font-size property (results are in units-per-em), no Graphite fonts, and most experimental boring-expansion features are unsupported. — [harfbuzz/harfrust](https://github.com/harfbuzz/harfrust)

**Parley (layout)**
- Q1 2026 changes:
  - parley#536: macOS system fonts via CoreText
  - #540: system and path font loading
  - #551: CSS `text-indent`
  - #563: all possible AccessKit text properties
  - Adopters: Bevy (switched to Parley/Fontique), CuTTY (an Alacritty fork on Vello and Parley), Gosub, drafft-ink and Takumi. — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)
- Parley 0.7 shipped in November 2025, along with two NLnet grants for Parley work in 2026. In December 2025 Parley migrated to ICU4X. — [Linebender in November 2025](https://linebender.org/blog/tmil-23/)
- Raph Levien (2026-11-21) calls Parley solved for text layout. It had sustained investment from Google, Canva and Dioxus ("now Cognition") and is used by most new Rust toolkits. "Cosmic Text is a viable alternative" that reduces the risk of a monoculture. — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/)

**Glyph rendering and caching**
- `parley_draw` was renamed **Glifo** and moved into the Vello repo "to ease iteration on atlas-based glyph caching." Before this, each of the three Vello variants had its own outline-extraction and rendering code, and color emoji added complexity. Glifo's scope includes ink skipping for underlines. Glyph caching is a "first cut," and "more work is needed." — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)
- Masonry 0.5 fixed a Parley glyph y-offset rendering bug (#1769), and its test harness now renders with Vello CPU. — [Xilem/Masonry 0.5.0 release](https://linebender.org/blog/xilem-masonry-040/)

**Editing and IME**
- Open problems include making rich text editing fully accessible and reducing the performance cost of having accessibility enabled. The android-view demo shows IME, swiping, cursor movement, semantic deletion and CJK composition regions. — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/)

### Inferences
- **Opportunity: GPU glyph caching.** The glyph atlas and cache layer is the least mature part of the stack. That covers subpixel positioning, variable-font instances, color (COLRv1) glyphs, cache eviction and multi-renderer sharing. A toolkit that contributes a production atlas, through Glifo or a peer, would fill a real hole.
- **Opportunity: incremental text layout.** Fine-grained reactivity plus Parley could re-shape only the changed paragraph or line. Because HarfRust now caches parsed lookups per font, repeated shaping of small edits is cheaper. No toolkit was found exposing paragraph-level incremental relayout tied to signals.
- **Editing remains a hard area.** Rich-text editing, especially accessible editing with bidi caret movement, IME across platforms, and mobile behaviour, is called out by the Linebender lead as unsolved.

### Gaps
- No current (2026) source on cosmic-text or swash status was found this session.
- No source on bidi editing correctness (caret affinity, selection across direction runs) in Parley's editor.
- No data on complex-script coverage gaps, such as Indic, Mongolian vertical text or Arabic justification, in HarfRust vs HarfBuzz beyond "mostly passes the HarfBuzz test and fuzzing suites, but has some known issues."

## 4. Latency and frame scheduling

### Takeaway
GPUI is the main Rust reference for frame pacing. Its work in 2026 is mostly platform pacing fixes:
- CAMetalDisplayLink on macOS 14+
- pausing the display link when idle so ProMotion can lower refresh
- per-monitor pacing on Windows

No toolkit was found doing deadline prediction, late-latching of input, or published input-to-photon measurement. Third-party "2 ms latency" claims for Zed are unverified marketing.

### Cited Findings
- Zed's "120fps" post (about 2023, older):
  - Bypassing the compositor, expected to cut latency, performed worse.
  - A memory race had the CPU writing frame N+1 data while the GPU read frame N.
  - ProMotion caused stutters because macOS lowered the frame rate. The fix keeps the display ready during active editing and abstracts CADisplayLink behind `on_request_frame` in PlatformWindow. — [Optimizing the Metal pipeline to maintain 120 FPS in GPUI](https://zed.dev/blog/120fps)
- GPUI PR #65472 (2026):
  - Frames are paced by **CAMetalDisplayLink** on macOS 14+ and request the screen's `maximumFramesPerSecond`, which fixes animations stuck at 30 fps on M5 Macs.
  - Each drawable is handed out two frames ahead of presentation.
  - The link pauses after one second with no frame requests, which may let ProMotion lower refresh while idle. — [zed#65472](https://github.com/zed-industries/zed/pull/65472)
- GPUI PR #65729 (Windows): all windows were ticked from one DwmFlush thread at the fastest display's rate. A 144 Hz-monitor window drew at 235–252 Hz, "so a good share of its frames never reached the screen." The PR fixes per-monitor pacing. — [zed#65729](https://github.com/zed-industries/zed/pull/65729)
- The gpui-fast fork's changelog notes GPUI now applies frame-rate limits consistently to redraws and animations and bounds timing corrections after delayed frames. — [longbridge/gpui-fast#97](https://github.com/longbridge/gpui-fast/pull/97)
- Third-party 2026 reviews claim Zed input latency of about 2 ms, or "under one millisecond," vs 12–30 ms for VS Code and Cursor. These are unverified blog claims with no methodology. — [WeavAI review](https://weavai.app/blog/en/2026/04/27/zed-editor-2026-review-fastest-rust-ai-editor-2ms/); [Petronella guide](https://petronellatech.com/blog/zed-editor-setup-guide-2026/)
- Zed 1.0 shipped in 2026 (retrieved 2026-04-29), and v1.3.6 stable was released 2026-05-21. — [Wikipedia: Zed](https://en.wikipedia.org/wiki/Zed_(text_editor)); [toolchew review](https://toolchew.com/en/review-zed-2026/)

### Inferences
- **The power–latency tension is handled ad hoc.** GPUI's idle pause shows the pattern: request frames aggressively during interaction, then release the display link so variable refresh can drop. A toolkit could formalize this as a policy:
  - interaction epochs at full refresh
  - animation at the animation's own natural rate
  - idle at zero frames
  - exposed to the app and testable
- **Untouched ground in Rust:**
  - frame-deadline prediction, i.e. starting work as late as possible before vsync
  - input late-latching, i.e. sampling cursor or scroll position just before encode
  - built-in input-to-photon instrumentation (timestamp the input event, log the present, read the presentation feedback)

  A toolkit that publishes reproducible latency numbers would be differentiated, since the Zed numbers in circulation are anecdotal.
- **Windows multi-monitor pacing is still broken in a flagship Rust toolkit as of 2026.** Per-display clocks are a practical area for improvement.

### Gaps
- No 2026 primary Zed blog post on latency measurement methodology was found.
- No source on late-latching or deadline prediction in any Rust toolkit, nor on measured input-to-photon latency for egui, iced, Slint, Xilem or Makepad.
- A third-party claim that Zed spun GPUI out into a standalone Apache-2.0 repo with gpui.rs on 2026-12-09 could not be traced to a primary source. Treat it as unverified.

## 5. Other emerging angles: AccessKit, hot reload, GPU layout, type-level widget trees, ECS UI, energy, deterministic testing, headless

### Takeaway
- AccessKit is now solid infrastructure. iOS and Android adapters gained text input and breaking updates in December 2026.
- Subsecond hot-patching works across platforms but has real limits (about 1 s save-to-effect in one independent test, no struct-layout migration, gaps on physical devices).
- Headless and deterministic rendering became practical once Vello CPU arrived, and Masonry tests now render with it.
- GPU-driven layout, ECS-based UI and type-level widget trees had no strong 2026 evidence in this research.

### Cited Findings
**AccessKit**
- Core crate versions: 0.23.0 (2026-01-15), 0.24.0 (2026-02-01), 0.24.1 (2026-06-12). — [lib.rs accesskit](https://lib.rs/crates/accesskit)
- Socket.dev reports 0.25.0 (2026-08-29). — [socket.dev](https://socket.dev/cargo/package/accesskit)
- Adapters exist for Windows (UIA), macOS, Unix (AT-SPI), Android and iOS, plus winit. — [lib.rs accesskit](https://lib.rs/crates/accesskit)
- Adapter release of 2026-12-06:
  - accesskit_ios 0.3.0: text inputs (#884), hit-testing fixes (#862, #888)
  - accesskit_android 0.10.0
  - Still missing: custom-action and ShowContextMenu routing, and a platform-focus handler.
  - Source is a third-party tracking issue. — [flui#3725](https://github.com/vanyastaff/flui/issues/3725)
- accesskit-c added Android in 0.21.0 (2026-02-25) and iOS in 0.22.0 (2026-05-23). — [accesskit-c releases](https://github.com/AccessKit/accesskit-c/releases)
- Raph Levien: AccessKit is "solid infrastructure … used by most UI toolkits." egui builds and diffs an accessibility tree every frame, which undercuts immediate mode. Iced still lacks accessibility support. — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/)

**Hot reload**
- Dioxus 0.7 introduced **Subsecond**, which hot-patches Rust functions at `subsecond::call` sites on web (WASM), desktop and mobile. The dx linker gives "sub 200ms" incremental rebuilds in many cases. Bevy and Iced have adopted it. — [Dioxus 0.7 release](https://dioxuslabs.com/blog/release-070/); [PR #3797](https://github.com/DioxusLabs/dioxus/pull/3797)
- Limits: Subsecond doesn't migrate state when struct fields change, and dependency changes force a full rebuild. — [Dioxus 0.7 release notes](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.0)
- Independent test of 0.7.10 (late 2026, rustc 1.99.0, macOS):
  - State was preserved across 10 edits.
  - Save-to-first-new-output: 989 ms median, 1,150 ms p95.
  - The author rejected it as their sole hot-reload layer, citing latency, no support on physical devices, and "several ordinary Rust patterns silently keep old behavior or lose state." — [rune spike: hot patch](https://github.com/anomalyco/rune/blob/dev/research/08-spike-hot-patch.md)

**Headless, deterministic and testable rendering**
- Masonry's testing harness renders with Vello CPU. Masonry also gained basic property cascading (PropertyStack) in 0.5.0. — [Xilem/Masonry 0.5.0 release](https://linebender.org/blog/xilem-masonry-040/)
- Masonry's `imaging` abstraction allows Vello CPU rendering "without a GPU." — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)

**SIMD**
- fearless_simd 0.4.0 adds AVX2, giving 256-bit vectors on x86 and 128-bit on Neon, and targets Wasm, AArch64 and x86. It underpins the performance of Vello CPU and sparse strips. — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)

**System compositor integration**
- The `subduction` crate (forest-rs, Bruce Mitchener) integrates with the system compositor for video playback and native-widget embedding. It is described as "a hard problem." — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)

**Architecture and modularity**
- Masonry uses `ui-events` for IME and system integration, reducing winit dependence. Embedding into baseview (VST plugins) is under discussion. — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)
- Raph Levien suggests adapting web standards "but not following them slavishly." The DOM is "slow and memory-intensive," and he favours a lighter tree with bulk mutation. He has experimented with selectors as an incremental state machine (Xilem PR 75). He sees Blitz and Stylo as foundations for hybrid approaches. — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/)

### Inferences
- **Hot reload:** the open problem is state-layout migration and sub-200 ms end-to-end on device. A toolkit that keeps app state in a schema-described store could migrate state across struct changes. Examples are signals keyed by stable IDs, or a serializable model. That is something Subsecond explicitly can't do.
- **Determinism:** Vello CPU makes pixel-exact, GPU-independent snapshot tests practical. Pairing this with a deterministic clock, input replay and AccessKit-tree snapshots would give full UI regression testing at every layer. Masonry is partway there.
- **Energy as a stated design goal:** no toolkit was found that publishes energy budgets or tests for them. Raph's 2026 essay doesn't discuss energy at all. This is an open niche: idle wakeups per minute, frames per interaction, and Joules per scroll as CI metrics.
- **Accessibility cost:** egui's per-frame diffing and Raph's note on "performance penalty when accessibility is enabled" suggest that incremental AccessKit tree updates, driven by the same reactive dirty-set as paint, are a natural fit for a signals-based toolkit.

### Gaps
- No 2026 sources were found on GPU-driven layout, such as compute-shader flexbox, or on Bevy UI's ECS-based approach and its performance. Neither was searched due to the budget.
- Makepad's live design and DSL hot reload was not researched in this session.
- No evidence was found on "zero-cost widget trees via Rust types" in 2026. Xilem's typed view trees are the known prior art, but this was not verified here.

## 6. What experts say the hard unsolved problems are

### Takeaway
The clearest 2026 expert statement is Raph Levien's "Advice for the next 100 Rust GUIs" (2026-11-21). The hard problems he names are system-compositor integration, the trade-offs in layer management, accessibility performance and accessible rich-text editing, how immediate mode scales, virtualized lists, and mobile fidelity. He frames the toolkit core as "an incremental computation engine." Energy and hot reload are not addressed.

### Cited Findings
- Raph Levien (2026-11-21), from a follow-up to his July 2022 "next dozen Rust GUIs" post:
  - Unsolved problems:
    - system compositor integration, especially video in hardware layers; he proposes a CALayer-like interface with polyfills, SurfaceFlinger overlays on Android and GPU compositing otherwise
    - layer cost trade-offs
    - accessibility performance and rich-text editing accessibility
    - how immediate mode scales: stable identity, text-layout caching, the pull toward re-rendering everything instead of using compositor layers
    - the lack of a Web spec for virtualized lists that preserves incrementality
    - mobile fidelity: Liquid Glass, gestures, scroll dynamics, IME
    - Windows lacking a clear native toolkit
    - capturing Apple's design defaults
  - On immediate mode: "good at the first 90%, but it makes the second 90% harder."
  - On AI: he predicts AI-assisted Rust will drive a "small explosion" of UI experimentation.
  - Target: "silky smooth UI even on low end Android phones."
  - Closing advice: "Be bold. Now is the time."
  - — [Advice for the next 100 Rust GUIs](https://linebender.org/blog/next-100-guis/); [linebender.github.io#158](https://github.com/linebender/linebender.github.io/issues/158)
- Linebender Q1 2026 names these as hard or unfinished: Vello Hybrid's rough edges, the unified Vello API ("more complexity than expected"), glyph caching, and compositor integration ("a hard problem"). — [Linebender 2026 Q1](https://linebender.org/blog/tmil-25/)
- The "Critique of GPUI" debate (November 2026) frames the core scaling question as "when one value changes, what runs?" Its benchmark numbers come from an interested party. — [HN discussion](https://news.ycombinator.com/item?id=50420857)
- WebRender's history (2018–2021) shows the practical hard problem in tile and picture caching is avoiding spurious invalidation (float jitter, clip spaces, scroll roots), which needed dedicated debugging tools. — [newsletter #49](https://mozillagfx.wordpress.com/2019/12/05/moz-gfx-newsletter-49/); [Bug 1694707](https://bugzilla.mozilla.org/show_bug.cgi?id=1694707)
- Flutter moved to Impeller without a raster cache, which implicitly judges heuristic pixel caching not worth its unpredictability. — [flutter#178264](https://github.com/flutter/flutter/issues/178264)

### Inferences
Ranked shortlist of under-explored directions for a new Rust toolkit, combining the above:
1. **End-to-end incremental pipeline.** Signals classify each change as compositor-only, paint, or layout. Paint changes give tile and strip invalidation in a Vello-class renderer. Damage rects flow to the platform's partial present. No production system was found doing all of this. Chrome does the second half with heuristic invalidation, and hobby TUIs do the first half.
2. **Compositor-native layers.** Use a CALayer-like abstraction with OS overlay promotion for video, scrolling and animation, as Raph names as unsolved and subduction is starting. This doubles as the strongest energy lever, because scrolling and animation can run with zero re-raster.
3. **Energy and latency as tested invariants.** Idle-zero-work tests, frame-pacing policy, input-to-photon instrumentation and per-monitor clocks. Rust toolkits still regress on these: egui #5092, iced multi-window, GPUI on Windows.
4. **Incremental text and accessibility.** Paragraph-level reshaping and accessibility-tree deltas driven by the same dirty-set, which tackles Raph's "accessibility performance penalty" problem.
5. **State-preserving hot reload,** which needs a state model that survives schema changes. This is the gap Subsecond leaves.
6. **Deterministic headless testing** on Vello CPU, extended with input replay and accessibility-tree snapshots.

### Gaps
- No 2026 talks from RustConf, RustNL/RustWeek, GOSIM or Linebender meetups were retrieved. Nico Burns gave a RustWeek talk on Blitz, but its content was not accessed.
- No 2026 statements from Flutter or Chrome graphics engineers on open problems were found.
- No Q2 or Q3 2026 Linebender roundups were found. The blog may have paused or the search missed them, so Vello status between April and November 2026 relies on release notes and crates.io only.
- The Xilem/Masonry 0.5.0 post is dated 2026-12-03 in search snippets, but its URL slug says "040". This is a minor inconsistency, and the post date was not fully verified.
