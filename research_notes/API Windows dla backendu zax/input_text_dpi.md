# Windows 11 input, text input (IME) and DPI APIs for the zax backend

Scope: how zax's Wayland input needs map onto Win32 / WinRT, as of 2024–2026. Labels used below:
**[verified]** means the fact was read from the cited page during this session (Dec 2026).
**[docs, not re-read]** means a standard Win32 documented fact whose page was not opened this session.
**[older]** marks information from before 2023.

---

## 1. Pointer: WM_POINTER* vs WM_MOUSE*, timestamps, coalesced points, raw input, high-rate mice

### Takeaway
For mouse input, plain WM_MOUSEMOVE/WM_*BUTTON* plus GetMessageTime is still what winit does, and it is enough for a UI. WM_POINTER* adds coalesced history (GetPointerInfoHistory) and QPC timestamps, but for the mouse only after a process-wide, one-way EnableMouseInPointer. Raw input (WM_INPUT) is the high-rate path. Windows 11 has throttled raw mouse input to *background* listeners since 2023, and the foreground window still gets the full rate. Nothing new for pointers turned up for 2024–2026.

### Cited Findings
- GetPointerInfoHistory returns "the individual inputs, if any, that were coalesced into the current message". Entries come in **reverse chronological order**, newest first, and the newest equals GetPointerInfo. The data is valid only until the thread retrieves its next message; after that the call fails with ERROR_NO_DATA. The calling thread must own the window, otherwise ERROR_ACCESS_DENIED. Minimum: Windows 8. [verified] — [GetPointerInfoHistory, Microsoft Learn (updated 2025-07-01)](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getpointerinfohistory)
- winit (current master, `winit-win32/src/event_loop.rs`) uses WM_POINTERDOWN/UPDATE/UP with `GetPointerFrameInfoHistory` + `SkipPointerFrameMessages` + `GetPointerDeviceRects`, loaded at runtime, **only for touch and pen**. It converts himetric to pixels because "ptHimetricLocation's origin is 0,0 even on multi-monitor setups". It does **not** call `EnableMouseInPointer`, so mouse input arrives as WM_MOUSEMOVE and the button messages. It also still handles legacy WM_TOUCH. [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)
- Chromium has a TODO noting that with WM_POINTER, mouse input can report as the pointer type, and that `WM_POINTERACTIVATE` may use a different pointer ID than the following messages. [verified] — [Chromium direct_manipulation_helper_win.cc](https://raw.githubusercontent.com/chromium/chromium/main/content/browser/renderer_host/direct_manipulation_helper_win.cc)
- `EnableMouseInPointer(TRUE)` routes the mouse through WM_POINTER*. It can be enabled only once per process and cannot be turned off afterwards (Windows 8+). [docs, not re-read] — [EnableMouseInPointer](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-enablemouseinpointer)
- `POINTER_INFO` has `dwTime` (ms) and `PerformanceCount` (QPC) fields. Classic mouse messages carry only `GetMessageTime()` in ms. [docs, not re-read] — [POINTER_INFO](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-pointer_info)
- **Win11 raw-input background throttling.** It first appeared in Insider build 25272 and shipped in KB5028185 (11 July 2023, Windows 11 22H2). It throttles and coalesces *background* raw mouse listeners, so for example a 1000 Hz mouse arrives at about 125 msgs/s, each message carrying the coalesced payload. The foreground app keeps the full rate. Microsoft's motivation was traces in which many background raw-input subscribers slowed delivery to the game. No further 2024 change was found. [verified via search summary of press and forums] — [TechPowerUp](https://www.techpowerup.com/311178/windows-11-update-fixes-in-game-stuttering-problems-for-high-polling-rate-mice); [Custom PC](https://www.custompc.com/microsoft/windows-11-update-july-2023-game-stutter); [Blur Busters forum](https://forums.blurbusters.com/viewtopic.php?t=12157)
- An undocumented `HKCU\Control Panel\Mouse\RawMouseThrottleDuration` DWORD is reported to tune the background rate. The only source is a TikTok video, so it is unreliable. — [TikTok](https://www.tiktok.com/@x1lly/video/7487261987823455530)
- Godot (2026 article): on recent Win11, a high-polling-rate mouse can still flood the message loop. The practical limit is "somewhere between 1 kHz and 2 kHz" on most CPUs. Apps that use raw input **still receive legacy WM_MOUSEMOVE as well**. [search-summary level] — [Godot: Fixing high polling rate mice on Windows](https://godotengine.org/article/fixing-high-polling-rate-mice-on-windows/)
- 2024 reports: a WindowsAppSDK discussion suggests `GetRawInputBuffer` against WM_INPUT stutter. A Bevy issue reports FPS drops above 2000 Hz on Win11 build 22631, which reading GetRawInputBuffer on a separate thread did not fix. — [WindowsAppSDK discussion #4230](https://github.com/microsoft/WindowsAppSDK/discussions/4230); [bevy #12679](https://github.com/bevyengine/bevy/issues/12679)

### Inferences
- For zax (power before latency), use WM_MOUSEMOVE + TrackMouseEvent(TME_LEAVE) for enter/leave, without raw input for the cursor. Raw input with an 8 kHz mouse wakes the thread thousands of times a second even when nothing on screen changes. Reserve it for relative or pointer-locked modes, if zax ever needs them.
- If sub-frame mouse samples are wanted (e.g. a drawing canvas), EnableMouseInPointer + GetPointerInfoHistory is the coalesced-history path. It is process-global and irreversible, so decide once at startup. Chromium's TODO suggests pointer IDs and types can be quirky.
- The OS coalesces WM_MOUSEMOVE (only the latest position is kept in the queue), so a slow loop sees fewer moves, not stale ones. That fits zax's "draw once per frame" model.

### Gaps
- Did not verify whether WM_POINTERUPDATE for the mouse under EnableMouseInPointer is coalesced at the same rate as WM_MOUSEMOVE, or whether it costs more power.
- No 2024–2026 Microsoft changelog entry was found for new pointer APIs. Microsoft.UI.Input.InputPointerSource (WinAppSDK) was not examined in depth.

---

## 2. Precision touchpad scrolling: WM_MOUSEWHEEL, DirectManipulation, raw HID, InteractionTracker, "hold"

### Takeaway
WM_MOUSEWHEEL from a Precision Touchpad gives tiny deltas (down to 1/120) with **no begin/end**. The OS's own inertia arrives late and lumped (about 300 ms gap, then one big event), and there is no fingers-lifted signal. The way to get Wayland-like semantics (deltas, fingers down/up, inertia phase, re-touch) is **DirectManipulation** in manual-update mode with a fake viewport, which Chromium, Firefox and Flutter all use. Its viewport status RUNNING→INERTIA corresponds to axis_stop. INERTIA→RUNNING is a re-touch during a fling, the nearest thing to a "hold". With **inertia disabled** (omit TRANSLATION_INERTIA), RUNNING→READY marks fingers lifted, so zax can run its own physics. Raw HID touchpad reports are a lower-level alternative, but Windows still runs its own gestures alongside them.

### Cited Findings
**WM_MOUSEWHEEL from precision touchpads**
- PTPs by default "generate ultra-high precision scroll wheel messages" (delta = 1). Apps can opt down to delta = 40 with `<highResolutionScrollingAware>true</highResolutionScrollingAware>` or to standard 120 with `<ultraHighResolutionScrollingAware>false</ultraHighResolutionScrollingAware>`, both in the manifest's `<windowsSettings>`, namespace `http://schemas.microsoft.com/SMI/2013/WindowsSettings`. Platform: Windows 8.1 **[older]**, page updated 2025. [verified] — [Windows precision touchpad devices](https://learn.microsoft.com/en-us/windows/win32/w8cookbook/windows-precision-touchpad-devices)
- Measured behaviour (egui/winit app, 2025–26): deltas arrive as fractional lines while the fingers move (e.g. −0.29, −1.07). When the finger lifts, "nothing comes for ~300 ms, then one large event arrives with the momentum". Gaps of 280–308 ms were measured, with lumps of e.g. −7.68 lines. Drawing and vsync were ruled out as the cause. Mouse wheels are unaffected. [verified] — [RustySalamander #44](https://github.com/nocturneop15/RustySalamander/issues/44)
- Developers report that PTP scroll arrives as WM_MOUSEWHEEL "with deltas far below 120 and no begin or end". Pinch arrives as WM_MOUSEWHEEL + MK_CONTROL in multiples of 120, indistinguishable from Ctrl+wheel. Common bugs: integer-dividing by 120 drops the scroll entirely, and rounding each event up over-scrolls. [search summary of GitHub issues] — [qlite #82](https://github.com/DavidMoffatt-web/qlite/issues/82); [gliff-win #18](https://github.com/wynandt/gliff-win/issues/18)
- winit converts WM_MOUSEWHEEL to `LineDelta` (delta / WHEEL_DELTA × SPI_GETWHEELSCROLLLINES) with phase always `Moved`. It never produces PixelDelta and has no DirectManipulation. [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs); also [Winc #2363](https://github.com/DEEIX-AI/Winc/issues/2363)

**DirectManipulation: Chromium**
- Creation: `CoCreateInstance(CLSID_DirectManipulationManager)`, then `GetUpdateManager`, then `CreateViewport(nullptr, hwnd)`. [verified] — [Chromium direct_manipulation_helper_win.cc](https://raw.githubusercontent.com/chromium/chromium/main/content/browser/renderer_host/direct_manipulation_helper_win.cc)
- Configuration: `INTERACTION | TRANSLATION_X | TRANSLATION_Y | TRANSLATION_INERTIA | RAILS_X | RAILS_Y | SCALING`, then `SetViewportOptions(DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE)`, because it is a **fake viewport** used "only ... for touchpad". The viewport rect defaults to 1000×1000 and is reset on resize with `viewport_->Stop()`. [verified] — same
- Hit-testing: on `DM_POINTERHITTEST`, `GetPointerType`; if `PT_TOUCHPAD`, `viewport_->SetContact(pointer_id)`. Comment: "Only DM_POINTERHITTEST can be the first message of input sequence of touchpad input." [verified] — same
- Driving: while an interaction is active, a compositor animation observer calls `update_manager_->Update(nullptr)` once per frame ("Simulate 1 frame"). `OnInteraction(DIRECTMANIPULATION_INTERACTION_BEGIN)` adds the observer and `..._END` removes it, so there is **no per-frame polling when idle**. [verified] — same + [direct_manipulation_event_handler_win.cc](https://raw.githubusercontent.com/chromium/chromium/main/content/browser/renderer_host/direct_manipulation_event_handler_win.cc)
- State machine (`OnViewportStatusChanged`): RUNNING means an active gesture. RUNNING→INERTIA during a scroll starts a fling ("finger lifted, content still moving"). **INERTIA→RUNNING starts a new sequence** (fingers put back down). READY ends the gesture and is followed by `ZoomToRect(0,0,w,h,FALSE)` to reset the transform. READY arrives twice per gesture, once at the end and once after the reset. [verified] — [direct_manipulation_event_handler_win.cc](https://raw.githubusercontent.com/chromium/chromium/main/content/browser/renderer_host/direct_manipulation_event_handler_win.cc)
- Deltas: from `OnContentUpdated` the transform gives `scale = xform[0]`, `x = xform[4]/dsf`, `y = xform[5]/dsf`, and the delta is the difference from the previous value. Scale ≠ 1.0 is treated as a pinch, and a scroll may turn into a pinch. A TODO says truncating to `int` makes fractional scrolling step unevenly. [verified] — same
- Lifecycle gotcha: callbacks can destroy the helper re-entrantly, so Chromium checks a weak_ptr after every COM call. [verified] — [direct_manipulation_helper_win.cc](https://raw.githubusercontent.com/chromium/chromium/main/content/browser/renderer_host/direct_manipulation_helper_win.cc)

**DirectManipulation: Firefox**
- The same flags (SCALING only if `apz.allow_zooming`) and MANUALUPDATE. A vsync observer is added on INTERACTION_BEGIN and removed on END, and `NotifyVsync` calls `Update(nullptr)`. Its states eNone/ePanning/eInertia/ePinching map to PANGESTURE_START/PAN/END and MOMENTUMSTART/MOMENTUMPAN/MOMENTUMEND. RUNNING→INERTIA while panning means momentum. INERTIA→RUNNING, ENABLED or READY reset to none. Deltas accumulate until ≥1 px. Firefox relies on **DM's own inertia** and has no physics of its own. Reset is `ZoomToRect(0,0,w,h,false)`. [verified] — [Firefox widget/windows/DirectManipulationOwner.cpp](https://raw.githubusercontent.com/mozilla-firefox/firefox/main/widget/windows/DirectManipulationOwner.cpp)

**DirectManipulation: Rust / other toolkits (2025–2026)**
- Several Rust apps on winit add DM through a window-message hook, modelled on Flutter's `shell/platform/windows/direct_manipulation.cc`. A neomacs winit fork delivers PTP pan as fractional pixel deltas **with native inertia disabled**. [search summary] — [neomacs PR #450](https://github.com/eval-exec/neomacs/pull/450); [rune #4395](https://github.com/anomalyco/rune/issues/4395); [campello_widgets PR #34](https://github.com/rusoleal/campello_widgets/pull/34)
- **Gotcha:** implementing only `IDirectManipulationViewportEventHandler` and polling `Update` for a fixed number of frames (12) after hit-test loses gestures when fingers rest more than about 100 ms before moving. Because `SetContact` already claimed the contact, Windows does **not** fall back to WM_MOUSEWHEEL, and scrolling stays dead until re-touch. The fix is to implement `IDirectManipulationInteractionEventHandler::OnInteraction` and keep polling between INTERACTION_BEGIN and END, plus a lost-END failsafe. [verified] — [rune #5054](https://github.com/anomalyco/rune/issues/5054)

**InteractionTracker (Windows.UI.Composition.Interactions)**
- `VisualInteractionSourceRedirectionMode`: Off / CapableTouchpadOnly / PointerWheelOnly / CapableTouchpadAndPointerWheel. With redirection, "Precision Touchpad input goes to the compositor". The enum dates from 14393; the wheel values were added in 1803 (17134). [verified] — [VisualInteractionSourceRedirectionMode](https://learn.microsoft.com/en-us/uwp/api/windows.ui.composition.interactions.visualinteractionsourceredirectionmode?view=winrt-26100)

**Raw HID touchpad**
- A PTP exposes a top-level HID collection with Usage Page 0x0D, Usage 0x05. Register it with RegisterRawInputDevices (RIDEV_INPUTSINK for background) and decode it with HidP_GetUsageValue, taking contact count max from 0x0D/0x55. [search summary] — [Precision touchpad collection (MS hardware docs)](https://learn.microsoft.com/en-us/windows-hardware/design/component-guidelines/touchpad-windows-precision-touchpad-collection); [precision-touchpad-toolkit](https://github.com/vanshtyagi001/precision-touchpad-toolkit); [touchpainted (Rust)](https://github.com/TunahanBasri/touchpainted)
- Pitfalls:
  - Registration is per process per usage page, and the last call wins.
  - RIDEV_REMOVE needs a null hwnd.
  - One WM_INPUT can carry several reports (`dwCount`).
  - Check the per-contact confidence (palm) flag.
  - Non-precision touchpads publish no digitizer collection.
  - Raw input "tees rather than filters": nothing suppresses the system gesture engine (RIDEV_NOLEGACY is mouse/keyboard only), so WM_MOUSEWHEEL scrolling still happens.

  [search summary] — [iQooDex touchpad-gestures.md](https://github.com/bonelag/iQooDex/blob/main/doc/touchpad-gestures.md)

### Inferences
- **Mapping to zax's Wayland model**, using DM with `TRANSLATION_X|Y|INTERACTION` and **no** `TRANSLATION_INERTIA`, MANUALUPDATE:
  - INTERACTION_BEGIN ≈ fingers down, which is also when to cancel a running zax fling, like Wayland's hold gesture.
  - `OnContentUpdated` deltas ≈ axis + axis_source=finger.
  - RUNNING→READY ≈ axis_stop.
  - zax then runs its own kinetic physics, matching what neomacs did.
- If DM inertia is kept on instead, the INERTIA status separates fingers-lifted from momentum, the way Chromium and Firefox do it.
- Power: polling `Update()` only between INTERACTION_BEGIN and END, timed by zax's own frame clock (DXGI waitable swapchain / DwmFlush / composition frame), keeps idle wake-ups at zero. Never run a free-running DM update timer.
- The fake viewport's DPI matters: Chromium divides by the device scale factor. zax should keep the transform in physical px and convert once.
- WM_MOUSEWHEEL fallback when there is no DM contact (non-PTP touchpads, mice):
  - Accumulate fractional deltas; do not divide to integer lines.
  - A non-multiple-of-120 delta is a touchpad hint.
  - Windows' late momentum lump makes this path unsuitable for zax's own physics.
- InteractionTracker moves inertia into the compositor (DWM). That is very efficient, but it requires zax to render into a Windows.UI.Composition / Microsoft.UI.Composition visual tree and to accept Microsoft's physics instead of its own. That conflicts with "runs its own kinetic scrolling".
- Raw HID gives true per-finger contacts and real lift events. However, zax would have to rebuild gesture recognition, and the system would still deliver WM_MOUSEWHEEL scroll in parallel. That makes it worse than DM for scrolling.

### Gaps
- No Microsoft statement found on DirectManipulation's status in 2024–2026 (maintained vs. frozen). Win32 DM docs were not re-read this session.
- Not verified: whether DM touchpad contacts require Windows 10 (Chromium historically enabled it only on Win10+).
- No DM equivalent of a pure "fingers resting, no movement" hold event was verified beyond INTERACTION_BEGIN (rune's issue implies BEGIN arrives while fingers rest). Test on hardware.
- Not verified whether `GetCurrentInputMessageSource` reliably distinguishes PTP wheel messages.
- InputSite / InputPointerSource (WinAppSDK ContentIsland) was not examined.

---

## 3. High-resolution wheels

### Takeaway
Windows has had fractional wheel deltas since Vista: WHEEL_DELTA = 120 per notch, and high-res devices send smaller values. That is the same unit as Wayland's value120, so zax can pass it straight through.

### Cited Findings
- WM_MOUSEWHEEL remarks: the delta is in multiples or fractions of WHEEL_DELTA (120). Apps should accumulate until 120 is reached or scroll partial lines, keeping the remainder per direction. [search summary citing the remarks] — [WM_MOUSEWHEEL remarks](https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-mousewheel#remarks)
- WM_MOUSEHWHEEL carries horizontal deltas with the opposite sign convention from vertical: positive means right. winit applies `inverted_wheel_delta` to horizontal. [verified: winit code] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)
- The system lines-per-notch setting comes from SPI_GETWHEELSCROLLLINES (default 3) and chars-per-notch from SPI_GETWHEELSCROLLCHARS. WHEEL_PAGESCROLL is not handled by winit ("TODO"). [verified: winit code] — same

### Inferences
- Map the raw `GET_WHEEL_DELTA_WPARAM` directly to zax's value120. Re-read SPI_GETWHEELSCROLLLINES on WM_SETTINGCHANGE.

### Gaps
- Mouse wheel vs. PTP cannot be reliably distinguished from WM_MOUSEWHEEL alone (see section 2).

---

## 4. Keyboard

### Takeaway
The OS generates key auto-repeat itself: repeated WM_KEYDOWN with lParam bit 30 = 1. The app does not run a repeat timer, which is good for power. The modern approach, used by winit since 0.29, is: WM_KEYDOWN/UP for physical keys (scancode from lParam bits 16–23 plus the extended bit 24), TranslateMessage to produce WM_CHAR, WM_DEADCHAR and WM_SYSCHAR for text, and ToUnicodeEx for key-without-modifiers labels. AltGr arrives as a synthetic LCtrl followed by RAlt.

### Cited Findings
- winit: WM_KEYDOWN/WM_SYSKEYDOWN update modifiers and then go to `KeyEventBuilder::process_message`. `TranslateMessage` is called before `DispatchMessageW` in `dispatch_peeked_messages`, which is what produces WM_CHAR. An optional `msg_hook` can intercept messages before translation. [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)
- WM_KEYDOWN lParam: bits 0–15 repeat count, 16–23 scan code, 24 extended key, 30 previous key state (1 = already down, i.e. an auto-repeat). [docs, not re-read] — [WM_KEYDOWN](https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-keydown)
- SPI_GETKEYBOARDDELAY returns 0–3 (about 250 ms to 1 s). SPI_GETKEYBOARDSPEED returns 0–31 (about 2.5 to 30 repeats/s). [docs, not re-read] — [SystemParametersInfoW](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-systemparametersinfow)

### Inferences
- zax does not need its own repeat timer on Windows. Treat bit-30 repeats as compositor-repeat events, unlike Wayland where the client repeats. Since that removes a timer, it is a power win.
- AltGr: detect the fake LCtrl by peeking the next message (RAlt with the same `GetMessageTime`). This is what winit and Chromium do, per common knowledge; the code was not re-read this session.
- Dead keys: let TranslateMessage + WM_DEADCHAR/WM_CHAR compose. Calling ToUnicodeEx on a live keystroke mutates the kernel dead-key state, so only call it with a flag (wFlags bit 2, Win10 1607+) or on a copied state. [docs, not re-read: ToUnicodeEx](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-tounicodeex)

### Gaps
- The winit keyboard module (`keyboard.rs`, `keyboard_layout.rs`) and Chromium's `ui/events/win` were not fetched, so the AltGr and dead-key specifics above are from background knowledge, not verified here.
- No Windows 11-specific keyboard API changes were found.

---

## 5. IME / text input

### Takeaway
Full TSF (`ITfThreadMgr` + per-field `ITfDocumentMgr`/`ITfContext` over your own `ITextStoreACP`/`ACP2`, plus `ITfContextOwnerCompositionSink`) is what Chromium and Firefox use and is the "proper" path on Windows 11. IMM32 (WM_IME_* messages) is what winit uses; it still works through the compatibility layer but is second-class with modern TSF-native IMEs. `Windows.UI.Text.Core.CoreTextEditContext` would be the simplest API (an EditContext-style model), but in Win32 it is tied to `GetForCurrentView()`/CoreWindow. Microsoft says desktop support is "Windows 11 only" and documents no HWND factory, so treat it as unproven for a raw-HWND toolkit.

### Cited Findings
- Chromium `ui/base/ime/win/tsf_text_store.h`: TSFTextStore implements ITextStoreACP, keeps a string buffer, and the TSF manager calls RequestLock → OnLockGranted → SetCompositionText/InsertText. [search summary] — [Chromium tsf_text_store.h](https://chromium.googlesource.com/chromium/src/+/lkgr/ui/base/ime/win/tsf_text_store.h)
- Chromium maps TSF display attributes (`lsStyle`, `fBoldLine`) to ImeTextSpan underline style and thickness in `TSFTextStore::GetStyle`. A 2026 VS Code issue shows a downstream bug from ignoring "None". — [vscode #352543](https://github.com/microsoft/vscode/issues/352543)
- Firefox: `IMEHandler` chooses **TSFTextStore** when TSF mode is on and the active IME is a TIP, and **IMMHandler** when the pref `intl.tsf.enabled` is false or the IME is IMM-based. Mozilla calls TSF "the most complicated IME API on all platforms". TSFTextStore caches content during a composition and notifies TSF of merged text changes after commit. [search summary] — [Firefox IME handling guide](https://firefox-source-docs.mozilla.org/editor/IMEHandlingGuide.html)
- winit handles WM_IME_STARTCOMPOSITION, WM_IME_COMPOSITION (Commit/Preedit with cursor range), WM_IME_ENDCOMPOSITION and WM_IME_SETCONTEXT. It returns 0 from WM_IME_COMPOSITION to hide the IME's own drawing. This is the IMM32 message flow. [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)
- A Slint/winit fork PR states winit has only IMM32, so modern IMEs (ATOK, the new Microsoft IME) reach it "through Windows' compatibility layer". It adds per-window TSF documents with ITextStoreACP + ITfContextOwnerCompositionSink. [search summary] — [RFN01 PR #60](https://github.com/kenaono/RFN01/pull/60)
- Rust TSF reference designs (2025–26):
  - flui: one ITfThreadMgr per window; each focused field gets its own document manager and context over an ITextStoreACP store. Every vtable method catches panics. Re-entrant host operations are queued by COM call depth.
  - openidea: all TSF calls stay on the STA UI thread (`CoInitializeEx(COINIT_APARTMENTTHREADED)`), and ITfThreadMgrEx is activated lazily.

  [search summary] — [flui PR #1460](https://github.com/vanyastaff/flui/pull/1460); [openidea PR #11851](https://github.com/l0ng-ai/openidea/pull/11851)
- `CoreTextServicesManager`: the only factory is `GetForCurrentView()`. The object "is associated with an application's UI thread (the thread that CoreWindow runs on)". No HWND or UIContext factory is listed in the 26100/28000 docs (updated 2025-11). [verified] — [CoreTextServicesManager](https://learn.microsoft.com/en-us/uwp/api/windows.ui.text.core.coretextservicesmanager?view=winrt-26100)
- Microsoft's UWP→WinUI 3 migration table (updated 2026-10-14) lists "CoreTextServicesManager — ⚠️ Supported only on Windows 11". [verified] — [What's supported when migrating](https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/migrate-to-windows-app-sdk/what-is-supported). An older page says desktop support was Insider-only. — [WinRT APIs not supported in desktop apps](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/desktop-to-uwp-supported-api). A Dec 2022 discussion says GetForCurrentView fails in desktop apps because there is no CoreWindow, and that support was expected in a later Win11 update. **[older]** — [WindowsAppSDK discussion #3226](https://github.com/microsoft/WindowsAppSDK/discussions/3226)
- A WinUI 3-hosted framework uses CoreTextEditContext from a desktop WinUI 3 app (WinAppSDK 1.6), so it works at least inside a WinUI/XAML host. [search summary] — [FerroUI PR #191](https://github.com/wieslawsoltes/FerroUI/pull/191)
- The web EditContext API (shipped Chrome/Edge 121, Jan 2024) was co-built by the Edge team. It supports OS-level IME UI and Windows Ink; `updateControlBounds`/`updateSelectionBounds` position IME windows. — [Edge blog: EditContext](https://blogs.windows.com/msedgedev/2024/02/13/custom-web-editing-experiences-with-editcontext/); [Edge blog Apr 2024](https://blogs.windows.com/msedgedev/2024/04/23/improving-text-editing-on-the-web/)

### Inferences
- Recommended path for zax: TSF on the UI thread (STA), one ITfDocumentMgr per focused text field. Implement ITextStoreACP2 (no `GetWnd`/screen-coord obligations beyond `GetTextExt`/`GetScreenExt`) plus ITfContextOwnerCompositionSink.
- Keep IMM32 (WM_IME_*) as a cheap first milestone. It matches zax's planned Wayland text-input-v3 model of preedit, commit and cursor rect: set the candidate window position with `ImmSetCandidateWindow` / `ImmSetCompositionWindow`.
- IME and TSF wake-ups are all event-driven (COM callbacks on the UI thread), so neither adds idle cost.

### Gaps
- No primary source found on: TSF "lite" modes (`ITfThreadMgrEx::ActivateEx` flags such as TF_TMAE_UIELEMENTENABLEDONLY), Windows 11 IME changes (new Microsoft Japanese/Chinese IMEs being TSF-only), or how the **emoji panel (Win+.)** and clipboard history deliver text to IMM-only vs TSF apps. These need follow-up.
- No confirmed raw-HWND (non-WinUI) use of CoreTextEditContext was found. Whether `GetForCurrentView()` works on a plain Win32 UI thread on Win11 24H2/25H2 is unverified.
- Chromium's current Windows code (TSF on by default, "TSF for EditContext") was not re-read.

---

## 6. DPI

### Takeaway
Use Per-Monitor V2, declared in the manifest. Use GetDpiForWindow for the scale (DPI/96, so 120 = 125%, 144 = 150%, fractional by construction), apply the suggested rect from WM_DPICHANGED, and optionally answer WM_GETDPISCALEDSIZE for non-linear sizing. Nothing materially new since Windows 10 1703/1607 was found.

### Cited Findings
- WM_GETDPISCALEDSIZE (0x02E4) is sent only to PMv2 top-level windows, *before* WM_DPICHANGED.
  - wParam: the new DPI. lParam: in/out SIZE.
  - Return TRUE to supply a size, which then becomes WM_DPICHANGED's suggested rect. Return FALSE for linear scaling; DefWindowProc returns 0.
  - It keeps window position stable relative to the cursor when moving between monitors.
  - Minimum Windows 10 1703. [verified] — [WM_GETDPISCALEDSIZE (updated 2025-07)](https://learn.microsoft.com/en-us/windows/win32/hidpi/wm-getdpiscaledsize)
- winit calls `become_dpi_aware()` at event-loop creation and does scale-aware WM_SIZING snapping. WM_GETDPISCALEDSIZE was not seen in winit's event loop. [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)
- PMv2 (`DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2`): Windows 10 1703. GetDpiForWindow: 1607. AdjustWindowRectExForDpi and GetSystemMetricsForDpi are needed for non-client metrics. [docs, not re-read] — [High DPI desktop app development](https://learn.microsoft.com/en-us/windows/win32/hidpi/high-dpi-desktop-application-development-on-windows); [DPI_AWARENESS_CONTEXT](https://learn.microsoft.com/en-us/windows/win32/hidpi/dpi-awareness-context)

### Inferences
- zax's Wayland fractional-scale (n/120) maps directly onto Windows DPI/96. Both are fractional, so the same layout rounding rules apply.
- Use WM_GETDPISCALEDSIZE if zax wants logical-size-preserving resizes with pixel snapping.

### Gaps
- No 2024–2026 DPI API additions were found or verified.

---

## 7. Cursor

### Takeaway
Classic SetCursor in WM_SETCURSOR (HTCLIENT), with LoadCursor(IDC_*) for the shapes that match Wayland's cursor-shape-v1 names. No new cursor API was found.

### Cited Findings
- winit imports WM_SETCURSOR, SetCursor and LoadCursorW (the handler was not visible in the excerpt read). [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)

### Inferences
- Since the OS draws the cursor on a hardware plane, setting it costs nothing per frame. Just answer WM_SETCURSOR.

### Gaps
- Not verified this session:
  - How the Windows 10/11 accessibility cursor size ("pointer size", registry `CursorBaseSize`) interacts with LoadCursor vs LoadImage(LR_DEFAULTSIZE).
  - Whether GetSystemMetricsForDpi(SM_CXCURSOR) reflects it.
  - Whether any Win11 cursor API is new.

---

## 8. Pen / touch (brief)

### Takeaway
WM_POINTER* with GetPointerFrameInfoHistory is the standard path for touch and pen, as winit does it. A digitizer pen's pressure and tilt live in POINTER_PEN_INFO.

### Cited Findings
- winit handles WM_POINTER* only for touch and pen, tracks pen button diffs, converts himetric coordinates, and keeps the WM_TOUCH fallback. [verified] — [winit event_loop.rs](https://raw.githubusercontent.com/rust-windowing/winit/master/winit-win32/src/event_loop.rs)
- InkCanvas is still experimental in WinAppSDK 2.x, so a toolkit doing ink uses pointer input itself. [verified] — [What's supported when migrating](https://learn.microsoft.com/en-us/windows/apps/windows-app-sdk/migrate-to-windows-app-sdk/what-is-supported)

### Gaps
- Touchscreen pan through DirectManipulation (as opposed to touchpad) and Windows Ink low-latency APIs were not investigated.
