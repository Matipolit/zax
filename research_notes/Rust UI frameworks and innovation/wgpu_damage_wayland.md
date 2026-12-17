# wgpu partial presentation / damage-region reporting on Wayland (state as of 2026-12-17)

## Q1. What wgpu API exists (or is in progress) for presenting with damage, and for buffer age?

### Takeaway
`wgpu::Queue::present_with_damage(surface_texture, &[wgpu::Rect<u32>])` is merged and released. It came from PR gfx-rs/wgpu#10152, merged 2026-11-14 and first shipped in **wgpu v31.0.0** (2026-12-04; the latest release is v31.0.1 from 2026-12-05). It only does anything on Vulkan (`VK_KHR_incremental_present`) and EGL (`eglSwapBuffersWithDamage{KHR,EXT}`). DX12, Metal, WGL and WebGPU ignore the rects. The other half, buffer age and keeping swapchain contents between presents, is **not merged**: PR #11038 is still open and needs review. So in wgpu 31 you can *report* damage, but you cannot *render only the damage into the swapchain image*, because wgpu discards the image contents on acquire.

### Cited Findings
- **History:** issue gfx-rs/wgpu#682 "Present with damage region (VkPresentRegionKHR)" was opened 2020-05-28 and closed without an API. Tracking issue #2869 "Extended Presentation API Investigation" (opened 2022-07-10) is still open and also covers timing, wait, scheduled present and monitor stats. — [wgpu#682](https://github.com/gfx-rs/wgpu/issues/682); [wgpu#2869](https://github.com/gfx-rs/wgpu/issues/2869)
- In #2869, maintainer cwfitzgerald agreed that damage could land as a separate PR and replied "I think for V1 that's fine!" (2026-08-14) to the `present_with_damage` shape. — [wgpu#2869 comments](https://github.com/gfx-rs/wgpu/issues/2869); [PR #10152 description](https://github.com/gfx-rs/wgpu/pull/10152)
- **PR #10152** "Add damage-aware presentation via Queue::present_with_damage". Author: Saulius Valatka (@sauliusvl). Opened 2026-08-23, merged 2026-11-14T10:26Z through the merge queue (merge commit `f061efb29a8b28236e0e634c5c0c23a88ff47cae`). Its stated motivation was Zed PR zed-industries/zed#59441. The description says it was written with an AI coding agent and reviewed by the author. — [PR #10152](https://github.com/gfx-rs/wgpu/pull/10152)
- **Released in v31.0.0.** The release notes say: "Add `Queue::present_with_damage`, which takes the regions that changed since the last present as a hint for the compositor. Implemented for Vulkan (`VK_KHR_incremental_present`) and EGL (`EGL_KHR_swap_buffers_with_damage` / `EGL_EXT_swap_buffers_with_damage`); ignored elsewhere. Adds `wgpu::Rect`, moved from `wgpu_core::command::Rect`." Release dates: v30.0.2 2026-11-12, v31.0.0 2026-12-04, v31.0.1 2026-12-05. — [wgpu v31.0.0 release](https://github.com/gfx-rs/wgpu/releases/tag/v31.0.0) (seen via `gh release view`)
- **Breaking change for HAL users:** "`hal::Queue::present` gained a `damage_rects: &[wgt::Rect<u32>]` parameter. The rects must be non-empty and within the surface. Pass an empty slice for the previous behavior." — [wgpu v31.0.0 release notes](https://github.com/gfx-rs/wgpu/releases/tag/v31.0.0)
- **Exact signature** (`wgpu/src/api/queue.rs`): `pub fn present_with_damage(&self, mut surface_texture: SurfaceTexture, damage_rects: &[wgt::Rect<u32>])`. `Queue::present(st)` now calls `present_with_damage(st, &[])`. Doc comment: "Like present, but with a hint of which regions changed since the last present, in pixels. Rects are clipped to the surface, and backends without incremental presentation ignore them. The texture must still contain the whole frame, since the compositor may use any part of it." It sits on `Queue` because in wgpu 30+ presentation goes through the queue (`Queue::present(SurfaceTexture)`). — [merge commit diff](https://github.com/gfx-rs/wgpu/commit/f061efb29a8b28236e0e634c5c0c23a88ff47cae)
- **Rect semantics:** pixels, top-left origin, fields `{x, y, w, h}`. wgpu-core intersects each rect with `{0,0,config.width,config.height}` and drops empty ones, so input that falls entirely outside the surface becomes an empty list, which means a full present. — [merge commit diff (wgpu-core/src/present.rs)](https://github.com/gfx-rs/wgpu/commit/f061efb29a8b28236e0e634c5c0c23a88ff47cae)
- **Vulkan backend:** wgpu enables `VK_KHR_incremental_present` as an *optional* device extension if the adapter supports it, and sets `private_caps.incremental_present`. At present time, if the extension is enabled and the list is non-empty, it chains one `VkPresentRegionKHR` (inside `VkPresentRegionsKHR`) with `VkRectLayerKHR{offset, extent, layer: 0}` onto `VkPresentInfoKHR`. Otherwise the rects are dropped silently. The same chain can also carry `next_present_time` and the user's `set_next_present_chain`. — [merge commit diff (vulkan/adapter.rs, conv.rs, swapchain/native.rs)](https://github.com/gfx-rs/wgpu/commit/f061efb29a8b28236e0e634c5c0c23a88ff47cae)
- **EGL backend:** at init wgpu looks up `eglSwapBuffersWithDamageKHR` if the display advertises `EGL_KHR_swap_buffers_with_damage`, otherwise `eglSwapBuffersWithDamageEXT`. It logs `EGL surface: +/-swap_buffers_with_damage` at debug level. It flips Y because "EGL uses a bottom-left origin" (`y' = height - y - h`). If the call returns FALSE it reports `SurfaceError::Lost`, and with no rects it calls a plain `eglSwapBuffers`. — [merge commit diff (gles/egl.rs)](https://github.com/gfx-rs/wgpu/commit/f061efb29a8b28236e0e634c5c0c23a88ff47cae)
- **DX12 ignores the rects:** "DX12 has dirty rects in `Present1`, but wgpu uses `DXGI_SWAP_EFFECT_FLIP_DISCARD`, which does not allow partial presentation." WGL, Metal, WebGPU and noop also ignore them. — [PR #10152](https://github.com/gfx-rs/wgpu/pull/10152)
- **Testing coverage at merge:** it was tested only in Zed on Linux/Vulkan (Intel Arc, Mesa). "The EGL path has not been tested on hardware." — [PR #10152](https://github.com/gfx-rs/wgpu/pull/10152)
- **Earlier low-level escape hatch:** the PR says it "Partially overlaps `Surface::set_next_present_chain` (#9847) on Vulkan", which lets users chain arbitrary structs onto present. Together with `wgpu_hal::vulkan::Adapter::open_with_callback` (to enable extra extensions), that was the pre-31 way to inject `VkPresentRegionsKHR` yourself. — [PR #10152](https://github.com/gfx-rs/wgpu/pull/10152); [cwfitzgerald in #2869](https://github.com/gfx-rs/wgpu/issues/2869)
- **Before #10152, projects patched wgpu.** Zed used a fork, zed-industries/wgpu#2. Zed's #59441 then got blocked when Zed moved to upstream wgpu: "There's an open issue for adding support for damage control in wgpu which will soon turn 4 years old" (2026-07-07). — [zed#59441](https://github.com/zed-industries/zed/pull/59441)
- **Buffer age / preserved contents, in progress:** PR #11038 "Keep surface contents between presents and report buffer age (DX12 dirty rects)" by @AhmiDarrow was opened 2026-11-20 and is OPEN with REVIEW_REQUIRED (last updated 2026-12-07). It replaces #11036, which was closed. It adds:
  - `SurfaceConfiguration::preserve_contents` (opt-in, default `false`).
  - `SurfaceTexture::buffer_age() -> u32` using the EGL convention (0 = unknown).
  - Per-backend behavior:
    - DX12: switches to `FLIP_SEQUENTIAL` and passes the rects to `Present1`.
    - Vulkan: "wgpu-core starts a kept image in the `PRESENT` state, not `UNINITIALIZED`, so it isn't transitioned from `UNDEFINED` and its contents aren't discarded", and marks the image initialized so the zero-init tracker doesn't clear it.
    - **Metal, GLES, WebGPU: age is always `0`.**

  The author says the wgpu test suite and CTS were not run locally. They validated it on an RTX 3080 (driver 610.88): 34 of 40 presents copied only the damage, with 0 mismatches. Its motivating number: "At 4K that's a 33 MB copy per frame, even when one caret blinked." — [wgpu PR #11038](https://github.com/gfx-rs/wgpu/pull/11038)
- Merged wgpu-core code confirms that unrendered acquired textures are cleared at present ("If the texture was never rendered to, clear it and transition to…"). That is the current discard-on-acquire behavior #11038 works around. — [merge commit diff (wgpu-core/src/present.rs)](https://github.com/gfx-rs/wgpu/commit/f061efb29a8b28236e0e634c5c0c23a88ff47cae)
- A similar API landed in kvark/blade, PR #403 (Oct 2026): Vulkan chains `VkPresentRegionsKHR` and clamps the rects; GLES uses `eglSwapBuffersWithDamage{KHR,EXT}` with a Y flip and falls back to a plain swap if the call fails. This comes from a search-result summary and was not fetched directly. — [blade PR #403](https://github.com/kvark/blade/pull/403)

### Inferences
- In wgpu 31 on Wayland/Vulkan/Mesa, an app can *report* exact damage, so the compositor does less work. But to render only the damaged region, it must keep its own persistent offscreen "last frame" texture, scissor-redraw the damage into it, and then copy the **whole** texture into the swapchain image every frame, because swapchain contents are discarded. This is exactly what GPUI's PR does (see Q5).
- Even if #11038 merges as written, the **GLES/EGL backend will report buffer age 0**, so on the GL path you still can't do in-place partial rendering through wgpu, although `EGL_EXT_buffer_age` is available in Mesa and egl-wayland2 (see Q2). In practice the useful zero-copy partial-render path on Linux would be Vulkan only.
- Because wgpu's present is fire-and-forget, a toolkit cannot tell whether its damage was honored (no extension present, or the EGL fallback). Damage should be treated as a best-effort hint.

### Gaps
- I did not verify whether a wgpu release after 31.0.1, or `trunk`, changed the API shape further. The answer covers the state on 2026-12-17.
- No maintainer review of #11038 is visible yet. I could not find whether its design (opt-in `preserve_contents`) is accepted.

## Q2. How do the lower layers work (Vulkan, EGL, Wayland, Mesa, NVIDIA), and who benefits?

### Takeaway
On Wayland, both paths end in `wl_surface.damage_buffer` (buffer coordinates, top-left origin, wl_surface v4+):
- **Vulkan:** Mesa's WSI (`wsi_common_wayland.c`) loops over `VkPresentRegionKHR.pRectangles`.
- **EGL:** Mesa's `platform_wayland.c` and NVIDIA's egl-wayland/egl-wayland2 flip Y and loop over the rects.

With no rects, all of them send full damage `(0,0,INT32_MAX,INT32_MAX)`. Swap/present damage is only a hint *to the consumer* (the compositor). The client's buffer must still be fully valid. Saving client-side rendering needs buffer age (EGL) or per-image damage bookkeeping (Vulkan), plus optionally `EGL_KHR_partial_update` for tilers.

### Cited Findings
- **Mesa Vulkan WSI (Wayland):** `wsi_wl_swapchain_queue_present(..., const VkPresentRegionKHR *damage)` attaches the buffer. If `wl_surface` version ≥ `WL_SURFACE_DAMAGE_BUFFER_SINCE_VERSION` and the damage has rects, it calls `wl_surface_damage_buffer(x, y, w, h)` per rect (and asserts `layer == 0`). Otherwise it sends `damage_buffer(0,0,INT32_MAX,INT32_MAX)`. On old compositors without `damage_buffer`, "we deliberately ignore the damage region and post maximum damage, because we are unaware how to map the damage region from the buffer local coordinate space to the surface local coordinate space". `wsi_common.c` extracts `VkPresentRegionsKHR` from the `pNext` chain. — [Mesa wsi_common_wayland.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/vulkan/wsi/wsi_common_wayland.c); [Mesa wsi_common.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/vulkan/wsi/wsi_common.c)
- **Mesa Vulkan drivers advertising `KHR_incremental_present = true`:** anv (Intel), radv (AMD), nvk (NVIDIA open), turnip (Qualcomm). — [anv_physical_device.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/intel/vulkan/anv_physical_device.c); [radv_physical_device.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/amd/vulkan/radv_physical_device.c); [nvk_physical_device.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/nouveau/vulkan/nvk_physical_device.c); [tu_device.cc](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/freedreno/vulkan/tu_device.cc)
- **Real-world proof on Mesa Vulkan/Wayland:** a `WAYLAND_DEBUG=1` trace of Zed with the patch shows `{mesa vk display queue} -> wl_surface#28.damage_buffer(504, 167, 3, 34)` for a caret, compared with `damage_buffer(0, 0, 2147483647, 2147483647)` without it. — [zed#59441](https://github.com/zed-industries/zed/pull/59441)
- **VkPresentRegionKHR spec:** `rectangleCount` is "the number of rectangles in pRectangles, or zero if the entire image has changed and should be presented". Each rect "is a rectangle of the given image that has changed since the last image was presented". Rects "must be specified relative to VkSurfaceCapabilitiesKHR::currentTransform, regardless of the swapchain's preTransform". — [VkPresentRegionKHR refpage](https://docs.vulkan.org/refpages/latest/refpages/source/VkPresentRegionKHR.html)
- `VK_KHR_incremental_present` is device extension #85, revision 2, and requires `VK_KHR_swapchain`. A search-result summary of the refpage says it is modeled on `EGL_KHR_swap_buffers_with_damage`, and that if all rects have zero area the presentation engine may skip updating. I did not verify this against the spec text. — [VK_KHR_incremental_present refpage](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_incremental_present.html)
- **Mesa EGL on Wayland:** `try_damage_buffer()` converts EGL's bottom-left rects with `y' = Height - y - h` and calls `wl_surface_damage_buffer`. With `n_rects == 0` it sends full damage, and on old compositors it falls back to full `wl_surface_damage`. The Wayland (dri2) and swrast platforms always set `EXT_buffer_age` and `EXT_swap_buffers_with_damage`. `eglapi.c` also exposes `EGL_KHR_swap_buffers_with_damage` whenever the EXT version is present. — [Mesa platform_wayland.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/egl/drivers/dri2/platform_wayland.c); [Mesa eglapi.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/egl/main/eglapi.c)
- **Mesa `EGL_KHR_partial_update`** is only exposed when the gallium screen implements `set_damage_region` (`if (...->set_damage_region) disp->Extensions.KHR_partial_update = EGL_TRUE`). Mesa enforces the spec rule that `eglSetDamageRegionKHR` fails unless the buffer age was read first (`if (surf->SetDamageRegionCalled || !surf->BufferAgeRead)`). — [Mesa egl_dri2.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/egl/drivers/dri2/egl_dri2.c); [Mesa eglapi.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/egl/main/eglapi.c)
- **NVIDIA egl-wayland (EGLStream/dmabuf, v1):** `wlEglSendDamageEvent` sends `wl_surface_damage_buffer` per rect with an inverted Y ("Coordinate systems are flipped between eglSwapBuffersWithDamage and wl_surface_damage_buffer"). When it uses its internal "damage thread", it calls `wlEglSendDamageEvent(surface, NULL, 0)`, which is full damage. — [NVIDIA/egl-wayland wayland-eglsurface.c](https://github.com/NVIDIA/egl-wayland/blob/master/src/wayland-eglsurface.c); [wayland-eglswap.c](https://github.com/NVIDIA/egl-wayland/blob/master/src/wayland-eglswap.c)
- **NVIDIA egl-wayland2** (newer, dmabuf-based) also maps rects to `wl_surface_damage_buffer` with a Y flip, and implements `EGL_BUFFER_AGE_KHR` from `swapchain->current_back->buffer_age`. — [NVIDIA/egl-wayland2 wayland-surface.c](https://github.com/NVIDIA/egl-wayland2/blob/main/src/wayland/wayland-surface.c)
- **EGL_KHR_partial_update spec:** *surface damage* (swap_buffers_with_damage) is the area that changed between front and back buffer, "useful only to the consumer". *Buffer damage* (partial_update) is what changed in this particular buffer since it was last used, "only useful to the producer". The two "do not materially interact", and using both is recommended. Coordinates are "relative to the lower left corner of the surface". Calling `eglSetDamageRegionKHR` without querying `EGL_BUFFER_AGE_KHR` is `EGL_BAD_ACCESS`. The spec contrasts this with `EGL_BUFFER_PRESERVED`, which "typically implies an expensive full-frame copy". — [EGL_KHR_partial_update](https://registry.khronos.org/EGL/extensions/KHR/EGL_KHR_partial_update.txt)
- **Swap damage is only a hint, and the full buffer must be valid.** A Chromium reviewer (piman) on the `eglSwapBuffersWithDamageKHR` CL: with this function "the whole area has to be correctly defined, either using buffer age, or with EGL_SWAP_BEHAVIOR == EGL_BUFFER_PRESERVED, or by redrawing it", unlike `eglPostSubBufferNV`. — [Chromium CL 2302393002](https://codereview.chromium.org/2302393002/)
- **Why `wl_surface.damage_buffer` exists:** EGL could not convert damage into surface coordinates because it doesn't know the transformed buffer's dimensions, so damage in buffer coordinates was added (wl_surface v4). — [Chromium-mirrored wayland commit](https://chromium.googlesource.com/external/wayland/wayland/+/3384f69ecf043d62a4e036c0353c2daa01d7c4d0)
- **Buffer age semantics:** EGL_EXT_buffer_age reports how many frames ago a buffer's content was presented. To repaint a reused buffer, accumulate frame damage over the last *age* frames. With double buffering the age is 2. — [emersion, "Intro to damage tracking"](https://emersion.fr/blog/2019/intro-to-damage-tracking/)
- **Two independent savings:** iced#367 (2020) describes "two optimizations made possible by tracking damage: in the desktop compositor (you just tell it the region) and in the application (a bit more tricky…)". — [iced#367](https://github.com/iced-rs/iced/issues/367)

### Inferences
- Reporting damage alone (wgpu 31 `present_with_damage` with full redraw) lowers **compositor** work. That means less composition, partial KMS updates and PSR2 selective update. Saving **app** GPU and power additionally needs (a) redraw restricted to damage and (b) a valid full image, which means buffer age or an extra copy. Zed's measurements (Q3) mix both effects.
- Vulkan has no buffer-age query. Vulkan apps (GTK, #11038's design) keep their own per-swapchain-image damage history, using the image index from `vkAcquireNextImageKHR`. This only works if the image is transitioned from `PRESENT_SRC_KHR` rather than `UNDEFINED`, which wgpu does not do today (see Q1).
- Multiple rects go through Mesa and egl-wayland unchanged, one `damage_buffer` per rect, with no bounding-box merge. Merging policy is up to the app and compositor.

### Gaps
- **NVIDIA proprietary Vulkan driver on Linux:** I found no primary source on whether it exposes `VK_KHR_incremental_present` *and* forwards the regions into `wl_surface.damage_buffer` (NVIDIA's Vulkan WSI is closed source). PR #11038's author reports that an RTX 3080 driver 610.88 "doesn't expose" `VK_KHR_incremental_present`, but that test was on Windows (DX12/Vulkan), not Wayland. Check vulkan.gpuinfo.org and run a `WAYLAND_DEBUG=1` test on NVIDIA. — [wgpu PR #11038](https://github.com/gfx-rs/wgpu/pull/11038)
- I did not enumerate which gallium drivers implement `set_damage_region` (needed for `EGL_KHR_partial_update`). Code search against the GitHub mirror returned nothing.
- I could not quote the Vulkan spec's normative statement on whether the presentation engine may ignore regions, or whether undamaged pixels must still be valid. The refpage didn't state it. wgpu's own doc assumes the whole image must be valid.

## Q3. How do compositors use client damage? Power/PSR evidence?

### Takeaway
All the major Wayland compositor stacks track damage, and their DRM backends pass output damage down to the kernel as `FB_DAMAGE_CLIPS`: wlroots (sway etc.), Mutter, KWin, Smithay (cosmic-comp, niri) and Hyprland's Aquamarine. In drivers that support it (amdgpu DCN>301, i915 PSR2 selective fetch), that enables PSR2 selective updates. I found no published compositor-side-only power measurement. The only hard numbers are app-side measurements from Zed/GPUI damage work, which include the compositor's share.

### Cited Findings
- **wlroots** `backend/drm/atomic.c` has `create_fb_damage_clips_blob(...)`, which clips the output damage region to the buffer and sets the primary plane's `FB_DAMAGE_CLIPS` when `WLR_OUTPUT_STATE_DAMAGE` is committed. — [wlroots atomic.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/backend/drm/atomic.c)
- **wlroots damage model:** accumulate per-surface frame damage on commit (`wlr_surface_get_effective_damage`), transform it to output-buffer space, and derive the repaint region from buffer age. Old and new positions must be damaged on moves, and the whole surface on map/unmap. Damage regions get fragmented ("Swiss cheese"), so it simplifies them, and "it would even be faster to just disable damage tracking and redraw the whole thing" for very fragmented damage. — [emersion blog](https://emersion.fr/blog/2019/intro-to-damage-tracking/)
- **Mutter** `meta-kms-impl-device-atomic.c` sets `META_KMS_PLANE_PROP_FB_DAMAGE_CLIPS_ID` from the plane assignment's `fb_damage` ("[atomic] Setting %d damage clips on %u"). Client damage enters through `meta_surface_actor_wayland_process_damage`. — [Mutter meta-kms-impl-device-atomic.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/backends/native/meta-kms-impl-device-atomic.c); [Mutter meta-surface-actor-wayland.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/compositor/meta-surface-actor-wayland.c)
- **KWin:** MR !3548 "backends/drm: add support for FB_DAMAGE_CLIPS". Its rationale: it lets the kernel optimize buffer copies (network/USB displays) and "power draw when panel self refresh 2 is used". `drm_plane.cpp` binds `FB_DAMAGE_CLIPS`. — [KWin MR !3548](https://invent.kde.org/plasma/kwin/-/merge_requests/3548); [KWin drm_plane.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/backends/drm/drm_plane.cpp)
- **KWin still repaints QML clients fully:** KDE bug 512338 (Nov 2025) asks whether KWin will support partial updates for QML windows "instead of full-surface repaint every frame". This is a Qt Quick client-side limitation. — [KDE bug 512338 (mail archive)](http://www.mail-archive.com/kde-bugs-dist@kde.org/msg1114527.html)
- **Smithay:** `src/backend/drm/surface/atomic.rs` references `FB_DAMAGE_CLIPS`. Smithay's `OutputDamageTracker` computes damage per render element from element id and commit counter. Its `DrmCompositor`, the direct-scanout and plane-assignment path, keeps its own tracker over the swapchain slot's age. The tracker subtracts opaque regions of elements in front. — [Smithay repo](https://github.com/Smithay/smithay); [smithay docs (surface.rs)](https://docs.rs/smithay/latest/src/smithay/backend/renderer/element/surface.rs.html); [nori PR #283 (search summary)](https://github.com/Deliveos/nori/pull/283); [scoot PR #868 (search summary)](https://github.com/scoot-sh/scoot/pull/868)
- **cosmic-comp** uses Smithay's direct scanout, for example disabling it in an HDR experiment branch (May 2026). — [cosmic-comp#1384](https://github.com/pop-os/cosmic-comp/issues/1384)
- **Hyprland (Aquamarine backend):** `src/backend/drm/impl/Atomic.cpp`, `Props.cpp` and `include/aquamarine/backend/DRM.hpp` reference `FB_DAMAGE_CLIPS`. — [hyprwm/aquamarine](https://github.com/hyprwm/aquamarine)
- **Kernel side:**
  - An amdgpu patch adds `FB_DAMAGE_CLIPS` for DCN ASICs newer than DCN301, converting clips into DC dirty rects "for PSR selective updates".
  - i915 PSR2 selective fetch consumes plane damage (2026 patches touch `intel_psr2_sel_fetch_update`).
  - ChromeOS Ozone/DRM added "psr2 damage rects" via `fb_damage_clips`.

  — [amd-gfx patch](https://www.mail-archive.com/amd-gfx@lists.freedesktop.org/msg85784.html); [i915 patch thread (2026)](https://ratatoskr.run/dri-devel/2026/07/17199100/t); [chromium ozone psr2 damage rects](https://groups.google.com/a/chromium.org/g/ozone-reviews/c/v0oc4_fGw9Y)
- **Measured end-to-end gains (app plus compositor), all Intel GPUs on sway:**
  - **zed#59441** (Intel, sway). Upstream Zed: 50–60% GPU usage ("70/30 split between zed/sway"), 2–3 W GPU / 12–13 W package, 80–90% CPU. With damage tracking and partial redraw: 5–10% GPU, "0.3-5 / 8-9 W" (GPU/package; the GPU figure is written ambiguously), 30–50% CPU. With a depth-buffer prototype alone, GPU usage went from ~50–60% to ~20–30%. — [zed#59441](https://github.com/zed-industries/zed/pull/59441)
  - **gpui#334:** "GPU usage drops from ~25% to ~3% (Intel Arc, sway)", measured on top of Zed's depth-buffer work. — [zed-industries/gpui#334](https://github.com/zed-industries/gpui/pull/334)
  - **zed#62455** (cameron1024): skipping presents of unchanged frames cut "GPU utilization and power draw … by ~7x" in a hover case. — [zed#62455](https://github.com/zed-industries/zed/pull/62455)
- **Unmeasured claims:** Alacritty's damage PR says reporting damage "should significantly reduce compositing workload" (no benchmark). Freya#2400 cites an Intel support article on PSR power savings. — [alacritty#2724](https://github.com/alacritty/alacritty/pull/2724); [freya#2400](https://github.com/marc2332/freya/issues/2400)
- **Cost of not sending damage:** a nordend-fm issue (Nov 2026) notes that without damage, Mesa marks the full surface damaged, which is 8.3 Mpx per frame at 3840×2160. It was fixed in their 0.11.0 by passing the changed tiles to `eglSwapBuffersWithDamageKHR`. — [nordend-fm#75](https://github.com/0rgl/nordend-fm/issues/75)

### Inferences
- The chain "client damage → compositor output damage → `FB_DAMAGE_CLIPS` → PSR2 selective update" is implemented end to end in every major compositor's KMS backend. Its value is largest on laptop eDP panels with PSR2 (Intel, recent AMD). On a desktop GPU driving an external monitor, the gain is mostly less GPU composition work.
- When a single opaque toplevel is direct-scanned-out (fullscreen, or an overlay plane), the compositor does no composition at all, and client damage then mainly feeds `FB_DAMAGE_CLIPS`/PSR.

### Gaps
- No public, controlled measurement isolates *compositor-only* savings (an app that reports damage but redraws fully, compared with full damage) in GNOME, KDE or wlroots. The Zed numbers combine app and compositor effects.
- No primary source checked for Hyprland's own (non-Aquamarine) damage tracking details, or for Mutter's handling of direct scanout combined with damage.

## Q4. Prior art: GTK4, Qt, Firefox, Chromium, Alacritty, foot, Smithay

### Takeaway
Mature non-Rust stacks do both halves:
- GTK4 uses Vulkan incremental present plus per-image damage history.
- Firefox WebRender uses EGL buffer age plus swap-with-damage, after years of bugs.
- Chromium uses partial swap and `damage_buffer`.

foot is the reference SHM client: it does its own buffer-age bookkeeping and copies the last frame's damage, on a worker thread when possible, and scrolls the buffer by moving the memfd offset. Alacritty reports damage to the compositor (since 0.11) but its buffer-age partial redraw PR has been open since 2022. Qt Quick still sends full damage (KDE bug above).

### Cited Findings
- **GTK4 (`gdk/gdkvulkancontext.c`):**
  - It enables `GDK_VULKAN_FEATURE_INCREMENTAL_PRESENT` if `VK_KHR_incremental_present` is supported. It can be disabled with the debug flag "incremental-present: Do not send damage regions".
  - Each frame's damage is unioned into `priv->regions[i]` for **every** swapchain image. At acquire, `regions[image_index]` is added to the frame's paint region, which is per-image buffer-age emulation. At present it fills `VkPresentRegionsKHR` from the frame damage.
  - This dates to 2019 (Georges Stavracas, "Incremental present in GTK4").

  — [GTK gdkvulkancontext.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/gdkvulkancontext.c); [GNOME commits list 2019](https://mail.gnome.org/archives/commits-list/2019-October/msg01700.html); [feaneron.com blog (could not fetch, DNS error)](https://feaneron.com/2019/10/05/incremental-present-in-gtk4/)
- **Firefox WebRender:**
  - Bug 1484812 / D51517 added `EGL_KHR_swap_buffers_with_damage`. Bug 1620076 / D61062 added "Partial compositing (damage) with EGL_EXT_buffer_age in WebRender". WebRender was designed around Windows, where the OS copies the previous frame, so for EGL it renders the union of the previous and current damage.
  - Bug 1656533: partial damage only worked with buffer age 2. Wayland typically has ~3 buffers and X11 ~4, and GNOME/X11 reported ages like 14. The fix kept 2 frames of history (age ≤ 3), and any older age means a full redraw.
  - Bug 1648872: Wayland partial present never worked in official builds because of GTK3 version checks.
  - Bug 1640858: video glitch from a wrong damage calculation.
  - Bug 1743051: NVIDIA/X11 reports wrong damage after suspend/resume.
  - Debug prefs: `gfx.webrender.max-partial-present-rects` (0 disables) and `gfx.webrender.allow-partial-present-buffer-age`.

  — [bmo 1590586](https://bugzilla.mozilla.org/show_bug.cgi?id=1590586); [bmo 1620076](https://bugzilla.mozilla.org/show_bug.cgi?id=1620076); [bmo 1656533](https://bugzilla.mozilla.org/show_bug.cgi?id=1656533); [bmo 1648872](https://bugzilla.mozilla.org/show_bug.cgi?id=1648872); [bmo 1640858](https://bugzilla.mozilla.org/show_bug.cgi?id=1640858); [bmo 1743051](https://bugzilla.mozilla.org/show_bug.cgi?id=1743051); [bmo 1682230](https://bugzilla.mozilla.org/show_bug.cgi?id=1682230); [Val Packett's Firefox contributions](https://val.packett.cool/contrib/firefox/)
- **Chromium:**
  - It supports partial swap via `eglSwapBuffersWithDamageKHR` (CL 2302393002).
  - Ozone/Wayland's `WaylandBufferManagerHost::DamageBuffer()` calls `UpdateBufferDamageRegion(damage_region, size)`, and Ozone switched to `wl_surface_damage_buffer` in 2018 (Igalia PR #488, a Weston flicker fix).
  - Partial swap on Linux was at one point gated by the GPU workaround `disable_post_sub_buffers_for_onscreen_surfaces`.

  — [Chromium CL](https://codereview.chromium.org/2302393002/); [wayland_buffer_manager_host.cc](https://chromium.googlesource.com/chromium/src/+/fcf6d0d887921cc6476da40c265dbbed61c4dc44/ui/ozone/platform/wayland/host/wayland_buffer_manager_host.cc); [Igalia/chromium#488](https://github.com/Igalia/chromium/pull/488); [meta-browser commit](https://github.com/OSSystems/meta-browser/commit/2b106e8e21307fc97987d2b8d69749deb78f0a47)
- **Alacritty:** the 0.11.0 changelog says "Track and report surface damage information to Wayland compositors". The original PR #2724 was closed and the feature landed differently. PR #5863 "Use buffer age to perform partial rendering" (GLX/EGL buffer age) has been **open since 2022-02-07**. Its known issues include glyphs drawing outside their boundaries and config reload invalidation. — [Alacritty CHANGELOG](https://github.com/alacritty/alacritty/blob/master/CHANGELOG.md); [alacritty#2724](https://github.com/alacritty/alacritty/pull/2724); [alacritty#5863](https://github.com/alacritty/alacritty/pull/5863)
- **foot** (CPU rendering with pixman into wl_shm), from `render.c`:
  - **Damage per row and cell:** foot tracks dirty rows and cells and `wl_surface_damage_buffer`s only the updated rows.
  - **Buffer age:** each SHM buffer carries `buf->age`. With age 0 a full repaint is needed. With age 1, `reapply_old_damage()` copies only the rows that were dirty last frame from the previous buffer (subtracting this frame's damage). With age > 1 it `memcpy`s the whole previous buffer.
  - **Scroll damage:** `DAMAGE_SCROLL`/`SCROLL_REVERSE` entries are rendered with `shm_scroll()`. On 64-bit with `FALLOC_FL_PUNCH_HOLE`, this moves the buffer's offset inside a memfd instead of `memmove`ing pixels.
  - **Slow buffer release:** if the compositor doesn't release buffers immediately for more than 10 frames, foot logs "compositor is not releasing buffers immediately; expect lower rendering performance" and enables **pre-apply-damage**. This copies the last frame's damage into the next buffer in a worker thread as soon as the compositor releases it, which reduces latency.

  — [foot render.c](https://codeberg.org/dnkl/foot/src/branch/master/render.c); [foot shm.c](https://codeberg.org/dnkl/foot/src/branch/master/shm.c)
- **foot.ini `damage-whole-window`:** "If disabled, foot will only 'damage' updated rows. There is normally *no* reason to enable this. However, it has been seen to workaround an issue with _fractional scaling_ in _Gnome_." Enabling it "is likely to increase CPU and/or GPU usage (by the compositor, not by foot), and may have a negative impact on battery life." — [foot.ini(5)](https://codeberg.org/dnkl/foot/src/branch/master/doc/foot.ini.5.scd)
- **Smithay** (compositor side): see Q3. Per-element damage, buffer-age-based repaint and direct scanout in `DrmCompositor`. — [smithay docs](https://docs.rs/smithay/latest/src/smithay/backend/renderer/element/surface.rs.html)

### Inferences
- foot shows that for a CPU/SHM renderer, the "own your buffers" model (wl_shm pools with known age) gives perfect control. GPU swapchains need the API support that wgpu is only now adding.
- Firefox's history suggests that a robust implementation should keep a bounded damage history (2–3 frames), treat any larger or unknown age as a full redraw, and offer a kill switch, because driver/compositor buffer-age reporting is a known source of glitches.

### Gaps
- Qt (Qt Quick / RHI) Wayland damage support: no primary source checked beyond the KDE bug report saying QML surfaces are fully damaged every frame.
- The GTK4 blog post could not be fetched (DNS failure), so GTK's measurements, if any, are unknown.

## Q5. Which Rust UI frameworks do partial redraw or report damage?

### Takeaway
As of 2026-12-17, **no major Rust GPU UI framework ships compositor damage reporting through wgpu in a released version**. GPUI is closest, with an open PR (zed-industries/gpui#334, 2026-12-10) built on wgpu 31's `present_with_damage`. Slint is the most mature: its software renderer has partial rendering with `RepaintBufferType`, its Skia renderer uses buffer age, and its winit-software backend presents with damage via softbuffer. iced's tiny-skia (CPU) backend has damage tracking. egui, Xilem/Vello and Freya have open issues only.

### Cited Findings
- **GPUI / Zed timeline:**
  - zed#53932 "gpui: Track and forward damage regions": closed.
  - zed#59441 (2026-06-16, scene diffing, wgpu fork): closed 2026-08-08 because it was blocked on upstream wgpu.
  - zed#62455 (cameron1024, env-gated `GPUI_EXPERIMENTAL_PARTIAL_RENDER`; "there is no wgpu API to get the current swapchain texture age"): closed 2026-10-30 ("we are now taking a different approach").
  - zed#67194 (2026-11-19): moved to **zed-industries/gpui#334** "gpui: Redraw and present only the damaged region on Linux", **OPEN** since 2026-12-10.

  — [zed#59441](https://github.com/zed-industries/zed/pull/59441); [zed#62455](https://github.com/zed-industries/zed/pull/62455); [zed#67194](https://github.com/zed-industries/zed/pull/67194); [gpui#334](https://github.com/zed-industries/gpui/pull/334)
- **gpui#334 design:**
  - `SceneDamage::between` diffs the paint ops of consecutive scenes. It is order-tolerant and re-syncs after insertions.
  - Animated sprites damage both their old and new positions.
  - The renderer keeps the last frame in a separate texture, clears and redraws the damage under a scissor, **copies the result into the swapchain image**, and presents with damage. Unchanged frames are not presented, and `PresentOutcome` lets Wayland commit without waiting for a frame callback that would never come.
  - It is enabled when the surface supports `COPY_DST`, on Wayland and X11 only.
  - Stated limitation: "The swapchain image doesn't keep the previous frame, so each present still copies the full window into it. Copying only the stale region would need wgpu to stop discarding swapchain contents on acquire."
  - Verified with `WAYLAND_DEBUG=1 … | grep damage_buffer`.

  — [gpui#334](https://github.com/zed-industries/gpui/pull/334); [zed#67194](https://github.com/zed-industries/zed/pull/67194)
- **The original GPUI issue,** zed-industries/gpui#54 "Excessive display server repaints from missing damage/present regions", is still open and lists the APIs per platform (Vulkan `VkPresentRegionsKHR`, EGL `EXT_swap_buffers_with_damage`, Metal `setNeedsDisplayInRect`). — [gpui#54](https://github.com/zed-industries/gpui/issues/54)
- **Slint:**
  - The software renderer's `RepaintBufferType` has `NewBuffer` (full redraw), `ReusedBuffer` (dirty regions only) and `SwappedBuffers` (multi-buffer history). Set it with `SoftwareRenderer::new_with_repaint_buffer_type` / `set_repaint_buffer_type`. `render` returns the rendered `PhysicalRegion`.
  - Per DeepWiki (secondary), the dirty region holds up to 3 rects.
  - Issue #13599 (1.18.1): Skia software rendering "uses buffer-age partial rendering" and breaks when the surface is discarded while still reporting `buffer_age == 1`.
  - PR #12656 adds aligned dirty regions for panels with alignment restrictions.

  — [Slint software_renderer docs](https://docs.slint.dev/latest/docs/rust/slint/platform/software_renderer/); [Slint SoftwareRenderer](https://docs.slint.dev/latest/docs/rust/slint/platform/software_renderer/struct.SoftwareRenderer); [DeepWiki Slint software renderer](https://deepwiki.com/slint-ui/slint/3.1-software-renderer); [slint#13599](https://github.com/slint-ui/slint/issues/13599); [slint#12656](https://github.com/slint-ui/slint/pull/12656)
- **Slint winit-software on Wayland** calls softbuffer's `present_with_damage()`. Bug #12752 (closed 2026-08-02): with two distant dirty rects, the *bounding box* was presented, so stale buffer content showed in the gap. — [slint#12752](https://github.com/slint-ui/slint/issues/12752)
- **Slint Skia + WGPU:** installing a rendering notifier (needed to share Slint's wgpu device) "disables partial rendering entirely" (`partial_rendering_state()` in `internal/renderers/skia/lib.rs`). Issue #13203 is open. — [slint#13203](https://github.com/slint-ui/slint/issues/13203)
- **iced:**
  - The `iced_tiny_skia` CPU backend has damage tracking (changelog entries #1854, #2651, #2964).
  - Open perf issues #3576 (2026-12-10: large quads crossing k damage rects get fully rasterized k times; 9.8 Mpx rasterized for 1.0 Mpx of damage) and #3556 (many small damage regions redraw every layer 20+ times).
  - The general wgpu-path issue #367 "Damage tracking / partial present" has been open since 2020.

  — [iced CHANGELOG](https://github.com/iced-rs/iced/blob/master/CHANGELOG.md); [iced#3576](https://github.com/iced-rs/iced/issues/3576); [iced#3556](https://github.com/iced-rs/iced/issues/3556); [iced#367](https://github.com/iced-rs/iced/issues/367)
- **egui:** issue #8790 (open, 2026-10-27): eframe (glow) "clears and repaints the whole window and presents it with plain `swap_buffers`". `WAYLAND_DEBUG` shows full `damage_buffer(0,0,2147483647,2147483647)`. A prototype gets e.g. `damage_buffer(362, 25, 14, 22)` for a spinner. Target: i.MX8/i.MX6 Vivante on Weston. — [egui#8790](https://github.com/emilk/egui/issues/8790)
- **Xilem/Masonry:** tracking issue #789 "Tracking issue for damage regions" (open since 2024-12-14). It says damage regions "aren't currently implemented". Concerns: bug surface from wrong widget regions, complexity, and widgets painting outside their layout box. — [xilem#789](https://github.com/linebender/xilem/issues/789)
- **Freya:** #2360 implemented incremental painting (damage regions, Skia). #2400 "Report damage regions to system compositor" is open (2026-10-12). — [freya#2400](https://github.com/marc2332/freya/issues/2400)
- **Smaller or emerging projects reacting to wgpu 31:** frust-rs/frust#93 "damage-aware presentation via wgpu present_with_damage (gfx-rs/wgpu#10152)", vanyastaff/flui#3408 and #3460, and water-rs/waterui#2558 "from nami signals to partial present". — [frust#93](https://github.com/frust-rs/frust/issues/93); [flui#3408](https://github.com/vanyastaff/flui/issues/3408); [flui#3460](https://github.com/vanyastaff/flui/issues/3460); [waterui#2558](https://github.com/water-rs/waterui/issues/2558)

### Inferences
- The open niche is a Rust toolkit that is damage-first by design: retained scene, exact per-frame damage, scissored partial GPU redraw, `present_with_damage`, and buffer-age reuse once #11038 lands. GPUI is the only serious contender racing for it, and its work is still an open PR. Contributing to or depending on wgpu #11038 is strategically important.
- iced's and Slint's issues show that fragmented multi-rect damage is a real performance and correctness trap. Choose a merge policy, for example a few rects or a bounding box when the overhead is too high, and make sure the presented damage equals what was actually redrawn.

### Gaps
- Makepad and Floem: GitHub issue search for "damage" found nothing relevant (Floem returned no issues). I did not inspect their renderers. Makepad has its own non-wgpu renderer.
- Vello: no issue on partial or damage rendering found ("damage" search returned only unrelated issues). See Q6 inferences.
- I did not verify whether softbuffer itself merges rects into a bounding box on Wayland (the Slint bug suggests that something in the chain did).

## Q6. Pitfalls

### Takeaway
The main traps:
- **Multi-buffer age:** damage must be accumulated over the last *age* frames. Unknown age means a full redraw.
- **wgpu 31 has no buffer age:** its discard-on-acquire forces an offscreen copy.
- **Fragmented damage:** too many rects cost more than they save.
- **Content outside layout bounds:** glyph overhang, shadows and AA bleed.
- **Coordinate spaces:** buffer vs surface vs output, with fractional scaling.
- **Surface invalidation:** resize, suspend or occlusion can invalidate contents while age still claims they are valid.
- MSAA and compute-based full-scene renderers (Vello) also need care.

### Cited Findings
- **Buffer age with N buffers:** Firefox originally assumed age 2, which broke on X11 and on GNOME, where ages varied (1, 2, 3, 14). The fix was to keep 2 frames of history and do a full redraw beyond that. — [bmo 1656533](https://bugzilla.mozilla.org/show_bug.cgi?id=1656533)
- **Stale "valid" buffers:** in Slint, after a long inactive period the compositor/DWM discarded the surface while `buffer_age == 1` was still reported, which left unpainted regions. Alacritty and zed both had "stale content after resize with damage tracking" fixes (alacritty#9000). Firefox on NVIDIA/X11 had wrong damage after suspend/resume. — [slint#13599](https://github.com/slint-ui/slint/issues/13599); [alacritty#9000](https://github.com/alacritty/alacritty/pull/9000); [bmo 1743051](https://bugzilla.mozilla.org/show_bug.cgi?id=1743051)
- **wgpu discards contents and has no age:** "requires going through an external texture because there is no wgpu API to get the current swapchain texture age" (zed#62455). gpui#334 still copies the full window into the swapchain each present. PR #11038 quantifies a 33 MB copy per frame at 4K. — [zed#62455](https://github.com/zed-industries/zed/pull/62455); [gpui#334](https://github.com/zed-industries/gpui/pull/334); [wgpu#11038](https://github.com/gfx-rs/wgpu/pull/11038)
- **Scissor granularity:** "each draw only supports a single scissor rect": without one draw pass per rect, everything coalesces into a bounding box, "which in practice can be essentially the whole screen". — [zed#62455](https://github.com/zed-industries/zed/pull/62455)
- **Fragmentation cost:** wlroots simplifies fragmented damage. iced tiny-skia rasterizes large quads once per damage rect (9.8 Mpx for 1.0 Mpx of damage). — [emersion blog](https://emersion.fr/blog/2019/intro-to-damage-tracking/); [iced#3576](https://github.com/iced-rs/iced/issues/3576)
- **Bounding-box presentation shows stale content:** if you present a bounding box but only redrew the rects inside it, the gap shows old frames (slint#12752). Presented damage must not exceed what is valid in the buffer. — [slint#12752](https://github.com/slint-ui/slint/issues/12752)
- **Painting outside layout bounds:** this is a Xilem concern, and Alacritty's known issue is "Glyphs which draw outside of their boundaries are not properly updated". Moves must damage both the old and new positions, and animated sprites the same (gpui#334). — [xilem#789](https://github.com/linebender/xilem/issues/789); [alacritty#5863](https://github.com/alacritty/alacritty/pull/5863); [emersion blog](https://emersion.fr/blog/2019/intro-to-damage-tracking/); [gpui#334](https://github.com/zed-industries/gpui/pull/334)
- **Coordinate spaces and scaling:** there are three spaces (buffer-local, surface-local, output-buffer-local). For example, a 100×200 surface at scale 2 with a 90° transform has a 400×200 buffer. Use `damage_buffer`, not `damage`: Mesa ignores rects and sends full damage on pre-v4 surfaces precisely because it can't map buffer to surface coordinates. foot needed `damage-whole-window` to work around a GNOME fractional-scaling issue. Vulkan rects are relative to `currentTransform`. — [emersion blog](https://emersion.fr/blog/2019/intro-to-damage-tracking/); [Mesa wsi_common_wayland.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/vulkan/wsi/wsi_common_wayland.c); [foot.ini(5)](https://codeberg.org/dnkl/foot/src/branch/master/doc/foot.ini.5.scd); [VkPresentRegionKHR](https://docs.vulkan.org/refpages/latest/refpages/source/VkPresentRegionKHR.html)
- **EGL Y-flip:** EGL rects are bottom-left origin. wgpu, Mesa and egl-wayland all flip, so off-by-one or flip bugs are a risk on custom paths. — [wgpu merge diff](https://github.com/gfx-rs/wgpu/commit/f061efb29a8b28236e0e634c5c0c23a88ff47cae); [Mesa platform_wayland.c](https://gitlab.freedesktop.org/mesa/mesa/-/blob/main/src/egl/drivers/dri2/platform_wayland.c)
- **Frame callbacks when skipping presents:** if an unchanged frame is skipped, a Wayland client waiting on `wl_surface.frame` must still commit or re-arm, otherwise it stalls. gpui#334's `PresentOutcome` exists for this ("commit an unchanged frame without waiting for a frame callback that never comes"). — [gpui#334](https://github.com/zed-industries/gpui/pull/334)
- **Texture integration disables partial rendering** (Slint, when an app-supplied wgpu texture or notifier is present), because the toolkit can't know what the app's texture changed. — [slint#13203](https://github.com/slint-ui/slint/issues/13203)
- **Clear color:** iced tiny-skia needed a fix for "Clearing damaged surface with background color". Partial redraw must clear only the damaged area to the background before redrawing, and this matters especially with transparency. — [iced CHANGELOG #1854](https://github.com/iced-rs/iced/blob/master/CHANGELOG.md)

### Inferences
- **MSAA:** with a multisampled target resolved into the swapchain, partial redraw needs a persistent MSAA texture (load op `Load`, not `Clear`) plus a scissored resolve or copy. Alternatively, re-render the damaged region from scratch with a clear limited to the scissor. A full-surface resolve would defeat the saving. There is no direct source; this is reasoning from wgpu render-pass semantics.
- **Vello:** it renders the whole scene through compute into a storage texture, then blits. Without scene culling to a viewport or tiles, a damage region only saves the blit and compositor work, not the fine rasterization. A damage-first toolkit on Vello would need to render sub-scenes into an offset viewport sized to the damage bounds. No Vello source confirms or plans this.
- **Transparent windows:** damaged pixels must be fully re-rendered including alpha, so clear to transparent under the scissor and don't blend over stale content. Compositors may also re-blend what lies beneath. The surface opaque region (`wl_surface.set_opaque_region`) is a separate hint and should be kept accurate.
- **Fractional scaling (wp_fractional_scale_v1 + viewporter):** the buffer is at physical size, so compute damage in physical pixels and round outward (floor the origin, ceil the extent) to cover AA bleed. `damage_buffer` avoids the client converting to logical coordinates. The compositor's conversion to output space can still round inward, which is the probable cause of the foot/GNOME issue (not confirmed).

### Gaps
- No source found that directly analyzes MSAA or Vello interaction with partial presentation.
- The exact GNOME fractional-scaling damage bug that foot works around was not identified (no Mutter issue number found).
