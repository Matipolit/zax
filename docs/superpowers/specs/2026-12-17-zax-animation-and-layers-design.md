# zax: animation, with opt-in compositor layers

Date: 2026-12-17. Status: approved in conversation (opt-in `.layer()`) and implemented.

## Intent

Make animation general: today only scrolling animates continuously. Any property should be able
to follow a target smoothly, and the two cheapest kinds of motion, moving and fading, should
also be available as compositor work (Wayland subsurfaces) that costs zax no drawing at all.

Priorities as for all of zax: power, then latency, then heavy content.

## Approaches considered

- **Every animated node becomes a subsurface automatically.** Rejected for now. It creates and
  destroys swapchains on the fly (memory, stutter), and how much a layer saves isn't measured.
- **Only in-process animation** (re-place, alpha, redraw the touched pixels). Simple, but large
  moving surfaces cost a redraw of their whole area every frame.
- **Chosen: one API, two backends.** `.offset()` and `.opacity()` animate any view in-process.
  On a view marked `.layer()` the same properties are applied by the compositor: position by
  `wl_subsurface.set_position`, opacity by `wp_alpha_modifier_v1`, and clipping by `wp_viewport`
  cropping. A measured demo decides later whether promotion should become automatic.

## Design

1. **Motion types** (`motion.rs`):
   - `Transition::spring(response, damping)`, closed form for any damping, with SwiftUI's
     parametrization; `Transition::tween(duration, Ease)`; `Transition::glide(rate)`;
     `Transition::none()`.
   - Each channel animates as a function of time. A retarget keeps position and (for springs
     and glides) velocity.
   - Colors interpolate in linear light.
2. **Animated values:**
   - `cx.animated(target, transition) -> Signal<T>` for any `T: Animatable` (`f32`,
     `(f32, f32)`, `Color`).
   - Animations run through a frame-task list in the reactive runtime, stepped at the predicted
     presentation time (`clock.rs`). They're owned by their scope, and once settled they ask for
     no frames.
3. **In-process offset and opacity:**
   - A third change class, transform: no layout, the subtree is re-placed, and opacity
     multiplies quad alpha down the tree.
   - Opacity 0 paints nothing and damages nothing.
4. **Layers** (`.layer()`):
   - **Surface:** the node and its subtree render into their own `wl_subsurface` (sync mode,
     empty input region, a viewport, an alpha modifier) with their own Vulkan swapchain and
     damage history.
   - **Renderer split:** a shared GPU part (device, pipeline, glyph atlas) and per-surface
     targets.
   - **Moving and fading:** a layer root's offset moves the subsurface (in whole logical pixels,
     which Wayland requires), and its content isn't redrawn. Its opacity, combined with that of
     its ancestors, goes to the alpha modifier.
   - **Clipping:** a layer clipped by a scroll area is cropped with the viewport. Fully clipped
     or hidden layers get alpha 0.
   - **Committing:** a frame with only layer moves commits the main surface without a new
     buffer.

## Limits, accepted

- Layers float above everything that isn't in a layer, whatever the tree order.
- Layer positions are whole logical pixels: at scale 1.25, steps of 1.25 physical pixels.
- No rounded-corner clipping of layers. No rotation, and no scaling except by stretching the
  buffer.
- Each layer costs a swapchain (4 buffers of its size).

## Testing

- **Pure tests** for the motion math and the frame clock.
- **Headless `Driver` tests:**
  - animated values settle and stop asking for frames
  - offset and opacity damage only what they touch
  - a layer's content damage goes to the layer, not the main surface
  - moving or fading a layer root damages nothing and only changes the layer's state
- **A real run in the headless KWin,** with a screenshot.
- **`measure.sh`:** a sliding panel with and without `.layer()`.
