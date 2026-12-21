# Rust-on-Windows ecosystem and prior art for a zax Windows 11 backend (state as of 2026-12-21)

Scope: crates and versions, COM bindings, how GPUI/Zed, winit, wgpu, makepad, Slint, Xilem/vello, Chromium, Firefox and Flutter present on Windows, naga's HLSL output, and building/testing for Windows from Linux. Versions come from the crates.io API, queried 2026-12-21. Sources older than 2024 are marked **[older]**.

## 1. windows-rs: versions, direction, COM ergonomics, build cost, alternatives

### Takeaway
windows-rs moved to one shared version for all crates at **101** (2026-11-30). Kenny Kerr now says the large `windows` umbrella crate is "not the preferred default": use the focused crates plus **windows-bindgen**, which generates only the APIs you name. The case is strongest for libraries. For zax, the cleanest long-term option is a bindgen-generated module (D3D11/DXGI/DComp/Win32 UI/IMM). `windows` 0.101 with a few features is an acceptable shortcut while prototyping. `winapi` is dead (last release 0.3.9, 2020).

### Cited Findings
- **Current versions (crates.io, 2026-12-21):** `windows` 0.101.0, `windows-sys` 0.101.0, `windows-core` 0.101.0, `windows-result` 0.101.0, `windows-numerics` 0.101.0, `windows-implement` 0.101.0, `windows-interface` 0.101.0, `windows-strings` 0.101.0, `windows-link` 0.101.0, `windows-collections` 0.101.0, `windows-future` 0.101.0 (all published 2026-11-30); `windows-bindgen` 0.104.0 (2026-12-12). `winapi` is still at 0.3.9 (2020-06-26) — [crates.io API](https://crates.io/api/v1/crates/windows)
- **History of the `windows` crate:** 0.58.0 (2024-07-03), 0.59.0 (2025-01-07), 0.60.0 (2025-02-21), 0.61.0–0.61.3 (2025-03 to 2025-06), 0.62.0 (2025-09-04), 0.62.2 (2025-10-06), then **0.101.0 (2026-11-30)**. MSRV went 1.70 → 1.74 → 1.82 → **1.85** in 0.101. The packaged crate is about 9.4 MB, with 674 cargo features in 0.101 — [crates.io versions API](https://crates.io/api/v1/crates/windows/versions)
- **Release 101 (2026-11-30):** "All crates now share the same version." `windows` and `windows-sys` keep the previous metadata baseline, and newer header-generated metadata ships in `windows-default`. Notable changes:
  - `windows-core` adds `init_sta`, `create_instance` and borrowed `as_interface`, and fixes COM/array/downcast ownership. `Weak` is no longer `Send`/`Sync`.
  - **`windows-implement`: "COM implementations now require `'static + Send + Sync`"**.
  - `VARIANT`/`PROPVARIANT` no longer clear themselves on drop.
  - `windows-bindgen` has "One filtering model for namespaces, types, and members. Defaults to flat, minimal bindings in `OUT_DIR`; use `.full()` for higher-level wrappers."
  
  The same release adds new crates: `windows-window`, `windows-text` (DirectWrite layout, hit testing, glyph runs), `windows-composition`, `windows-canvas` and `windows-reactor` (preview). — [windows-rs release 101](https://github.com/microsoft/windows-rs/releases/tag/101)
- PR #4886 ("`windows` remove animation and composition APIs") drops the WinRT Windows.UI.Composition and UI Animation APIs from the umbrella crate in favour of `windows-composition` and `windows-animation`. Win32 **DirectComposition** is a separate namespace. The 0.101 feature list still includes `Win32_Graphics_DirectComposition`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Direct3D12`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_Graphics_Direct3D_Fxc`, `Win32_Graphics_Dwm`, `Win32_Graphics_CompositionSwapchain`, `Win32_UI_Input_Ime`, `Win32_UI_Input_Pointer`, `Win32_UI_TextServices`, `Win32_Graphics_DirectManipulation` and `Win32_Graphics_DirectWrite` — [PR #4886](https://github.com/microsoft/windows-rs/pull/4886); [crates.io windows 0.101.0 features](https://crates.io/api/v1/crates/windows/0.101.0)
- **Release cadence:** releases are tagged as plain numbers. Tag 71 (2025-10-06) was a small fix release, but `windows-bindgen` took a breaking bump for a new rustfmt warning. Tag 72 (2026-01-08) was bindgen only (0.66.0). Tag 73 (2026-02-17) was `windows-metadata` only. Tag 74 (2026-09-03) was mostly `windows-rdl`. Tag 101 (2026-11-30) was the unified release. Since 0.61 (2025-01), "tag/release names no longer map directly to the crate versions" — [windows-rs releases](https://github.com/microsoft/windows-rs/releases)
- **Microsoft's stated direction (issue #5246, Kenny Kerr, 2026-10-29):** `windows` is not deprecated, but its "very large API surface takes longer to validate and publish". Kerr recommends preferring the focused crates and **using windows-bindgen for anything else**, "especially for reusable libraries". `windows` remains a convenience for binaries but "isn't the preferred default". The issue author notes that staying on `windows` pins you to an old `windows-core` — [windows-rs #5246](https://github.com/microsoft/windows-rs/issues/5246)
- docs.rs for windows 0.101 says: "Prefer a focused crate when one covers the task… windows-bindgen to generate project-specific bindings" — [docs.rs windows](https://docs.rs/crate/windows/latest)
- PR #4479 (May 2026) gave bindgen **method-level filtering** and mixed allow/deny lists with vtable demotion, so a project can generate only the exact COM surface it needs. (This comes from a search summary; the PR is titled "Windows Reactor", so check it before relying on it.) — [windows-rs PR #4479](https://github.com/microsoft/windows-rs/pull/4479)
- **Build cost:** Kerr's explanation is that the most expensive part of the `windows` crate is compiling function bodies, and COM vtable calls need extra codegen in Rust. That is why `windows-sys` exists — [Kenny Kerr, Standalone code generation **[older, 0.52-era]**](https://kennykerr.ca/rust-getting-started/standalone-code-generation.html). One concrete measurement: `windows-sys` alone took 0.7–0.8 s on a desktop and 1.2–1.7 s on a laptop, about 10–15% of a clean debug build of a clap hello-world. That issue proposed committing bindgen output instead — [rust-cli/anstyle #196](https://github.com/rust-cli/anstyle/issues/196). Rust's own `std` uses windows-bindgen-generated bindings instead of the crate — [rust-lang/rust PR #110152](https://github.com/rust-lang/rust/pull/110152)
- On the Rust forum, a user relays the maintainer's suggested workflows: a separate unpublished bin crate in the repo that regenerates bindings on demand, or, for binary crates, running bindgen in build.rs — [users.rust-lang.org "Custom ffi bindings(?)"](https://users.rust-lang.org/t/custom-ffi-bindings/142323)
- **`windows-link`** (introduced in release 0.62/Feb 2025) "is the evolution of the older `windows-targets` crate but is substantially simpler… thanks to advances in the Rust compiler". The upshot is raw-dylib linking with no import-lib crates. 0.62 also split out `windows-collections` and `windows-future` — [windows-rs release 0.62.0](https://github.com/microsoft/windows-rs/releases/tag/0.62.0)

### Inferences
- zax wants no dynamic dispatch and a minimal footprint, so the natural fit is **windows-bindgen output committed to the repo** (or generated in build.rs), filtered to the needed D3D11, DXGI 1.6, DComp, DWM, Win32 window, IMM32/TSF and DirectManipulation APIs, plus `windows-core` for COM `Interface`/refcounting. This avoids the umbrella crate's release lag and its 9.4 MB package and long feature list. Expect breaking churn between windows-rs releases: 0.58 → 0.62 → 0.101 all broke APIs. Committed bindings insulate zax from that churn.
- The new `'static + Send + Sync` requirement on `#[implement]` matters if zax implements COM interfaces itself, for example `ITfContextOwner`/`ITfTextStoreACP2` for TSF, `IDirectManipulationViewportEventHandler`, or `IDropTarget`. Single-threaded UI state behind `Rc<RefCell>` will not satisfy it. Plan on thin `Send + Sync` COM shims that post messages to the UI thread, or hand-write vtables.

### Gaps
- I could not measure compile time for `windows` 0.101 with about 10 Graphics/UI features enabled. No 2025–2026 benchmark turned up, so measure it locally with `cargo build --timings`.

## 2. Zed / GPUI Windows backend

### Takeaway
Zed **abandoned Vulkan (blade) on Windows for a native Direct3D 11 renderer** in PR #34374 (merged 2025-07-30). It presents through a **DXGI flip-sequential swapchain created for composition, attached to a DirectComposition visual**, with an HWND swapchain only as an opt-out. Frame pacing uses a **separate vsync thread that blocks on `DwmFlush`** while the app calls `Present(0, 0)`. Zed tried `DCompositionWaitForCompositorClock` twice and backed it out twice because of bugs. IME is **IMM32**, not TSF. Touchpad scrolling uses **DirectManipulation**. Shaders are hand-written HLSL compiled with **fxc** to SM 4.1 at build time. On Linux, Zed replaced blade with wgpu in 2026.

### Cited Findings
- **PR #34374 "windows: Port to DirectX 11" (JunkuiZhang, merged 2025-07-30):** "Compared to the current Vulkan implementation… Fewer weird bugs, Better hardware compatibility, VSync support, More accurate colors, Lower memory usage, Graceful handling of device loss". It closed issues #16713, #19739, #33191, #26692, #17374, #35077, #35205 and #35262. A TODO in the PR said "The message loop is using too much CPU when the app is idle" — [zed PR #34374](https://github.com/zed-industries/zed/pull/34374)
- **PR #35969 "windows: Fix message loop using too much CPU" (merged 2025-08-12):** "I wanted to use DirectX to handle vsync, after all, that's how 99% of Windows apps do it. But after discussing with @maxbrunsfeld, we decided to stick with the original vsync approach given gpui's architecture… no noticeable performance difference… this PR's method… doesn't block the main thread while waiting for vsync." It used a newer API instead of `DwmFlush` on Win11 "since Chrome's tests have shown that `DwmFlush` has some problems", and **removed `MsgWaitForMultipleObjects`** — [zed PR #35969](https://github.com/zed-industries/zed/pull/35969)
- **PR #39913 "Use `DwmFlush` unconditionally for Windows vsync" (merged 2025-10-13):** "I'm still experiencing bugs with the `DCompositionWaitForCompositorClock` API. Let's back out… `DwmFlush` does various things that aren't just waiting for VSync, so it's not ideal" — [zed PR #39913](https://github.com/zed-industries/zed/pull/39913). An earlier attempt, PR #11555 (2024-05), reported that with `DCompositionWaitForCompositorClock` "Zed unresponsive after every time windows wake up from sleep" — [zed PR #11555](https://github.com/zed-industries/zed/pull/11555)
- **Current vsync code** (`gpui_platform_windows/src/vsync.rs`) uses `DwmFlush` with `DwmGetCompositionTimingInfo` for the interval. Its comment says: "DwmFlush and DCompositionWaitForCompositorClock returns very early instead of waiting until vblank when the monitor goes to sleep or is unplugged (nothing to present due to desktop occlusion). We use 1ms as a threshold… and fallback to Sleep()" — [gpui vsync.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_platform_windows/src/vsync.rs)
- **Current renderer** (`gpui_renderer_d3d11/src/directx_renderer.rs`; extracted into its own crate by PR #67885, 2026-12-05):
  - Default path: `CreateSwapChainForComposition` with `DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`, `DXGI_ALPHA_MODE_PREMULTIPLIED`, `BufferCount = 3` and "Composition SwapChains only support the DXGI_SCALING_STRETCH". The swapchain is attached via `DCompositionCreateDevice(dxgi_device)` → `IDCompositionTarget` → `IDCompositionVisual`.
  - Opt-out via env `GPUI_DISABLE_DIRECT_COMPOSITION`: `CreateSwapChainForHwnd`, FLIP_SEQUENTIAL, `ALPHA_MODE_IGNORE`.
  - Present is `swap_chain.Present(0, DXGI_PRESENT(0))`, with no `Present1` dirty rects.
  - Feature levels 11_1, 11_0 and 10_1 are accepted. Device-lost recovery is implemented.
  
  — [gpui directx_renderer.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_renderer_d3d11/src/directx_renderer.rs); [zed PR #67885](https://github.com/zed-industries/zed/pull/67885)
- **Shaders:** `build.rs` compiles HLSL with **`fxc.exe` using profile `{vs,ps}_4_1`** (`/O3` in release, `/Od /Zi` in debug). "On Windows they are compiled with `fxc.exe`. Other hosts (e.g. cross-compiling with `cargo-xwin`) have no `fxc.exe`, so set `GPUI_SHADERS_DIR`". `GPUI_FXC_PATH` overrides the compiler location, and debug builds on non-Windows hosts can skip compilation — [gpui_renderer_d3d11 build.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_renderer_d3d11/build.rs)
- **Touchpad:** `window/direct_manipulation.rs` creates `IDirectManipulationManager` and a viewport "only for gesture recognition, not for visual output". It handles `DM_POINTERHITTEST`, and `WM_MOUSEWHEEL`/`WM_MOUSEHWHEEL` remain for mice — [gpui direct_manipulation.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_platform_windows/src/window/direct_manipulation.rs); [gpui events.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_platform_windows/src/window/events.rs)
- **IME:** `events.rs` uses IMM32 (`ImmGetContext`, `ImmGetCompositionStringW`, `ImmSetCompositionWindow`, `ImmSetCandidateWindow`, `ImmAssociateContextEx`, `ImmNotifyIME`) on `WM_IME_STARTCOMPOSITION`/`WM_IME_COMPOSITION`. I found no TSF usage — [gpui events.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_platform_windows/src/window/events.rs)
- **IME bugs after the Windows beta (2025-08 to 2025-11):**
  - #36736 IME backspace intercepted by the editor
  - #39991 Tab accepting an AI suggestion during IME
  - #41223 KeyUp not sent to IME
  - #41766 Vim `jj` binding eats `j` from Chinese IME
  - #41881 freeze committing raw English via Sogou
  - #42201 Japanese MS-IME typed key not shown
  - #59882 (2026-06) Chinese IME intermittently fails
  
  — [zed issues, platform:windows label search](https://github.com/zed-industries/zed/issues?q=label%3Aplatform%3Awindows+IME)
- **Other Windows work:**
  - PR #63012 (2026-08) render_to_image for headless capture
  - PR #60124 (2026-07) "Harden DirectWrite and DirectX text rendering"
  - PR #55878 (2026-05) atlas panic after GPU device recovery
  - PR #37167 (2025-09) perceptual gamma/contrast correction
  - PR #9843 (2024-03) MinGW toolchain support
  - PR #8921 (2024-03) "more frequent frame requests"
  
  — [zed PR search "directx"](https://github.com/zed-industries/zed/pulls?q=directx)
- **Linux renderer:** PR #46758 (merged 2026-02-13) "Remove blade, reimplement linux renderer with wgpu", because "The blade graphics library is a mess and causes several issues". GPUI now lives in its own repo (PR #68052, 2026-12-09) and uses wgpu/naga 31.0.1 (PR #67966) — [zed PR #46758](https://github.com/zed-industries/zed/pull/46758); [zed PR #68052](https://github.com/zed-industries/zed/pull/68052)
- **Zed blog** "Zed for Windows: What's Taking So Long?!" explains that the Vulkan dependency kept Zed from running on some machines. D3D11 is guaranteed (including in VMs) and cut memory use. Direct2D text broke RenderDoc, so Zed now uses DirectWrite with its own rendering — [zed.dev blog](https://zed.dev/blog/windows-progress-report). The Register adds that blade had ARM64 problems, and Zed now maintains MSL, WGSL and HLSL shader copies — [The Register, 2025-08-22](https://www.theregister.com/2025/08/22/everything_is_different_on_windows/)

### Inferences
- Zed is the closest prior art to zax's planned design: D3D11, flip swapchain, DComp visual, fxc-compiled SM4/5 shaders, IMM32 and DirectManipulation. Zed does **not** use the frame-latency waitable object, `Present1` dirty rects, or compositor-clock pacing. Those are where zax could go further on power and latency.
- Zed's two failed attempts at `DCompositionWaitForCompositorClock` (2024-05, 2025-10) are a concrete warning. If zax uses it, keep the `DwmFlush`/`Sleep` fallback and test sleep/resume and monitor-off cases.
- A dedicated vsync thread that runs continuously costs power when idle. Zed's comment mentions that the "vsync thread becomes non-idle", which implies the thread can park. zax should block that thread entirely when there is no damage.

### Gaps
- I did not find who wrote GPUI's DirectManipulation integration, or when.
- No power or idle-wakeup measurements of Zed on Windows turned up.

## 3. winit Windows backend (0.30.x / 0.31 beta)

### Takeaway
winit's Win32 backend uses **IMM32 only** for IME. It maps **all wheel input to `LineDelta` from `WHEEL_DELTA`**, so precision-touchpad pixel scrolling and gestures are missing, and open issues track this. The event loop waits with `MsgWaitForMultipleObjectsEx` and a high-resolution waitable timer. Stable is 0.30.13. 0.31 is in beta and splits the backends into crates (`winit-win32` uses `windows-sys` 0.61). For zax, winit shows what to avoid on input fidelity rather than what to depend on.

### Cited Findings
- **Versions:** `winit` 0.30.13 (crates.io, updated 2026-12-08) — [crates.io winit](https://crates.io/crates/winit). 0.31.0-beta.4 is dated 2026-10-24. The 0.31 milestone "is the version where the backend split will take place", with no due date — [winit milestones](https://github.com/rust-windowing/winit/milestones); [winit PR #4794 beta.4](https://github.com/rust-windowing/winit/pull/4794); [xilem #1874](https://github.com/linebender/xilem/issues/1874)
- **0.31 changes relevant to Windows:**
  - `winit-win32` uses windows-sys 0.61.
  - beta.4 fixes UTF-16 IME cursor offsets around surrogate pairs and adds clipboard via the data-transfer API.
  - beta.3 fixed the IME `WM_IME_SETCONTEXT` lparam (#3893).
  - beta.1 added a Pen/Pointer event, `request_ime_update`, `Ime::DeleteSurrounding` and `ImeHints`.
  - `ActiveEventLoop`/`Window` became traits (`Box<dyn Window>`), and MSRV is 1.85.
  
  — [winit 0.31.0-beta.1 release](https://github.com/rust-windowing/winit/releases/tag/v0.31.0-beta.1); [winit PR #4678 beta.3](https://github.com/rust-windowing/winit/pull/4678)
- **Source (master, `winit-win32/src`):**
  - `ime.rs` uses only `ImmGetContext`, `ImmGetCompositionStringW`, `ImmSetCompositionWindow`, `ImmSetCandidateWindow`, `ImmAssociateContextEx` and `ImmReleaseContext`.
  - The event loop uses `MsgWaitForMultipleObjectsEx` plus `CreateWaitableTimerExW(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION)` for `WaitUntil`.
  - Wheel deltas are `-(value)/WHEEL_DELTA`, i.e. line units.
  - The thread-message-target window proc calls `RedrawWindow(…, RDW_INTERNALPAINT)` on every non-`WM_PAINT` message.
  
  — [winit-win32 event_loop.rs](https://github.com/rust-windowing/winit/blob/master/winit-win32/src/event_loop.rs); [winit-win32 ime.rs](https://github.com/rust-windowing/winit/blob/master/winit-win32/src/ime.rs)
- **Open touchpad issues:**
  - #4602 "Windows touchpad gestures support" (2026-06)
  - #4548 "distinguish if wheel event from Touchpad or MouseWheel" (2026-03)
  - #4315 "Distinguish between mouse and trackpad MouseWheel events" (2025-07)
  - #4875 "in mouse-in-pointer mode the mouse is reported as touch" (2026-12)
  - #3705 "Pinching on touchpad fires Ctrl key press event" (2024-05)
  
  — [winit issues search "touchpad"](https://github.com/rust-windowing/winit/issues?q=touchpad)

### Inferences
- Precision touchpads on Windows send synthesized `WM_MOUSEWHEEL` with small deltas. They also emit a Ctrl+wheel pinch, which is the root cause of #3705. Smooth pixel scrolling with phases needs DirectManipulation, as GPUI does, or `WM_POINTER` with `EnableMouseInPointer`. This should be a design item for zax, not an afterthought.
- winit is IMM32-only and has no DirectManipulation, so writing zax's own Win32 layer (as zax already does for Wayland) costs little relative to winit and gains input fidelity.

### Gaps
- I found no winit-specific reports on idle power or latency on Windows. I also did not verify whether winit's `RDW_INTERNALPAINT` pattern causes extra wakeups.

## 4. Other Rust toolkits and wgpu on Windows

### Takeaway
Most Rust toolkits reach Windows through wgpu. That means DX12 or Vulkan, often with FXC for DX12 shaders unless DXC is available. wgpu gained a DirectComposition presentation path (`Dx12SwapchainKind::DxgiFromVisual`) in v27 (2025-10). As of v31 (2026-12), wgpu's new `present_with_damage` is **ignored on DX12**, so no wgpu toolkit gets DXGI dirty-rect present on Windows. makepad and Zed are the two Rust projects with native D3D11 backends.

### Cited Findings
- **Versions (crates.io, 2026-12-21):**

  | Crate | Version | Date |
  | --- | --- | --- |
  | wgpu, naga | 31.0.1 | 2026-12-05 |
  | slint | 1.19.1 | 2026-11-24 |
  | egui | 0.38.1 | 2026-12-15 |
  | iced | 0.14.0 | 2025-12-07 |
  | masonry | 0.5.0 | 2026-12-03 |
  | floem | 0.2.0 | 2024-11-14 (stale) |
  | makepad-platform | 1.0.0 | 2025-05-13 |

  — [crates.io API](https://crates.io/api/v1/crates/wgpu)
- **wgpu DComp (v27.0.0, 2025-10-01, PR #7550 by n1ght-hunter):**
  - "Builtin Support for DXGI swapchains on top of DirectComposition Visuals in DX12… can now support transparent windows… creates a single `IDCompositionVisual` over the entire window."
  - A custom tree can be supplied via `SurfaceTargetUnsafe::CompositionVisual`.
  - Enable it with `Dx12BackendOptions { presentation_system: Dx12SwapchainKind::DxgiFromVisual }` or env `WGPU_DX12_PRESENTATION_SYSTEM`.
  - RenderDoc does not support DComp.
  
  — [wgpu CHANGELOG](https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md); [wgpu PR #7550](https://github.com/gfx-rs/wgpu/pull/7550); [Dx12SwapchainKind docs](https://wgpu.rs/doc/wgpu/enum.Dx12SwapchainKind.html)
- **wgpu v31.0.0 (2026-12-04):**
  - "Add `Queue::present_with_damage`… Implemented for Vulkan (`VK_KHR_incremental_present`) and EGL… **ignored elsewhere**" (#10152).
  - DX12 now presents "with `DXGI_PRESENT_RESTART` the first time after a swapchain is created or resized, discarding queued frames of the old size that DWM would otherwise show stretched" (#10548).
  - New `VulkanSwapchainKind::DxgiFromHwnd` presents Vulkan rendering through a D3D12 interop swapchain (#8388/#8125).
  
  — [wgpu CHANGELOG](https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md)
- **wgpu DX12 shader compiler:** `Dx12Compiler::Auto` (v28.0.0, 2025-12-17, #8882) uses "static or dynamic DXC if available, before falling back to FXC". Valid values are `fxc`, `dxc`, `dynamicdxc`, `staticdxc` and `auto` — [wgpu CHANGELOG](https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md). Vello issue #1991 reports a GPU hang (TDR) on DX12 with the "default `Dx12Compiler::Fxc`" on ~90k-path scenes (vello 0.11, wgpu 30.0.1) — [vello #1991](https://github.com/linebender/vello/issues/1991)
- **wgpu backend choice on Windows:** a DioxusLabs/anyrender issue says wgpu picks Vulkan by default on Windows. It reports Intel Vulkan drivers that "silently fail to flip" to DWM (white window) and proposes DX12-first — [anyrender #99](https://github.com/DioxusLabs/anyrender/issues/99). The older vello #371 is a minimize panic on Win11 in surface_configure **[older, 2023]** — [vello #371](https://github.com/linebender/vello/issues/371)
- **Masonry** "is built on Imaging (by default Vello and wgpu for 2D graphics)" — [xilem/masonry](https://github.com/linebender/xilem/tree/main/masonry)
- **Slint:**
  - Default is winit + FemtoVG (OpenGL), falling back to the software renderer. Skia (with a Direct3D path) is opt-in via `renderer-skia`. There is also `renderer-femtovg-wgpu` and an experimental `winit-vello`.
  - Transparent windows with femtovg-wgpu on Windows need Direct3D, "since most Vulkan drivers there only support opaque windows".
  
  — [Slint winit backend docs](https://docs.slint.dev/latest/docs/slint/guide/backends-and-renderers/backend_winit/); [Slint cargo features](https://docs.slint.dev/latest/docs/rust/slint/docs/cargo_features/)
- **makepad:**
  - Native **D3D11** backend. Its Rust shader DSL emits HLSL, which is compiled at runtime with `d3dcompiler_47.dll`.
  - PR #996 found `d3dcompiler_47.dll` at **76.76% of exclusive CPU samples** during a Robrix freeze, and added a disk DXBC cache keyed by FNV-1a hash in `%LOCALAPPDATA%\makepad\d3d11_shader_cache`.
  - PR #1190 adds opt-in DirectComposition windows (`WS_EX_NOREDIRECTIONBITMAP`, composition swapchains, extra visuals behind or in front of the UI). Follow-up #1198 adds device-removed handling.
  
  — [makepad PR #996](https://github.com/makepad/makepad/pull/996); [makepad PR #1190](https://github.com/makepad/makepad/pull/1190)
- **Raph Levien / Druid [older]:**
  - "Swapchains and frame pacing" (2021-10-22): with blocking sync and three buffers "latency is quite bad"; an example drops from ~37 ms to ~17 ms. A hardware overlay "has one frame less latency". `GetFrameStatistics` is used by latency-optimized games. "Windows 11… composition swapchain API… insight into whether there's a hardware overlay, ability to request presentation of a frame at a specific timestamp, and ability to revise frames in the queue" — [raphlinus.github.io, 2021](https://raphlinus.github.io/ui/graphics/gpu/2021/10/22/swapchain-frame-pacing.html)
  - The draft "How to think about the compositor in 2022": "compositor adds one frame of latency"; in Windows 11 the "Composition swapchain has a mode to bypass that". It references his "The compositor is evil" (2020) and argues for sending a layer tree with small deltas — [raphlinus.github.io issue #77](https://github.com/raphlinus/raphlinus.github.io/issues/77)

### Inferences
- If zax went through wgpu on Windows it would lose dirty-rect present (still unimplemented on DX12 as of v31) and its zero-dynamic-dispatch build discipline. A direct D3D11 + DXGI + DComp backend, as Zed and makepad did, is the path that keeps damage-only redraw all the way to `Present1`.
- makepad's runtime `D3DCompile` cost is the reason to **compile shaders ahead of time** (fxc/vkd3d/DXC at build time, embed bytecode), as GPUI does.

### Gaps
- I did not collect primary-source details on how egui (eframe: glow or wgpu) and iced (wgpu/tiny-skia) present on Windows, or on their idle and IME behaviour.
- I found no primary source on Xilem/Masonry's default wgpu backend choice on Windows.
- Floem's Windows story is unclear. Its last crates.io release is 2024-11, and development continues in git.

## 5. Browser and engine compositor lessons (Chromium, Firefox WebRender, Flutter)

### Takeaway
Both browsers settled on **DXGI flip swapchains inside DirectComposition visuals, `Present1` with dirty rects, and separate DComp visuals (overlay/MPO candidates) for video**. Chromium measured swapchains as clearly cheaper than `IDCompositionSurface` when there are no overlays: **2.28 W vs 3.12 W**, because opaque swapchains allow disabling alpha blending. Chromium's vsync on Win11 uses `DCompositionWaitForCompositorClock` with `DwmFlush` as the fallback. Microsoft's own guidance is flip model, DirectFlip/MPO, and the waitable object for 1-frame latency.

### Cited Findings
- **Chromium bug 40596968 (2019) [older]:** "IDCompositionSurface is less power efficient than swap chains… we use swap chain when there are no overlays". Measured ~1.5 W either way with overlays present, but without overlays "using a swap chain is significantly better (2.28 W vs 3.12 W) because it allows us to disable alpha blending" — [crbug 40596968](https://issues.chromium.org/issues/40596968)
- **Chromium code:** the root surface builds one dirty rect and passes it via `DXGI_PRESENT_PARAMETERS` to `Present1`. Tearing is allowed when supported. It waits for the GPU before committing the DComp tree, "or else the swapchain may flicker black when it's first presented" — [direct_composition_child_surface_win.cc](https://chromium.googlesource.com/chromium/src/+/53142d1dc10108c8fe742b55889ebe2c12f0fef4/ui/gl/direct_composition_child_surface_win.cc)
- **Chromium vsync:** on Windows 11 the vsync thread (`vsync_thread_win_dcomp.cc`) uses `DCompositionWaitForCompositorClock`, with dcomp.dll loaded at runtime via `GetProcAddress`. The older path uses `DwmFlush` — [direct_composition_support.cc](https://chromium.googlesource.com/chromium/src/+/HEAD/ui/gl/direct_composition_support.cc). Microsoft docs: the compositor clock provides "a display-independent heartbeat" and lets apps request a frequency boost with Dynamic Refresh Rate. It requires Windows 11 (build 22000+) — [MS Docs: compositor clock](https://github.com/MicrosoftDocs/win32/blob/docs/desktop-src/directcomp/compositor-clock/compositor-clock.md)
- A search summary of Uno Platform's PR #25000 claims three things: the compositor clock wakes about 0.9 ms earlier than `DwmFlush`; `DwmFlush` is bound to one output and returns early on occlusion; and `DCompositionWaitForCompositorClock` is exported by ordinal 1104, so a static import breaks loading on Win10. This is secondary; I did not verify it in the PR — [uno PR #25000](https://github.com/unoplatform/uno/pull/25000)
- **Firefox WebRender:**
  - Bug 1581650 exports picture-cache dirty rects "to OS partial present APIs, to reduce power usage". Partial present can't be used on the first frame after (re)allocation, e.g. during resize — [bmo 1581650](https://bugzilla.mozilla.org/show_bug.cgi?id=1581650)
  - Bug 1575159: "Present1 should be doing all the necessary copying automatically. You just need to make sure to give it the right dirty rects" — [bmo 1575159](https://bugzilla.mozilla.org/show_bug.cgi?id=1575159)
  - `DCLayerTree.cpp` `DCSwapChain::Present` passes `pDirtyRects` and has the same black-first-present workaround — [DCLayerTree.cpp](https://searchfox.org/mozilla-central/source/gfx/webrender_bindings/DCLayerTree.cpp)
  - Video: each video gets its own DComp visual with a FLIP_SEQUENTIAL swapchain, and WebRender draws a ClearRect in its place — [bmo 1460499](https://bugzilla.mozilla.org/show_bug.cgi?id=1460499)
  - Bug 1773596 investigates moving off DComp VirtualSurfaces for power and GPU cost, toward "partial dcomp" like Chrome — [bmo 1773596](https://bugzilla.mozilla.org/show_bug.cgi?id=1773596)
  - The WebRender wiki says swapchains avoid a copy versus composition surfaces, and multi-visual updates stay in sync until `Commit` — [WebRender DirectComposition FAQ](https://github-wiki-see.page/m/servo/webrender/wiki/DirectComposition-FAQ)
- **Microsoft guidance** ("For best performance, use DXGI flip model", updated 2026-04-15):
  - Flip model gives "better performance, lower power usage".
  - DirectFlip, DirectFlip with panel fitters, and **DirectFlip with MPO**: buffers "within some hardware-dependent scaling factor of your window dimensions" can get a dedicated scanout plane, and in Independent Flip "the DWM can go to sleep".
  - `FRAME_LATENCY_WAITABLE_OBJECT`: "When in Independent Flip mode, you can get down to 1 frame of latency… with graceful fallback… when composed".
  - `ALLOW_TEARING` gives even lower latency in windows on MPO systems.
  - `FLIP_DISCARD` enables "reverse composition".
  - Use `IDXGIOutput6::CheckHardwareCompositionSupport`, and PresentMon to see which mode engaged.
  - "The first time you ask the GPU to write to the swapchain back buffer is the time that the GPU will stall… delay this point as far into the frame as possible."
  
  — [MS Learn: use DXGI flip model](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model)
- **Flutter Windows** renders via ANGLE on D3D11. It tries FL 10_0+, then 9_3, then **WARP** as the software fallback, and enables automatic `IDXGIDevice3::Trim` and `EGL_EXPERIMENTAL_PRESENT_PATH_FAST_ANGLE` (direct-to-swapchain) — [flutter angle_surface_manager.cc](https://github.com/flutter/engine/blob/master/shell/platform/windows/angle_surface_manager.cc). In 2022 the Windows embedder logged "populate_existing_damage was not defined, disabling partial repaint" **[older]** — [flutter #110661](https://github.com/flutter/flutter/issues/110661). Electron's blog notes Chromium draws window contents via DirectComposition on the ANGLE D3D11 backend — [Electron: window resize tech talk](https://www.electronjs.org/blog/tech-talk-window-resize-behavior)

### Inferences
- The zax design follows directly: use an **opaque** (`ALPHA_MODE_IGNORE` where possible) flip swapchain on a DComp visual, `Present1` with zax's damage rects, and a frame-latency waitable with `SetMaximumFrameLatency(1)`.
  - Opaque matters because Chromium's power win came from disabling alpha blending. GPUI uses premultiplied alpha even in the default path; zax could keep premultiplied only for windows that need transparency.
  - With FLIP_SEQUENTIAL, the Present1 dirty-rect contract is that the app draws only the dirty region and DXGI/DWM keep the rest. Both browsers rely on this.
  - Do not use dirty rects on the first present after create or resize. Firefox's caveat and wgpu's `DXGI_PRESENT_RESTART` fix both point at the resize edge cases.
- Pace frames by blocking on the waitable object or the compositor clock only while there is pending damage. When idle, the UI thread should sleep in `GetMessage`/`MsgWaitForMultipleObjectsEx` with no vsync thread ticking.

### Gaps
- I found no public 2024–2026 power numbers from Chromium or Mozilla comparing dirty-rect present with full present on Windows. The only hard number is the 2019 Chromium swapchain-vs-surface figure.
- Whether flip-model `Present1` dirty rects still help MPO/Independent Flip (versus composed mode only) is not stated in the sources I read.
- I did not find Flutter's current (2025–2026) partial-repaint status on Windows.

## 6. Shaders: naga hlsl-out maturity, fxc vs DXC, shader models

### Takeaway
naga's HLSL backend is actively maintained, but it is designed around wgpu's D3D12 binding model. It defaults to **SM 5.1**, and it routes all samplers through a **sampler heap plus index buffer** in register spaces, which D3D11/SM 5.0 cannot bind. For a D3D11 backend, either write the HLSL by hand (as Zed does), or post-process naga output, or avoid WGSL samplers (`textureLoad` only) and check that the generated code is SM 5.0-clean. Compile **ahead of time**: fxc only runs on Windows (or Wine), but **vkd3d-compiler runs on Linux and emits DXBC SM4/5**. For D3D12 the toolchain is DXC/SM6, and DXC has Linux builds.

### Cited Findings
- **naga source (trunk):**
  - `ShaderModel` has `V5_0`, `V5_1` … `V6_9`, and `Options::default()` uses **`ShaderModel::V5_1`**.
  - `SamplerHeapBindTargets` defaults to space 0/space 1, and the writer emits every sampler as `static const SamplerState x = nagaSamplerHeap[<index_buffer>[reg]];`.
  - Uniforms are emitted as `ConstantBuffer<T>` (an SM 5.1 construct).
  
  — [naga back/hlsl/mod.rs](https://github.com/gfx-rs/wgpu/blob/trunk/naga/src/back/hlsl/mod.rs); [naga back/hlsl/writer.rs](https://github.com/gfx-rs/wgpu/blob/trunk/naga/src/back/hlsl/writer.rs)
- **Third-party experience:** a Maya dx11Shader spike with naga 30.0.1 found samplers emitted "through a sampler heap in register spaces (shader-model 5.1 syntax) that no effect can bind, with no CLI switch to disable it". They rewrote samplers after generation to get `fx_5_0` compiling — [HogShade PR #7](https://github.com/HogJonny-AMZN/HogShade/pull/7). Another fork added `[loop]` on loops containing derivatives because FXC tries to unroll them — [cinnabar-mc/wgpu PR #8](https://github.com/cinnabar-mc/wgpu/pull/8). The old naga issue #1482 (missing `break` in switch default under FXC) is **[older, 2021]** — [gfx-rs/naga #1482](https://github.com/gfx-rs/naga/issues/1482)
- **HLSL correctness fixes still land in 2026:**
  - wgpu v31 fixes `@builtin(position).w` in fragment shaders, which was "w instead of 1/w" (#10733).
  - It fixes instance_index/vertex_index first-instance double-add (#11090), `sign` for floats (#10434), and `textureSampleLevel` on non-2D textures (#9951).
  
  — [wgpu CHANGELOG](https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md)
- **GPUI** writes HLSL by hand and compiles with fxc `vs_4_1`/`ps_4_1` at build time — [gpui_renderer_d3d11 build.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_renderer_d3d11/build.rs). **makepad** compiles at runtime with `d3dcompiler_47.dll` and needed a disk cache — [makepad PR #996](https://github.com/makepad/makepad/pull/996)
- **vkd3d-compiler** (Wine project) is "an offline compiler for HLSL shaders, much like Microsoft's fxc". Example: `vkd3d-compiler -x hlsl -b dxbc-tpf -p vs_5_0 -e vs_main -o out.dxbc in.hlsl`. HLSL compilation started in vkd3d 1.3 (2022-03), and 1.17 improved SM4/5 parity with fxc — [vkd3d (WineHQ GitLab)](https://gitlab.winehq.org/wine/vkd3d); [vkd3d-shader talk (Mascellani)](https://indico.freedesktop.org/event/2/contributions/93/attachments/75/120/vkd3d-shader.pdf); [vkd3d 1.17](https://www.linuxcompatible.org/story/vkd3d-117-released/). Slang PR #13630 makes vkd3d-shader the default HLSL→DXBC compiler on non-Windows builds, though reviewers noted some fxc flags have no equivalent — [slang PR #13630](https://github.com/shader-slang/slang/pull/13630)
- The wgpu DX12 compiler options (FXC/DXC/static DXC/Auto) are covered in section 4 — [wgpu CHANGELOG](https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md)

### Inferences
- zax has one small shader (quads, glyph atlas, stripes). For **D3D11**:
  1. At build time on Linux, run naga to get HLSL with `ShaderModel::V5_0`, using `textureLoad` instead of samplers if the atlas allows it. Otherwise patch the sampler declarations.
  2. Compile with `vkd3d-compiler` to DXBC, verified on Windows CI with real `fxc`/`D3DCompile`.
  3. Embed the bytes with `include_bytes!`.
  
  This keeps WGSL as the single source and avoids runtime `D3DCompile` cost, which makepad's profiling showed to be real.
- For **D3D12**, use naga → SM 6.x HLSL → DXC (a Linux binary is available) → DXIL. D3D12 brings root signatures, explicit barriers and more code. For a damage-only 2D UI it buys little over D3D11, which Zed's choice supports.

### Gaps
- I did not test whether naga 31's `V5_0` output for a sampler-free WGSL shader compiles cleanly under fxc and vkd3d. A 30-minute local experiment would settle it.
- I did not verify that DXC's official Linux release binaries are current. Microsoft's DirectXShaderCompiler repo ships them, but no source was fetched in this session.

## 7. Developing for Windows from Linux: cross-compile, Wine, CI

### Takeaway
Cross-compiling Rust to `x86_64-pc-windows-msvc` from Linux works with **cargo-xwin** (0.25.0, 2026-12-13), which downloads the MSVC CRT and SDK and builds with clang. `-gnu` with MinGW also works for pure-Rust code, and Zed supported it. **Mainline Wine still does not implement DirectComposition.** Only Wine-Staging (since 11.6) and forks carry CodeWeavers' ~65-patch dcomp series, so Wine is only useful for non-DComp smoke tests. For real testing, use GitHub Actions Windows runners (no GPU, so **WARP**; pin the NuGet WARP 1.0.20 as wgpu does) plus a real Windows 11 machine with a GPU for latency and power work.

### Cited Findings
- **cargo-xwin:**
  - Cross-compiles to Windows MSVC. The CRT and SDK come from **xwin** (default, with the clang-cl backend) or from **windows-msvc-sysroot** (clang backend).
  - Requires clang, and llvm-tools for assembly.
  - `XWIN_ARCH` supports x86, x86_64 and aarch64.
  - "Using the software means you accept Microsoft's license".
  - `cargo xwin test` runs tests under Wine. A Docker image with Wine+Rust exists.
  - fxc/dxc are not mentioned (the SDK download does not provide Windows-only executables you could run on Linux).
  
  — [rust-cross/cargo-xwin](https://github.com/rust-cross/cargo-xwin); version from [crates.io cargo-xwin](https://crates.io/crates/cargo-xwin)
- GPUI documents cross-compiling with cargo-xwin and supplies precompiled shaders via `GPUI_SHADERS_DIR`, because fxc.exe is not on the host — [gpui_renderer_d3d11 build.rs](https://github.com/zed-industries/gpui/blob/HEAD/crates/gpui_renderer_d3d11/build.rs). Zed also supported the MinGW (gnu) toolchain in 2024 — [zed PR #9843](https://github.com/zed-industries/zed/pull/9843)
- **windows-rs linking:** `windows-link`, which succeeded `windows-targets`, relies on newer rustc linking support (raw-dylib), so no per-target import-lib crates are needed for either gnu or msvc — [windows-rs release 0.62.0](https://github.com/microsoft/windows-rs/releases/tag/0.62.0)
- **Wine and DirectComposition:**
  - Mainline Wine only stubs `DCompositionCreateDevice{,2,3}` (E_NOTIMPL) — [Wine API: dcomp.dll](https://source.winehq.org/WineAPI/dcomp.html); [trcrsired/wine-battlenetfix](https://github.com/trcrsired/wine-battlenetfix)
  - Wine-Staging 11.6 first shipped "a set of 65 patches from CodeWeavers' Zhiyi Zhang", growing out of an MR that "only began to stub out" DComp. Phoronix: "a proper implementation… will still require a dwm.exe desktop window manager implementation and likely some graphics driver integrations" — [Phoronix: Wine-Staging 11.6](https://www.phoronix.com/news/Wine-Staging-11.6)
  - Staging 11.10/11.11 kept updating the `dcomp-DCompositionCreateDevice2` patchset — [Wine-Staging 11.11 coverage](https://www.linuxcompatible.org/story/wine-staging-1111-delivers-early-graphics-fixes-and-thread-pool-updates)
  - Forks (giang17/wine `d2d1-dcomp-11.x`, July 2026) exist for JUCE/VSTGUI plugins and say they will be unnecessary "once mainline Wine lands full Direct2D 1.3 + DirectComposition" — [giang17/wine](https://github.com/giang17/wine); [mklnln/wine-d2d1-dcomp](https://github.com/mklnln/wine-d2d1-dcomp)
  - Proton 11.0 is based on Wine 11 — [Proton (Wikipedia)](https://en.wikipedia.org/wiki/Proton_(software))
- **GitHub Actions Windows runners have no GPU**, so D3D12 uses **WARP** ("Microsoft Basic Render Driver"). wgpu's CI downloads **Microsoft.Direct3D.WARP 1.0.20** from NuGet and drops `d3d10warp.dll` next to the test binaries (`xtask install-warp`, `WARP_VERSION = "1.0.20"`) — [wgpu xtask/src/install_warp.rs](https://github.com/gfx-rs/wgpu/blob/trunk/xtask/src/install_warp.rs). Downstream reports say inbox WARP crashed in d3d10warp.dll with parallel D3D12 devices: 6 of 25 runs failed, versus 0 of 50 with NuGet WARP 1.0.20 — [64bitMango/VIctory-macOS #39](https://github.com/64bitMango/VIctory-macOS/issues/39); [al3xar/VIPolar #13](https://github.com/al3xar/VIPolar/issues/13) (third-party, low authority). Flutter's engine uses D3D11 WARP as its last-resort device, which shows that D3D11 WARP is a supported device type — [flutter angle_surface_manager.cc](https://github.com/flutter/engine/blob/master/shell/platform/windows/angle_surface_manager.cc)
- Microsoft recommends PresentMon to see whether frames are composed, DirectFlip or Independent Flip — [MS Learn flip model](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/for-best-performance--use-dxgi-flip-model)

### Inferences
- **Recommended loop for zax:**
  1. On Linux: `cargo check --target x86_64-pc-windows-msvc` (no linker needed) and `cargo xwin build` for real binaries. Commit the DXBC, or compile it with vkd3d-compiler in build.rs.
  2. CI on `windows-latest`/`windows-2025`: run unit tests plus a headless D3D11 render test on WARP (`D3D_DRIVER_TYPE_WARP`) that renders offscreen and compares pixels, and a smoke test that creates a DComp device. DWM runs on hosted runners, but this should be verified.
  3. A real Windows 11 laptop with a precision touchpad and an MPO-capable GPU for latency (PresentMon), power (powercfg /energy, Windows Performance Recorder/GPUView) and IME/TSF testing. That could be a remote box over SSH, plus RDP for visuals. RDP changes the presentation path, so do not measure latency or power over RDP.
- Wine/Proton: use only for message-loop and non-graphics logic. With DComp, mainline Wine will fail at `DCompositionCreateDevice`. An `HWND`-swapchain fallback path (like GPUI's `GPUI_DISABLE_DIRECT_COMPOSITION`) would make Wine and DXVK usable for basic smoke runs. That is also an argument for keeping such a fallback.

### Gaps
- I did not verify whether WARP's D3D11 path plus DirectComposition works inside a hosted Actions runner session, i.e. whether there is an interactive desktop and whether DWM composes. No source confirmed it either way.
- Whether DXVK (D3D11→Vulkan) supports `CreateSwapChainForComposition` was not confirmed. It probably does not without Wine's dcomp, but that is unverified.
- I did not research Windows-on-ARM runner availability or cargo-xwin aarch64 specifics in depth.
