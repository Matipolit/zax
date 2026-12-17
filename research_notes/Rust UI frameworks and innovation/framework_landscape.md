# Rust GUI/UI Framework Landscape (as of 2026-12-17)

Method note: version numbers, release dates, stars and last-commit dates below were pulled live on 2026-12-17 from the crates.io API (`https://crates.io/api/v1/crates/<name>`) and the GitHub API. Architecture details come from release notes, project blogs, Raph Levien's Nov 2026 Linebender post, an Aug 2026 hands-on survey (blog.wybxc.cc), and a July 2026 RCN ecosystem audit (GoldStrikeArch/rust-gui-desktop-ecosystem-state). Items from the July 2026 audit are marked "(Jul 2026)" because some may have changed since.

## Q1. Per-framework state: version/activity, rendering stack, windowing, reactivity model

### Takeaway
Activity is high almost everywhere: most projects shipped in Nov–Dec 2026. The big 2026 events were GPUI's spin-out as a standalone crate (0.3.0, Dec 9), Xilem/Masonry 0.5, egui 0.37/0.38, Slint 1.19, Dioxus 0.8 alphas with Blitz 0.3 betas, Freya 0.5/0.6-alpha, Vizia 0.5 and GPUI Kit 1.0. The laggards are Iced (no release since 0.14 in Dec 2025, though master is active), Floem (no release since Nov 2024, though very active), Makepad (no crates.io release since 1.0 in May 2025) and Ribir (stalled since April 2026). Rendering is converging on wgpu, with Vello/Parley as the shared Linebender layer. Skia (Freya, Vizia, Slint-optional), FemtoVG (Slint) and in-house GPU pipelines (GPUI, Makepad, egui's epaint, Iced) persist. winit dominates windowing; GPUI and Makepad have their own platform layers, and Tauri/Dioxus-desktop use tao.

### Cited Findings

**Snapshot table (crates.io/GitHub API, fetched 2026-12-17)**

| Framework | Latest stable (date) | Pre-release | GitHub stars | Last commit | Notes |
|---|---|---|---|---|---|
| xilem / masonry | 0.5.0 (2026-12-03) | — | 5,643 | 2026-12-15 | prior 0.4.0 2025-10-29, 0.3.0 2025-05-10 |
| iced | 0.14.0 (2025-12-07) | — | 32,308 | 2026-12-11 | no release in 12 months; master active |
| egui / eframe | 0.38.1 (2026-12-15) | — | 32,878 | 2026-12-15 | 0.38.0 2026-12-01, 0.37.0 2026-10-15 |
| slint | 1.19.1 (2026-11-24) | — | 25,030 | 2026-12-17 | 1.19.0 2026-11-16 |
| dioxus | 0.7.10 on crates.io (GitHub release v0.7.12, 2026-12-10) | 0.8.0-alpha.4 (2026-11-27) | 40,176 | 2026-12-14 | |
| blitz | 0.2.x | 0.3.0-beta.7 (2026-12-09) | 4,677 | 2026-12-16 | |
| gpui | 0.3.0 (2026-12-09) | — | (in zed repo, 97k stars; new standalone repo zed-industries/gpui) | — | previous release 0.2.2 was 2025-10-22 |
| gpui-component / GPUI Kit | 1.0.0 (2026-12-14) | — | 23,221 (repo now longbridge/gpui-kit) | 2026-12-17 | |
| floem | 0.2.0 (2024-11-14) | — | 4,379 | 2026-12-17 | no release in over 2 years; very active commits |
| makepad-widgets | 1.0.0 (2025-05-13) | — | 7,662 | 2026-12-02 | |
| vizia | 0.5.0 (2026-12-12) | — | 2,396 | 2026-12-16 | 0.4.0 2026-04-23 |
| freya | 0.5.4 | 0.6.0-alpha.5 (2026-12-13) | 3,510 (repo moved to freya-rs/freya) | 2026-12-15 | 0.5.0 2026-11-05 |
| ribir | 0.3.0 | 0.4.0-alpha.65 (2026-04-21) | 1,741 | **2026-04-21** | no pushes for ~8 months |
| gtk4 (gtk4-rs) | 0.11.5 (2026-09-20) | — | 2,367 | 2026-12-15 | |
| relm4 | 0.11.0 (2026-04-08) | — | 2,011 | 2026-12-15 | |
| tauri | 2.13.1 (2026-12-12) | 3.0.0-alpha.7 (2026-12-13) | 113,750 | 2026-12-17 | |
| winit | 0.30.13 | 0.31.0-beta.5 (2026-12-08) | 6,350 | 2026-12-16 | 0.31 has been in beta since 0.31.0-beta.2 (2025-11-16, per the Jul 2026 audit) |
| Infra: vello 0.12.1 (2026-12-07), parley 0.14.0 (2026-12-02), accesskit 0.25.2 (2026-10-25), wgpu 31.0.1 (2026-12-05), taffy 0.17.0 (2026-12-16), cosmic-text 0.19.0 (2026-04-22) | | | | | |

Sources: [crates.io API](https://crates.io/api/v1/crates/xilem), [GitHub API](https://api.github.com/repos/linebender/xilem) (queried for every crate/repo listed).

**Xilem / Masonry (Linebender)**
- 0.5.0 (2026-12-03) is billed as "a transitory release, with lots of small quality-of-life improvements. We expect to make a more impactful release before the end of the year." MSRV 1.100. — [Xilem v0.5.0 release](https://github.com/linebender/xilem/releases/tag/v0.5.0)
- 0.5 highlights: "subwindows" (Selector, Tooltip overlays); a property cascading system (`PropertyStack`) for hover/focus/pressed theming ("Masonry doesn't have a proper Light/Dark mode system yet"); "a new layout system, which works closer to CSS engines and gets us better compliance with the specs for Flex and Grid"; the Masonry testing harness now uses **Vello CPU**, so screenshot tests are fast and deterministic; a new gallery example; code split into a new `xilem_masonry` crate. — [Xilem v0.5.0 release](https://github.com/linebender/xilem/releases/tag/v0.5.0)
- Architecture: Masonry is a retained widget tree, "a foundational framework for building GUI libraries… Frameworks built on masonry are free to choose their state management model." Xilem is a reactive, view-tree-diffing layer on top. — [wybxc survey, Aug 2026](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Levien: "Xilem's reactive layer is designed to be independent of the actual elements it controls." It has DOM (xilem_web) and Masonry instantiations, and "Masonry was designed to be independent of the reactive layer and indeed the language for the layer above it." — [Linebender: Advice for the next 100 Rust GUIs (2026-11-21)](https://linebender.org/blog/next-100-guis/)
- Stack: winit (masonry_winit), Vello on wgpu, Parley/fontique text (harfrust shaping), AccessKit. — [RCN ecosystem audit (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)
- Funding context: Raph Levien left Google in Oct 2025 for Canva. — [RCN audit citing Linebender TMIL-19](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md), original: [linebender.org/blog/tmil-19](https://linebender.org/blog/tmil-19/)

**Iced (and COSMIC/libcosmic)**
- Last release 0.14.0 (2025-12-07). It added "Reactive rendering" (#2662), time-travel debugging, an `Animation` API, headless and end-to-end testing, input method support (#2777), hot reloading, `comet` debugger/devtools, table/grid/sensor/float/pin widgets, incremental markdown, and "Basic layer merging". — [iced CHANGELOG](https://github.com/iced-rs/iced/blob/master/CHANGELOG.md)
- Model: the Elm Architecture (state → view → message → update); retained widget tree rebuilt from `view`. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Stack (0.14): winit 0.30 via `iced_winit`; wgpu renderer with in-house quad/triangle/text pipelines; tiny-skia software fallback presented via softbuffer; cosmic-text (harfrust, swash) text; `cryoglyph`, an iced fork of glyphon, for the glyph atlas; in-house Druid-derived flex layout, "Not Taffy". — [RCN audit: iced (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/01-iced.md)
- Master activity since 0.14 (merged PRs): Frame Clock (#3527, 2026-10-31), `popover` widget (#3544, 2026-11-12), Text Selection (#3497), Generic `Widget` Content (#3495), Allocation-free Layout Logic (#3485). — [GitHub search: iced merged PRs](https://github.com/iced-rs/iced/pulls?q=is%3Apr+is%3Amerged)
- **New in Dec 2026: an `iced_vello_cpu` renderer is being built.** Open PRs: "Export `Layer` from `iced_vello_cpu`" (#3579, 2026-12-11), "Implement `graphics::text::Renderer` in `vello_cpu`" (#3586, 2026-12-15), "Fix cached text clipped by its own layer in `vello_cpu`" (#3570). — [iced PR #3586](https://github.com/iced-rs/iced/pull/3586), [#3579](https://github.com/iced-rs/iced/pull/3579)
- COSMIC: libcosmic (`version = "1.0.0"` in Cargo.toml, last commit 2026-12-16) is built on iced. It exposes features like `a11y = ["iced/a11y", "iced_accessibility"]` and Wayland-specific `iced_winit/wayland`, `iced_wgpu/wayland`. In other words, System76's iced fork carries accessibility and Wayland features that mainline iced lacks. — [libcosmic Cargo.toml](https://github.com/pop-os/libcosmic/blob/master/Cargo.toml)
- tiny-skia (iced's software renderer, "hence COSMIC") was transferred to Linebender. — [RCN audit (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)

**egui**
- 0.38.0 (2026-12-01): `egui::EmbeddedView` for embedding native OS views (video, maps, webviews) by cutting a hole in the egui surface (`Placement::Below`) or overlaying it (`Above`). Also `egui_webview` (iframe on web, Chromium-embedded on native, WKWebView/WebView2 in progress), `TableStyle`/`GridStyle`, and `ViewportInfo::monitor_refresh_rate`. — [egui 0.38.0 release](https://github.com/emilk/egui/releases/tag/0.38.0)
- 0.37.0 (2026-10-15): renders "_any_ glyph that is supported on your system, including colored emojis and non-Latin scripts" via `GlyphRasterizer` / `FontProvider`. Native uses a new `egui_system_font_provider` built on fontique. It also adds a `CompletionPopup` widget and an experimental `StyleProvider` theming plugin system. — [egui 0.37.0 release](https://github.com/emilk/egui/releases/tag/0.37.0)
- 0.34 (early 2026): eframe's default renderer switched from glow to **egui-wgpu**. Text moved from ab_glyph to skrifa plus **vello_cpu** glyph rasterization. 0.35 adopted **harfrust** shaping (PR #8031, a community PR crediting Claude Code). AccessKit schema became a required core dependency in 0.34. — [RCN audit: egui (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/02-egui.md); [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Model: immediate mode. The CPU tessellates shapes into meshes (epaint) and backends upload vertex buffers; layout is in-house single-pass; windowing is winit via egui-winit. — [RCN audit: egui](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/02-egui.md)
- Sponsored by Rerun. — [egui 0.38.0 release](https://github.com/emilk/egui/releases/tag/0.38.0)

**Slint**
- 1.19.0 released 2026-11-16. It adds project files and "editions" ("so we can make those improvements carefully, with you choosing when to adopt them"), `backdrop-blur` (Skia and FemtoVG renderers), animated GIF/PNG/WebP, native-style inertia scrolling on iOS/Android, ES-module/TypeScript imports, selectable `StyledText`, background font loading, C++ for web/iOS, and a Figma export plugin. The software renderer gains drop shadows, text stroke and Path gradients on MCUs, and there is a CPU-only Skia feature (`renderer-skia-software`). LinuxKMS gains scrolling and `SLINT_DRM_MODE`. — [Slint 1.19 blog](https://slint.dev/blog/slint-1.19-released)
- Architecture: a declarative `.slint` DSL compiled to Rust/C++ or interpreted (JS/Python); a retained property-binding graph. Renderers: **FemtoVG** (default on desktop; OpenGL, or wgpu since 1.16), **Skia** (opt-in), and an in-house **software renderer**, plus a Qt backend. Windowing: winit, Qt or LinuxKMS. Layout: in-house, with experimental `FlexboxLayout` on taffy since 1.16. — [RCN audit: Slint (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/06-slint.md)
- Slint 1.14 (Oct 2025) "unified everything behind the Fontique and Parley crates" across all renderers. — [Slint 1.14 blog](https://slint.dev/blog/slint-1.14-released) via [RCN audit](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/05-linebender.md)
- Licensing: tri-licensed (GPLv3 / Royalty-Free 2.0 for desktop, mobile and web / commercial). The survey suggests this semi-commercial model may explain lower Reddit popularity despite completeness. — [RCN audit: Slint](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/06-slint.md); [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)

**Dioxus and Blitz (Dioxus Native)**
- Desktop Dioxus by default still renders into the system webview via **wry + tao**, "the exact same two crates Tauri is built on". The VirtualDOM mutation batches cross into the webview through `dioxus-interpreter-js`. — [RCN audit: Dioxus (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/07-dioxus.md)
- Model: React-like components, now signal-based (the survey notes "Dioxus… has moved toward a signal-based reactivity model"), with a VirtualDOM diff. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Blitz: "a radically modular HTML/CSS rendering engine" built from **Stylo** (Firefox/Servo CSS), **Taffy** layout, **Parley** text, html5ever parsing, winit + AccessKit shell, and an **AnyRender** paint abstraction with Vello-family backends. dioxus-native 0.7.9 used classic Vello, while git defaults to **Vello Hybrid**. A Skia option exists via anyrender_skia. — [RCN audit: Dioxus/Blitz](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/07-dioxus.md)
- 0.8.0-alpha.1 highlights: `onbeforeinput`, clipboard data, selection events, generated assets, Dioxus Native updated to Blitz 0.3.0-beta.1, synthetic click events for testing; the 0.7 asset-format fallback was removed. — [Dioxus v0.8.0-alpha.1 release](https://github.com/DioxusLabs/dioxus/releases/tag/v0.8.0-alpha.1)
- Blitz 0.3.0-beta.6 (2026-11-27): pointer capture, pen/finger pointer IDs, lazy Stylo element data, CJK list markers, and Web Platform Tests pin bumps. Blitz now tracks WPT results in CI and publishes them to Pages. — [Blitz v0.3.0-beta.6 release](https://github.com/DioxusLabs/blitz/releases/tag/v0.3.0-beta.6)
- Levien reports that Dioxus is "now Cognition" and that Dioxus funded Parley development. He calls Blitz a "modular browser engine" that could be "the cornerstone of hybrid approaches". **I did not independently verify the Cognition affiliation.** — [Linebender: next-100-guis](https://linebender.org/blog/next-100-guis/)
- Survey view: "the team has shifted its focus to Blitz… The reason… seems to be that AI agents nowadays need something that can render HTML more than they need a UI framework" (speculative, attributed to "reports"). — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)

**GPUI (Zed)**
- 2026-12-09: "GPUI Has Its Own Repository" (Nathan Sobo). GPUI moved out of the Zed monorepo into its own Apache-2.0 repo with a crates.io release (0.3.0) and docs at gpui.rs. "Zed and Delta now depend on it from that repository, the same way your app does." Zed keeps core merge rights and is "talking with adopting companies about sharing stewardship." The same code compiles to **WebAssembly** for the browser (used by Delta, Zed's successor product). The repo ships `AGENTS.md` and agent skills. — [Zed blog: GPUI has its own repository](https://zed.dev/blog/gpui-own-repository)
- Rationale quoted: GPUI "organizes an application the way a game engine does, around feeding data to shaders running on the GPU". Target: respond to every keystroke within one frame at 120 fps. — [Zed blog](https://zed.dev/blog/gpui-own-repository)
- 0.3.0 crate renames: `gpui_wgpu` → `gpui_renderer_wgpu`, and `gpui_linux/macos/windows` → `gpui_platform_*`; users depend on `gpui_platform = "0.3"` plus `gpui = "0.3"`. Pre-1.0 breaking changes are still expected. — [summary of downstream migration issues via search](https://github.com/2389-research/spaceport/issues/481); [DEV article](https://dev.to/serbyte/gpui-moves-to-standalone-repo-and-cratesio-v030-while-zed-keeps-core-governance-to-ease-external-h3e) (secondary)
- Architecture: "a hybrid immediate and retained mode" framework. **Entities** are retained state in `Entity<T>` handles. **Views** are entities implementing `Render`, which rebuild a fresh element tree on `cx.notify()`: "There is no diffing/VDOM; the whole element tree is rebuilt… and re-laid-out." **Elements** are the low-level imperative layer. Styling is a Tailwind-like builder; there is an action/keybinding system and its own async executor. — [RCN audit: GPUI (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md)
- Stack: **its own platform layer (not winit)**: AppKit on macOS, in-house Wayland (wayland-client + calloop) and X11 (xcb/x11rb) on Linux, Win32 on Windows. Renderers: in-house **Metal** (macOS), in-house **Direct3D 11** with DirectComposition (Windows), and on Linux **wgpu**, which replaced blade (PR #46758, merged 2026-02-13). Text uses CoreText / DirectWrite / cosmic-text on Linux; layout uses taffy. — [RCN audit: GPUI](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md)
- Levien: GPUI is "emerging as a major choice for AI-driven rewrites, most notably Discord", but "its 2D renderer lacks full gradient support, blending, filters" and it is "not necessarily the ideal choice for more general purpose applications." The Discord claim comes from Levien's post; the Zed blog names no external users. — [Linebender: next-100-guis](https://linebender.org/blog/next-100-guis/); [Zed blog](https://zed.dev/blog/gpui-own-repository)
- GPUI Kit (formerly gpui-component, Longbridge) 1.0.0 (2026-12-14): first stable release with a semver promise. It now defaults to official GPUI 0.3.0 and also supports a "GPUI Fast" fork backend. It ships `gpui-base` (virtual lists, text input, focus, a11y), `gpui-component` (shadcn-style set), `gpui-webview` and `gpui-shell`, and powers the shipped app Longbridge Pro. — [GPUI Kit v1.0.0 release](https://github.com/longbridge/gpui-kit/releases/tag/v1.0.0)
- Forks exist, e.g. `gpui-archipelago/gpui-unofficial` ("Evaluate zed-industries/gpui migration"). — [gpui-unofficial issue #367](https://github.com/gpui-archipelago/gpui-unofficial/issues/367)

**Floem (Lapce)**
- No crates.io release since 0.2.0 (2024-11-14), but the repo is very active. Merged in Dec 2026: `floem_mcp` snapshots for agents (#1236), "Report reactive diagnostics to tests and automation" (#1235), "settle: wait until a window has no work left" (#1233), and store HashMap/BTreeMap fields (#1231). It also moved to upstream `understory` (#1125, 2026-12-12). — [floem merged PRs](https://github.com/lapce/floem/pulls?q=is%3Apr+is%3Amerged)
- Model: fine-grained signals (`RwSignal`, which is `Copy`), with views as closures. The survey (Aug 2026) said "it hasn't had a new release in nearly two years" and that Lapce "seems to have stagnated". — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Floem migrated text to Parley/fontique (alongside Slint and Bevy). — [RCN audit (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)
- Today "every frame paints every view." An open PR (#1099, 2026-12-02) adds per-view paint invalidation and retained subtree replay. — [floem PR #1099](https://github.com/lapce/floem/pull/1099)

**Makepad**
- Last crates.io release: makepad-widgets 1.0.0 (2025-05-13). The repo is active: a large batch of commits on 2026-12-02 ("Render and modelling", "Browser", "XR", "AI and hubs", "WM and Desk Link"). — [makepad commits](https://github.com/makepad/makepad/commits/main)
- It now describes itself as "an AI-accelerated application and game development environment for Rust". It has a "live-editable design language", a script engine, Studio, 3D/XR, maps, Whisper voice and "a large set of AI backends". — [Makepad README](https://github.com/makepad/makepad)
- Rendering: its own shader-based GPU renderer; the repo description says it "compiles to wasm/webGL, osx/metal, windows/dx11 linux/opengl". It has its own platform layer (no winit). — [makepad repo](https://github.com/makepad/makepad)
- The survey found that "examples in the repository don't match the version published on crates.io" and that version tags were confusing ("1.0.0 and Last1.0"). IME was only partial (no composer display) and the screen reader did not work. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)

**Vizia**
- 0.5.0 (2026-12-12): overlay layout, `dir()` pseudoclass, drag-and-drop, line-height, per-decoration text styles, system theme default, and baseview fixes for audio plugins (live user-scale, Cmd+Q when parented). — [Vizia 0.5.0 release](https://github.com/vizia/vizia/releases/tag/0.5.0)
- Model: "a declarative Rust GUI framework built on a fine-grained reactivity model, with skia as its rendering backend". It uses CSS-like styling (cssparser/selectors). It runs on winit and on baseview, which serves the audio-plugin niche. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/); [Vizia 0.5.0 release](https://github.com/vizia/vizia/releases/tag/0.5.0)

**Freya**
- 0.5.0 (2026-11-05, [blog](https://freyaui.dev/posts/0.5)) and 0.6.0-alpha.1–5 (Nov 15 to Dec 13, 2026). Alphas add Android terminal support, freya-html, opt-in gradient dithering, coalesced mouse-move events, and "ragnarok" event-drain performance work. The repo moved to `freya-rs/freya`. — [Freya releases](https://github.com/freya-rs/freya/releases)
- Freya "changed course, breaking away from Dioxus and adopting its own GUI model". The README describes components that "automatically re-render when the state they depend on changes". — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/); [Freya README](https://github.com/freya-rs/freya)
- Stack: **Skia** (its own `freya-skia-safe` fork, bumped to v0.105.0-beta.1), winit, and its own `torin` layout engine. — [Freya v0.6.0-alpha.1 release](https://github.com/freya-rs/freya/releases/tag/v0.6.0-alpha.1); [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)

**Ribir**
- 0.3.0 was the last stable release. More than 60 alphas of 0.4 have shipped, the last on 2026-04-21, and the repo has had no pushes since then, so it looks stalled. — [crates.io](https://crates.io/crates/ribir), [GitHub](https://github.com/RibirX/Ribir)
- "Non-intrusive declarative programming model"; the macro syntax is described as "rather obscure"; IME works and the screen reader does not. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)

**gtk4-rs / Relm4**
- gtk4 0.11.5 (2026-09-20); Relm4 0.11.0 (2026-04-08). Both repos are active (Dec 2026). Native GTK widgets and rendering (GSK), with an Elm-style model in Relm4. — [crates.io gtk4](https://crates.io/crates/gtk4), [crates.io relm4](https://crates.io/crates/relm4)
- Survey on macOS: GTK4 IME works, but "the screen reader still can't recognize the content in the window." Relm4 is described as "enjoyable". — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)

**Tauri (webview contrast)**
- 2.13.1 (2026-12-12); 3.0.0-alpha.7 (2026-12-13); 113.7k stars. It uses the system webview (WKWebView / WebView2 / WebKitGTK) via wry, with windowing from tao (Tauri's winit fork). — [crates.io tauri](https://crates.io/crates/tauri); [RCN audit: ecosystem map](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)
- "Tauri still inherits all the drawbacks of WebView, such as high memory usage and the unavoidable IPC and cross-language friction". tauri-specta is recommended for typed IPC. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- The tao/winit divergence is "widening, not narrowing". — [RCN audit](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)

**Newcomers 2025–2026 (from the Aug 2026 survey unless noted)**
- **Blinc**: first released in early 2026; wgpu-rendered and reactive. Docs were already outdated, and the IME composer was misaligned. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **Rosin**: emerged in 2026. It has Elm-like centralized state with fine-grained reactivity and **CSS styling**, and exposes a Vello context per node. IME works and accessibility works with setup. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **Ply**: 2026 immediate-mode builder API ("building apps in Rust shouldn't be this hard"). IME is broken; a11y works with setup. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **Tessera**: first released July 2025 and at 2.5.0 by Aug 2026; declarative immediate mode with pluggable shaders and a Material Design 3.0 goal. It failed to run on macOS (wgpu errors). — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **windows-reactor**: a React-hooks-style layer over WinUI 3 in Microsoft's windows-rs repo. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **wxDragon**: wxWidgets binding (2025), judged production-viable. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **Cushy**: "doesn't seem to have changed much compared to a year ago", but praised for its API (`Dynamic`). — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- **Maycoon**: deprecated, with its repo deleted; its author said "Rust simply is not a good fit to make a UI framework." — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Levien counts "roughly 20 Rust GUI toolkits announced since 2022" and "a recent rapid acceleration of interest in Rust GUI, fueled by AI." — [Linebender: next-100-guis](https://linebender.org/blog/next-100-guis/)

**winit 0.31**
- Still beta: 0.31.0-beta.5 (2026-12-08). It adds `EventLoop::from_backend` and external `EventLoopProvider` implementations (dyn-compatible), `run_app` taking `Box<dyn ApplicationHandler>`, `WindowType::Dialog` and `with_modal()` (Wayland via `xdg-dialog-v1`), Wayland parent/child windows via `xdg_toplevel.set_parent`, and a macOS IME commit fix from Character Viewer. — [winit v0.31.0-beta.5 release](https://github.com/rust-windowing/winit/releases/tag/v0.31.0-beta.5)
- The trait-object redesign ("winit-next", #3367) first shipped as 0.31.0-beta.1. 0.30's `ApplicationHandler` remains the stable workhorse. winit has about 1,225 reverse dependencies. — [RCN audit (Jul 2026)](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)

### Inferences
- **Saturated:** the "wgpu + winit + retained/reactive widget tree + Parley/cosmic-text + AccessKit" architecture. Xilem, Floem, Blinc, Rosin, Freya, Vizia and Dioxus Native are all variants of it, differing mainly in reactivity flavor (signals vs. view diffing vs. VDOM).
- **Thin:** stable releases with long-term API guarantees. Only Slint (1.x), GPUI Kit (1.0, the component layer only), Tauri (2.x) and gtk4-rs offer them. Iced, Xilem, egui, Dioxus, GPUI, Floem and Freya are all 0.x.
- GPUI is the momentum leader for "editor-class, high-FPS desktop apps" after the spin-out and GPUI Kit 1.0. Its own platform layer and renderer make it the main non-winit, non-Vello stack.
- Iced is drifting: 12 months without a release, accessibility still unmerged, and COSMIC living on a fork with a11y/Wayland features. The new `iced_vello_cpu` work suggests a renderer pivot that is not yet released.

### Gaps
- I could not confirm the exact gpui 0.3.0 renderer matrix on macOS/Windows (still Metal/D3D11, or moved to wgpu?). The July 2026 audit says Metal/D3D11 in-house. The Dec 2026 Zed blog does not discuss renderers.
- Ribir's renderer (believed to be its own wgpu-based painter) and Vizia's exact Skia backend (GL vs. Vulkan/Metal) were not verified this session.
- Makepad's post-1.0 version plan and whether the Dec 2026 commit burst is a repo restructure: not verified.
- Tauri 3.0 alpha feature content was not researched.
- COSMIC Epoch release dates and whether libcosmic's iced fork has rebased onto iced 0.14 master were not verified.
- The Dioxus "now Cognition" affiliation rests only on Levien's post.

## Q2. Redraw strategy: full-frame vs. dirty-region vs. retained layers; damage reporting to the OS compositor

### Takeaway
Almost every Rust GUI redraws the whole window when anything changes. "Reactive" (on-demand) redraw is common (egui, iced 0.14), but true damage tracking is rare. It exists in Slint's software renderer and iced's tiny-skia backend. Experiments are open in egui (glow partial repaint with `eglSwapBuffersWithDamage`), Floem (retained subtree replay) and Xilem (an open tracking issue since 2024). Levien calls system compositor integration "still unsolved". This is one of the clearest thin spots in the field.

### Cited Findings
- **egui**: "egui only repaints when there is interaction (e.g. mouse movement) or an animation." Continuous repaint is opt-in via `request_repaint`. When it repaints, it re-runs layout and tessellation for the full frame ("full re-layout every repaint"). — [RCN audit: egui](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/02-egui.md)
- **egui partial repaint (open PR #8791, 2026-10-27)**: adds an `epaint::DamageTracker` that diffs shapes against the previous frame and returns `None` / `Partial` (≤4 rects) / `Full` at a cost of "7.2 us per frame… compared to 322 us for UI + tessellation". `GlowConfiguration::partial_repaint` (off by default) uses EGL/GLX buffer age to scissor-clear and redraw only the changed region, and "reports only that part to the compositor" (presents with `eglSwapBuffersWithDamage`). It is glow-only, while the default renderer is wgpu. — [egui PR #8791](https://github.com/emilk/egui/pull/8791)
- Levien on egui: it "has to build and diff a tree each animation frame". Immediate mode "is good at the first 90%, but it makes the second 90% harder", especially widget identity, caching and layers. — [Linebender: next-100-guis](https://linebender.org/blog/next-100-guis/)
- **iced**: 0.14 added "Reactive rendering" (#2662), "Basic layer merging", "Primitive culling in column and row", and "Notification of window pre-presentation to windowing system" (#2849). Frame Clock was merged 2026-10-31 (#3527). — [iced CHANGELOG](https://github.com/iced-rs/iced/blob/master/CHANGELOG.md); [iced PR #3527](https://github.com/iced-rs/iced/pull/3527)
- **iced tiny-skia damage**: the software renderer draws per damage rectangle. Open issue #3576 (2026-12-10) shows it is inefficient: "a big quad that crosses k damage rectangles gets rasterized in full k times per frame… 9.8 Mpx get rasterized per frame while only 1.0 Mpx changes". Related open PRs fix tiny-skia text damage (#3486, #3384). — [iced issue #3576](https://github.com/iced-rs/iced/issues/3576)
- **Xilem/Masonry**: "Damage regions aren't currently implemented" (tracking issue #789, open since 2024-12-14, last updated 2026-02-11). The concerns listed are bug surface, complexity, and widgets painting outside their layout box. The plan is for Masonry, not users, to build damage from widget paint rects. — [xilem issue #789](https://github.com/linebender/xilem/issues/789)
- **Floem**: "Today every frame paints every view… the renderer rebuilds the whole scene." Open PR #1099 (2026-12-02) adds `paint_dirty`/`dirty_descendant` per view and renderer "fragments" that replay unchanged subtrees. It is opt-in, and no backend implements it yet. — [floem PR #1099](https://github.com/lapce/floem/pull/1099)
- **GPUI**: `cx.notify()` rebuilds the view's whole element tree and re-lays it out ("no diffing/VDOM"). On Windows the renderer uses DirectComposition. — [RCN audit: GPUI](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md)
- **Slint**: the in-house software renderer does "line-by-line partial rendering", which lets it run in under 300 kB RAM on MCUs such as the RP2040 and STM32H7. — [RCN audit: Slint](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/06-slint.md)
- **Compositor integration (Levien)**: "still unsolved". He cites the `subduction` library as progress "but not commonly integrated" and wants "a rich and high level interface" with polyfills. On layers: "using too many layers can actually slow things down", because allocation goes through system calls and costs RAM. Toolkits rely on hints like SwiftUI's `.drawingGroup()` or Flutter's `RepaintBoundary`. He also suggests precomputing static parts of a design. He references "A Critique of GPUI" for performance analysis. — [Linebender: next-100-guis](https://linebender.org/blog/next-100-guis/)

### Inferences
- No mainstream Rust GPU-rendered framework (Vello, wgpu, Skia or GPUI paths) currently ships damage-region rendering or reports damage to the OS compositor by default. The only damage-aware paths are software renderers (Slint SW, iced tiny-skia) and an unmerged egui GL PR.
- Retained compositor layers (CALayer / DirectComposition visuals / Wayland subsurfaces) as a first-class, cross-platform toolkit feature is an open niche, and Levien names it explicitly as missing.
- Power and idle cost: "reactive" redraw solves idle, but animations (spinners, cursors) still trigger full-window repaint in nearly all frameworks. egui's PR measures this directly.

### Gaps
- Freya's and Vizia's redraw strategies (whether Skia-side dirty rects or layer caching are used) were not verified this session.
- Makepad's draw-list caching / partial redraw behavior was not verified.
- Whether GPUI's Metal/DirectComposition paths use present-with-damage or layer-level caching: no primary source found.
- Slint FemtoVG/Skia (GPU) partial-rendering status: not verified (only the software renderer is confirmed).

## Q3. Text, accessibility (AccessKit), IME, multi-window support per framework

### Takeaway
Text is the most-consolidated layer: Parley/fontique is used by Xilem, Slint, Floem, Blitz and Bevy, cosmic-text by Iced and GPUI-Linux, harfrust shaping is nearly universal, and egui reached system-font/emoji parity in 0.37. AccessKit is the de facto a11y layer. However, real-world screen-reader success in the Aug 2026 hands-on survey was rare among custom-rendered Rust toolkits: only egui, Masonry/Xilem, Slint, and GPUI with GPUI Component passed. Mainline Iced still has no accessibility, nearly 6 years after the issue was opened.

### Cited Findings
- Text stacks (Jul 2026): iced uses cosmic-text Buffer (harfrust, swash); egui uses its in-house epaint galley with harfrust and skrifa + vello_cpu (no paragraph-level BiDi, issue #1016 open); GPUI uses CoreText / DirectWrite / cosmic-text with its own line layout; xilem/masonry use Parley with Vello; Slint uses Parley across all renderers; Blitz uses Parley + Stylo. The sample maintains "4 Rust-side text-layout approaches". — [RCN audit: ecosystem map](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)
- HarfRust (HarfBuzz's Rust port, 0.1.0 June 2025) was adopted by cosmic-text 0.15, Parley 0.6 and egui 0.35. Bevy 0.19 moved `bevy_text` from cosmic-text to Parley. Servo is adopting Vello for 2D canvas. — [RCN audit: Linebender](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/05-linebender.md)
- Levien: Parley is "a good solution" used by "the majority of new Rust UI toolkits", and Cosmic Text is "a viable alternative". AccessKit is "solid infrastructure" used by "most UI toolkits", but "there is a difference between a good integration and a box ticking exercise". Rich-text-editing accessibility and performance under a11y load still need work. Mobile IME works in `android-view` (swipe typing, CJK composition). — [Linebender: next-100-guis](https://linebender.org/blog/next-100-guis/)
- AccessKit itself is active: commit 2026-12-16 "Expose spelling and grammar errors on all platforms"; accesskit_winit 0.34.3 (2026-12-06). — [AccessKit GitHub](https://github.com/AccessKit/accesskit)

**Per-framework hands-on results (macOS, wybxc survey, Aug 22 2026, updated Aug 25), with other sources noted**

| Framework | IME | Screen reader / a11y | Text notes |
|---|---|---|---|
| egui | works | works ("first [wgpu framework] to offer good accessibility support") | system fonts/emoji since 0.37 ([release](https://github.com/emilk/egui/releases/tag/0.37.0)) |
| Masonry | works | works ("only egui has reached this level" so far) | default font lacks CJK; configurable |
| Xilem | works | works | CJK broken in text input because the Masonry font setting is not exposed |
| Slint | works | works (winner's circle) | AccessKit on winit backend ([RCN](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/06-slint.md)) |
| GPUI (raw) | "basically works" but a **panic** (out-of-bounds) after composer delete/retype | did not work | no built-in text input; a 780-line example had to be copied |
| GPUI + GPUI Component | works | works, but only for text via the `text!` macro | — |
| Iced | works | **does not work** | — |
| Floem | **broken** (cannot switch input methods) | does not work | — |
| Freya | works | does not work | — |
| Vizia | works | **crashes** (stale a11y info → out-of-bounds) | — |
| Makepad | partial (no composer display) | does not work | — |
| Ribir | works | does not work | — |
| GTK4 / Relm4 | works | did not work on macOS | — |
| Dioxus (webview) / Tauri | webview-native | webview-native | — |

Source for the table unless noted: [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/). The survey's conclusion: "In the winners' circle are slint and egui (edit on 2026-08-25: and GPUI Component)… they also provide solid support for IME and accessibility."

- **Iced a11y**: AccessKit is "NOT integrated in stable iced". Issue #552 has been open since 2020-10-05. PR #1849 (System76's @wash2, 2023) is still open, as is draft PR #3111. PR #3281 was closed unmerged on 2026-03-14 by hecrj: "Thanks! But I'll work on this myself." — [RCN audit: iced](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/01-iced.md). As of 2026-12-17 the only new item is an open docs PR, "Document current accessibility support" (#3577, 2026-12-11), which distinguishes keyboard focus from screen-reader integration. — [iced PR #3577](https://github.com/iced-rs/iced/pull/3577). Levien: mainline Iced "does not yet support" accessibility. — [Linebender](https://linebender.org/blog/next-100-guis/)
- **GPUI a11y**: nothing in 0.2.2. AccessKit was merged into gpui main on 2026-05-27 (PR #56065), but Zed itself opts out. Zed issue #41138 ("Windows: Screen reader accessibility missing completely") was open as of July 2026. — [RCN audit: GPUI](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md). GPUI Kit 1.0 says "Many components gain accessibility names, roles, states and keyboard support." — [GPUI Kit v1.0.0](https://github.com/longbridge/gpui-kit/releases/tag/v1.0.0)
- **Iced IME**: input method support landed in 0.14 (#2777), along with variable preedit text size (#2790). — [iced CHANGELOG](https://github.com/iced-rs/iced/blob/master/CHANGELOG.md)
- **Multi-window**: egui has viewports (`ViewportInfo`). Masonry added in-window "subwindows" (overlays), not OS windows. winit 0.31 beta adds dialog/modal window types and Wayland parent-child relationships. Floem added `AppConfig::activate` for windows that open without focus (#1232). — [egui 0.38](https://github.com/emilk/egui/releases/tag/0.38.0); [Xilem 0.5](https://github.com/linebender/xilem/releases/tag/v0.5.0); [winit beta.5](https://github.com/rust-windowing/winit/releases/tag/v0.31.0-beta.5); [floem PRs](https://github.com/lapce/floem/pulls?q=is%3Apr+is%3Amerged)

### Inferences
- Text shaping and layout are close to "solved and shared", so they are not a differentiator for a new framework. AccessKit plumbing is available, but *working* screen-reader integration is still a quality gap in most custom-drawn toolkits.
- IME robustness (composition display, candidate-window positioning, CJK fonts by default) still fails in several frameworks (Floem, Makepad, Blinc, Ply, GPUI crash). It is a recurring weak spot.
- Rich-text *editing*, as opposed to display, plus its accessibility, is under-served; Levien names it, and GPUI shipped no built-in text input until GPUI Kit.

### Gaps
- Multi-window (true multiple OS windows) support status was not verified per framework for Iced (has `multi_window` historically), Slint, Freya, Vizia, Makepad or Blitz.
- The survey is macOS-only and single-author. Linux/Windows a11y/IME results may differ (e.g., GTK4 a11y on Linux likely better than on macOS; unverified).
- Freya/Vizia/Floem AccessKit integration status at the code level was not checked.

## Q4. Recurring pain points reported by users and maintainers

### Takeaway
The pain points are consistent: fragmentation with no "boring default", 0.x churn and examples that don't match the crates.io release, weak IME/accessibility in custom-drawn toolkits, Elm/immediate-mode ergonomic limits at scale, closure/borrow friction in reactive APIs, missing compositor integration and mobile fidelity, and Slint's licensing perception. AI coding agents are now changing both how frameworks are evaluated and why interest is growing.

### Cited Findings
- "Rust has plenty of promising GUI projects, but the ecosystem has not yet converged on a universally accepted, boring choice." — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Version/example drift: GPUI examples "wouldn't compile when used with the version of GPUI from crates.io", and its tags follow Zed version numbers. Makepad examples don't match crates.io. Blinc docs are "already outdated". Cushy's README comment is still wrong a year later. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- GPUI 0.2.2 sat unreleased for more than 13 months while main "diverged massively" (wgpu renderer, AccessKit, crate split), forcing git dependencies. That was resolved by 0.3.0 on 2026-12-09. — [RCN audit: GPUI](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md); [Zed blog](https://zed.dev/blog/gpui-own-repository)
- Elm Architecture friction: "if you have to put all that [component-internal] state into the global state as well, the abstraction leak problem becomes quite" severe. Iced docs discoverability is poor because widgets are generic. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Composition difficulty across tuple, imperative and macro approaches: "GUI is a discipline of composition… To compose values of different types together, some non-trivial design is always required". KAS has heavy type friction; Ribir's macro syntax is obscure. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Immediate mode limits (Levien): "good at the first 90%, but it makes the second 90% harder". — [Linebender](https://linebender.org/blog/next-100-guis/)
- Web-standards cost: "DOM is slow and memory-intensive". The web lacks a good virtualized-list model. Levien suggests a curated CSS subset and "a lighter weight tree representation with a bulk mutation interface". — [Linebender](https://linebender.org/blog/next-100-guis/)
- Mobile: gesture recognition, scroll dynamics and IME are "not yet fully solved". On iOS, custom toolkits "won't quite seem right" with Liquid Glass. The viable path is native UI plus Rust business logic (1Password, Discord "Phoenix" cited). — [Linebender](https://linebender.org/blog/next-100-guis/)
- Fragmentation counts (Jul 2026): 4 text-layout stacks, "at least six framework-side renderer families", and three windowing layers (winit, tao, GPUI's own). Several shared crates have "highly concentrated recent authorship". — [RCN audit: ecosystem map](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)
- Duplication example: iced maintains `cryoglyph`, a glyphon fork. Tauri's tao fork of winit is diverging. — [RCN audit: iced](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/01-iced.md)
- Maintainer gatekeeping and slow merges: iced a11y PRs open for 3+ years, and a contributor PR was closed with "I'll work on this myself". — [RCN audit: iced](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/01-iced.md)
- Slint's "semi-commercial open-source licensing model similar to Qt's" may suppress uptake. — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- Burnout/exit: the Maycoon author quit, saying "Rust simply is not a good fit to make a UI framework." — [wybxc survey](https://blog.wybxc.cc/blog/rust-gui-survey-2026/)
- AI angle: the Zed blog says agents made Rust much easier to write ("that changed with Opus 4.5 and newer models"). Levien: "Rust is rapidly becoming the language for AI rewrites" but there is no consensus for the UI layer, and he warns "Work with upstream but don't spam them with slop PRs." Frameworks are adding agent tooling: GPUI `AGENTS.md`/skills, `floem_mcp`, GPUI Kit `driver` for scripted windows, Makepad "AI-accelerated". — [Zed blog](https://zed.dev/blog/gpui-own-repository); [Linebender](https://linebender.org/blog/next-100-guis/); [floem PRs](https://github.com/lapce/floem/pulls?q=is%3Apr+is%3Amerged); [GPUI Kit 1.0](https://github.com/longbridge/gpui-kit/releases/tag/v1.0.0)
- Community reaction: HN commenter: "As an industry, I'd rather see 3 healthy competitors rather than 100 or 1." On r/rust, u/berrita000 argued that Electron/Tauri show performance isn't the deciding factor. — Search-summary of [HN thread 50593737](https://news.ycombinator.com/item?id=50593737) (not fetched directly; treat as secondary)

### Inferences
- The field is saturated with *new reactive toolkits* (around 20 since 2022) and thin on *finishing work*: stable APIs, robust IME, real a11y integration, damage/compositor integration, rich-text editing, mobile fidelity and designer tooling. Slint is the main player in designer tooling (Figma plugin, live preview, visual editor).
- "Agent-friendliness" (MCP hooks, scripted drivers, AGENTS.md, deterministic headless testing such as Masonry with Vello CPU or iced headless/E2E) is emerging in 2026 as a new competitive axis.

### Gaps
- No formal 2026 "Rust GUI survey" with quantitative user results (in the style of the Rust Annual Survey) was found. The wybxc survey is a single-author qualitative review.
- areweguiyet.com was not fetched directly this session; its listing count and recent additions are unverified.
- The HN/Reddit discussion on Levien's post was seen only via search snippets.
- "A Critique of GPUI" (referenced by Levien) was not located or read.

## Q5. What was announced or landed in 2025–2026 (timeline)

### Takeaway
The headline 2026 developments, in order: Zed's Linux renderer moving to wgpu (Feb), egui's wgpu default and new text stack (0.34–0.35), GPUI AccessKit (May), Slint 1.14–1.19 (Parley unification, editions), Xilem 0.4 and 0.5, Freya leaving Dioxus (0.5), Dioxus 0.8 alphas with Blitz 0.3 betas, Levien's "next 100 GUIs" (Nov 21), GPUI going standalone at 0.3.0 (Dec 9), and GPUI Kit 1.0 (Dec 14). Iced 0.14 (Dec 2025) remains the latest Iced, and winit 0.31 remains in beta.

### Cited Findings
- 2025-05-10 Xilem 0.3; 2025-10-29 Xilem 0.4; 2026-12-03 Xilem/Masonry 0.5. — [crates.io xilem](https://crates.io/crates/xilem); [release](https://github.com/linebender/xilem/releases/tag/v0.5.0)
- 2025-05-13 Makepad 1.0 (makepad-widgets). — [crates.io](https://crates.io/crates/makepad-widgets)
- 2025-06 HarfRust 0.1.0. — [RCN audit](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md)
- 2025-10 Slint 1.14 unifies on Parley/fontique; Raph Levien moves from Google to Canva. — [RCN audit: Linebender](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/05-linebender.md)
- 2025-10-22 gpui 0.2.2 (the last monorepo release). — [crates.io gpui](https://crates.io/crates/gpui)
- 2025-11-16 winit 0.31.0-beta.2; beta.5 on 2026-12-08, still no stable 0.31. — [RCN audit](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/00-ecosystem-map.md); [winit release](https://github.com/rust-windowing/winit/releases/tag/v0.31.0-beta.5)
- 2025-12-07 Iced 0.14 (reactive rendering, IME, hot reload, time-travel debugging, E2E testing). — [iced CHANGELOG](https://github.com/iced-rs/iced/blob/master/CHANGELOG.md)
- 2026-02-13 Zed/GPUI Linux renderer moves from blade to wgpu (PR #46758). — [RCN audit: GPUI](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md)
- 2026 egui 0.34 (wgpu default, skrifa + vello_cpu text, AccessKit core dep) and 0.35 (harfrust, PR merged 2026-04-06). — [RCN audit: egui](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/02-egui.md)
- 2026-04-21 Ribir's last alpha; the project has been inactive since. — [GitHub](https://github.com/RibirX/Ribir)
- 2026-05-27 AccessKit merged into GPUI main (PR #56065). — [RCN audit: GPUI](https://github.com/GoldStrikeArch/rust-gui-desktop-ecosystem-state/blob/main/report/03-gpui.md)
- 2026-10-15 egui 0.37 (system fonts/emoji, theming plugins); 2026-12-01 egui 0.38 (EmbeddedView/webview). — [0.37](https://github.com/emilk/egui/releases/tag/0.37.0), [0.38](https://github.com/emilk/egui/releases/tag/0.38.0)
- 2026-11-05 Freya 0.5 (own model, independent of Dioxus); 0.6 alphas from 2026-11-15. — [Freya releases](https://github.com/freya-rs/freya/releases)
- 2026-11-16 Slint 1.19. — [Slint blog](https://slint.dev/blog/slint-1.19-released)
- 2026-10 to 11 Dioxus 0.8.0-alpha.1–4; Blitz 0.3.0-beta.1–7 (beta.7 on 2026-12-09). — [crates.io dioxus](https://crates.io/crates/dioxus); [crates.io blitz](https://crates.io/crates/blitz)
- 2026-11-21 Levien, "Advice for the next 100 Rust GUIs" (follow-up to the July 2022 "next dozen"). — [Linebender](https://linebender.org/blog/next-100-guis/)
- 2026-12-09 GPUI gets its own repo and ships 0.3.0 on crates.io, gpui.rs docs, a WASM port and Apache-2.0 licensing. — [Zed blog](https://zed.dev/blog/gpui-own-repository)
- 2026-12-12 Vizia 0.5.0. — [release](https://github.com/vizia/vizia/releases/tag/0.5.0)
- 2026-12-13 Tauri 3.0.0-alpha.7 (Tauri 2.13.1 stable on 2026-12-12). — [crates.io tauri](https://crates.io/crates/tauri)
- 2026-12-14 GPUI Kit 1.0.0. — [release](https://github.com/longbridge/gpui-kit/releases/tag/v1.0.0)
- Dec 2026 (unreleased): an iced `vello_cpu` renderer in progress; egui glow partial repaint PR; Floem retained-paint PR. — [iced #3586](https://github.com/iced-rs/iced/pull/3586); [egui #8791](https://github.com/emilk/egui/pull/8791); [floem #1099](https://github.com/lapce/floem/pull/1099)
- Infra cadence: wgpu has had a roughly quarterly major cadence (30.0 on 2026-07-01, 31.0 on 2026-12-04). Vello went from 0.9 (May 2026) to 0.12.1 (Dec 2026), and Vello sparse-strips v0.5.0 also shipped on 2026-12-07. — [crates.io wgpu](https://crates.io/crates/wgpu); [vello releases](https://github.com/linebender/vello/releases)

### Inferences
- The Vello CPU/hybrid ("sparse strips") line is gaining adopters as a shared renderer: Masonry tests, egui glyph rasterization, iced's new vello_cpu backend and Blitz's Vello Hybrid default. This points to a 2027 convergence on Vello-family rendering among non-GPUI toolkits.
- GPUI is building a parallel, vertically integrated ecosystem (own platform layer, renderer, executor, plus GPUI Kit) that does not share Linebender's renderer. The field may bifurcate into a "Linebender/winit/wgpu commons" and a "GPUI island".

### Gaps
- Whether Xilem shipped the promised "more impactful release before the end of the year" after 0.5.0 (none was visible on 2026-12-17).
- Whether Iced 0.15 is scheduled: no announcement found.
- Dioxus 0.7's original release date and "native" announcement details were not fetched (0.7.x is current stable; 0.7 introduced experimental Blitz-powered native rendering per survey commenters).
