# Scroll input on Linux/Wayland and how toolkits turn it into kinetic and smooth-wheel scrolling

Scope: wl_pointer scroll events (wl_seat/wl_pointer v8+), libinput units, KWin/Mutter/wlroots behaviour, fling start/stop (velocity estimation, hold gestures), overscroll during touchpad drag, and frame timing. Sources were read directly (raw source files fetched 2026-12-17 from the main/master branches). Line numbers are not given because they drift; quote the identifiers instead.

Primary source URLs used throughout:
- wayland.xml (core protocol, wl_pointer is now version 11): https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml
- pointer-gestures-unstable-v1.xml: https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/unstable/pointer-gestures/pointer-gestures-unstable-v1.xml
- presentation-time.xml: https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/presentation-time/presentation-time.xml
- GTK 4: https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c , .../gtk/gtkscrolledwindow.c , .../gtk/gtkeventcontrollerscroll.c , .../gdk/wayland/gdkseat-wayland.c , .../gdk/gdkframeclockidle.c
- GTK 3: https://gitlab.gnome.org/GNOME/gtk/-/blob/gtk-3-24/gdk/wayland/gdkdevice-wayland.c
- Chromium: https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc , .../host/wayland_pointer.cc , .../common/wayland_util.cc
- Firefox: https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml , .../widget/gtk/nsWindow.cpp , .../gfx/layers/apz/src/Axis.cpp , .../gfx/layers/apz/src/SimpleVelocityTracker.cpp , .../gfx/layers/apz/src/DesktopFlingPhysics.h
- Qt: https://github.com/qt/qtbase/blob/dev/src/plugins/platforms/wayland/qwaylandinputdevice.cpp , .../qwaylandpointergestures.cpp (the Qt Wayland client plugin now lives in qtbase), https://github.com/qt/qtdeclarative/blob/dev/src/quick/items/qquickflickable.cpp
- KWin: https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/pointer.cpp , .../src/backends/libinput/events.cpp , .../src/backends/libinput/connection.cpp , .../src/backends/libinput/device.cpp , .../src/wayland/pointergestures_v1.cpp , .../src/wayland/seat.cpp
- Mutter: https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/wayland/meta-wayland-pointer.c , .../src/wayland/meta-wayland-versions.h , .../src/backends/native/meta-seat-impl.c
- wlroots: https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/seat/wlr_seat_pointer.c , .../types/wlr_pointer_gestures_v1.c , .../backend/libinput/pointer.c
- libinput: https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/src/libinput.h , .../src/filter-touchpad.c , .../src/evdev-mt-touchpad-gestures.c , .../doc/user/wheel-api.rst , .../doc/user/scrolling.rst

## Q1. wl_pointer scroll events, frame grouping, what a touchpad sends, who does kinetics, and units

### Takeaway
A scroll arrives as a `wl_pointer.frame`-terminated group of `axis_source`, `axis_relative_direction` (v9), `axis_value120` (v8, wheels only), `axis` (surface-local, motion-equivalent units) and `axis_stop`. Accumulate everything until `frame`. Finger scrolling always ends with `axis_stop` on lift. No compositor and not libinput applies kinetic scrolling on Wayland: the client must do it. On KWin, touchpad values are libinput's unaccelerated, 1000-dpi-normalised finger motion times KWin's per-device `ScrollFactor`. A wheel notch is usually 15 (the libinput click angle in degrees) times `ScrollFactor`. On Mutter a notch is 10.

### Cited Findings
**Protocol semantics (wayland.xml, wl_pointer v11)**
- `axis(time, axis, value)`: "value ... is the length of a vector along the specified axis in a coordinate space identical to those of motion events". For touchpads, "the server can choose to emit scroll events where the motion vector is equivalent to a motion event vector". `time` is a "timestamp with millisecond granularity". Axis enum: vertical_scroll=0, horizontal_scroll=1. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `frame` (since 5): "A client is expected to accumulate the data in all events within the frame before proceeding." For a diagonal scroll the compositor sends an optional axis_source, two axis events, then frame. "When a wl_pointer.axis and a wl_pointer.axis_stop event occur within the same frame, this indicates that axis movement in one axis has stopped but continues in the other axis. When multiple wl_pointer.axis_stop events occur within the same frame, this indicates that these axes stopped in the same instance." A frame is sent for every logical group, e.g. "motion, frame, button, frame, axis, frame, axis_stop, frame". — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `axis_source` enum: wheel=0, finger=1, continuous=2 (for example button-based scrolling), wheel_tilt=3 (since v6). Only one is allowed per frame, and it applies to all events in that frame. It "is optional. If the source is unknown for a particular axis event sequence, no event is sent." Ordering relative to axis_discrete/value120 "is not guaranteed". — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- On lift: "If the source is wl_pointer.axis_source.finger, a wl_pointer.axis_stop event will be sent when the user lifts the finger off the device." For wheel, wheel_tilt and continuous sources, axis_stop "may or may not be sent ... clients must not rely on receiving an axis_stop event for these scroll sources and should treat scroll sequences from these scroll sources as unterminated by default." — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `axis_stop(time, axis)` "enables the client to implement kinetic scrolling". "Any wl_pointer.axis events with the same axis_source after this event should be considered as the start of a new axis motion." Its timestamp "may be the same as a preceding wl_pointer.axis event". — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `axis_discrete` is deprecated since v8: it "is not sent to clients supporting version 8 or later". — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `axis_value120(axis, value120)` (since v8): "each multiple of 120 representing one logical scroll step (a wheel detent) ... Clients that rely on discrete scrolling should accumulate the value120 to multiples of 120 before processing the event. The value120 must not be zero." — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `axis_relative_direction(axis, direction)` (since v9): identical=0, inverted=1 ('natural scrolling'). It is "always followed by exactly one axis event with the same axis number within the same wl_pointer.frame". It is meant for widgets such as volume sliders that should follow the physical direction. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- wl_seat and wl_pointer are now version 11 in wayland main. v10 added key state `repeated`; v11 added `wl_pointer.warp`. Neither is scroll-related. KWin advertises `wl_seat` `s_version = 11`; Mutter `META_WL_SEAT_VERSION 10`. — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml), [KWin seat.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/seat.cpp), [Mutter meta-wayland-versions.h](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/wayland/meta-wayland-versions.h)

**What a touchpad sends; who does kinetics**
- libinput: for SCROLL_FINGER (and CONTINUOUS), "libinput guarantees that a scroll sequence is terminated with a scroll value of 0. A caller may use this information to decide on whether kinetic scrolling should be triggered". "The coordinate system is identical to the cursor movement, i.e. a scroll value of 1 represents the equivalent relative motion of 1." If has_axis is non-zero and the value is 0, "the event is a scroll stop event." — [libinput.h](https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/src/libinput.h)
- libinput's docs leave kinetics to the caller: "For events of source finger a caller should calculate the velocity of the scroll motion and upon finger release start a kinetic scrolling motion ... A caller should cancel kinetic scrolling when the pointer leaves the current widget or when a key is pressed." — [libinput scrolling.rst](https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/doc/user/scrolling.rst)
- Peter Hutterer (via the tuxmachines summary): libinput doesn't do kinetic scrolling itself. It only tells the client when fingers are lifted. — [tuxmachines "KDE and GTK/GNOME" (libinput and hold gestures)](https://news.tuxmachines.org/node/153853)
- KWin maps libinput's 0-valued scroll to `axis_stop`. In `PointerInterface::sendAxis` it sends `axis` when `delta != 0`, "else if (version >= WL_POINTER_AXIS_STOP_SINCE_VERSION) send_axis_stop(...)". All axes of one libinput scroll event are emitted before a single `pointerFrame`. No kinetic or momentum code exists in that path. — [KWin pointer.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/pointer.cpp), [KWin connection.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/backends/libinput/connection.cpp)
- So during a two-finger scroll on KWin the client receives, per libinput event: `[axis_relative_direction(v9)] axis_source(finger) axis(t, vertical, dy) [axis(t, horizontal, dx)] frame`. On lift it receives `axis_source(finger) axis_stop(t, vertical) axis_stop(t, horizontal)? frame` (based on the code paths above). The "0-valued axis on lift" exists only inside libinput; on the wire it becomes `axis_stop`. GTK copes either way: its axis_stop handler zeroes that axis's delta and sets `is_scroll_stop`. — [KWin pointer.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/pointer.cpp), [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/wayland/gdkseat-wayland.c)
- Corner case, older KWin: KDE bug 454428 ("Touchpad based kinetic scrolling in gtk applications does not work", reported on 5.24.5). The axis_stop events for the two axes came in separate frames, so "The scrolling stops immediately after lifting the fingers". Fixed by commit e6b5cf28 "core: Batch pointer input device events" (introduces `InputDevice::pointerFrame()`). Version-fixed: Plasma 6.0. — [KDE bug 454428](https://bugs.kde.org/show_bug.cgi?id=454428)
- Chromium still guards against this: "Some compositors (e.g. KWin 5.27) send the axis_stop events of the two axes in separate frames. Only the first one ends the scroll sequence; a second, zero-velocity fling start would cancel the fling just started." — [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)
- GTK's frame flush: when a frame contains `axis_stop` for one axis but a non-zero delta on the other, it is not treated as a stop ("Axes can stop independently, if we stop on one axis but have a delta on the other, we don't count it as a stop event"). If the frame holds value120 data, GTK emits a discrete/value120 event and ignores the pixel delta. — [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/wayland/gdkseat-wayland.c)
- A missing axis_source must be handled: Chromium assumes wheel when an `axis` arrives without an `axis_source` in the same frame ("If we did not receive the axis event source explicitly, set it to the mouse wheel so far"). — [wayland_pointer.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_pointer.cc)

**Units and scaling**
- KWin multiplies both libinput values by the per-device `ScrollFactor` config key (the "scroll speed" setting): `scrollValue()` returns `libinput_event_pointer_get_scroll_value(...) * device()->scrollFactor()`, and `scrollValueV120()` returns `libinput_event_pointer_get_scroll_value_v120(...) * device()->scrollFactor()` (default `m_scrollFactor(1.0)`). This means KWin's `value120` is not always 120 per detent when the user changes scroll speed. — [KWin events.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/backends/libinput/events.cpp), [KWin device.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/backends/libinput/device.cpp)
- KWin to v8+ clients, for wheels: `send_axis_value120(deltaV120)` followed by `send_axis(timestamp, wl_fixed_from_double(delta))`, where `delta` is the libinput wheel value (degrees) times ScrollFactor. Finger and continuous sources get only `send_axis(delta)`. For clients below v8 it accumulates to whole clicks and suppresses events until a full click ("Don't send anything if the client doesn't support high-res scrolling and we haven't accumulated a wheel click's worth of events"). — [KWin pointer.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/pointer.cpp)
- libinput wheel units: "Most wheels provide 24 detents per 360 degree rotation (click angle of 15), others provide 18 detents per 360 degree rotation (click angle 20)". The table shows that a click of angle 15 gives axis value 15, discrete 1, v120 120. A hi-res mouse with click angle 15 and 3 events per click gives axis value 5, v120 40 per event. — [libinput wheel-api.rst](https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/doc/user/wheel-api.rst)
- wlroots passes `libinput_event_pointer_get_scroll_value` (degrees for wheels) as `delta` and `..._v120` as `delta_discrete` straight through. For pre-v8 clients it accumulates value120 into whole steps (`WLR_POINTER_AXIS_DISCRETE_STEP`). — [wlroots backend/libinput/pointer.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/backend/libinput/pointer.c), [wlr_seat_pointer.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/seat/wlr_seat_pointer.c)
- Mutter uses 10 per detent: `#define DEFAULT_AXIS_STEP_DISTANCE wl_fixed_from_int (10)`. For smooth events "multiply the vector with the 10" (the native backend first divides libinput values by `DISCRETE_SCROLL_STEP 10.0`), and for wheel smooth events `value120 = dx * 120`. — [meta-wayland-pointer.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/wayland/meta-wayland-pointer.c), [meta-seat-impl.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/backends/native/meta-seat-impl.c)
- Chromium calls 10 per click the historical convention: "Wayland compositors send axis events with values in the surface coordinate space. They send a value of 10 per mouse wheel click by convention, so clients (e.g. GTK+) typically scale down by this amount" (`kAxisValueScale = 10.0`). GTK 3 indeed does `delta_y = wl_fixed_to_double (value) / 10.0`. On KWin/wlroots this convention is wrong (15 per notch), which is why value120 should be the source of truth for wheels. — [wayland_pointer.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_pointer.cc), [GTK3 gdkdevice-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/gtk-3-24/gdk/wayland/gdkdevice-wayland.c)
- libinput touchpad finger scroll is not accelerated. `touchpad_scroll_filter` calls `touchpad_constant_filter`, which computes `normalize_for_dpi(...)` × `baseline (0.9)` × `TP_MAGIC_SLOWDOWN (0.2968)`. Wheel values are passed through unchanged ("Scroll wheels were not historically accelerated ... do not accelerate wheel events"). — [libinput filter-touchpad.c](https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/src/filter-touchpad.c)
- Natural scrolling on KWin: the `inverted` flag passed to `sendAxis` is `device()->isNaturalScroll()`, and it becomes `axis_relative_direction_inverted`. The axis values themselves are already inverted by libinput. — [KWin connection.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/backends/libinput/connection.cpp), [KWin pointer.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/pointer.cpp)
- How toolkits scale the surface-unit touchpad delta into content pixels: GTK 4 GtkScrolledWindow multiplies `GDK_SCROLL_UNIT_SURFACE` deltas by `MAGIC_SCROLL_FACTOR 2.5`. Firefox (GTK 3) multiplies GTK's already-÷10 delta by `apz.gtk.pangesture.pixel_delta_mode_multiplier = 40.0` (times the fractional scale) in pixel mode. Chromium has an optional "unscaled touchpad scrolling" feature with a configurable factor. Qt passes the surface delta as `pixelDelta` 1:1, keeping a rounding remainder. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c), [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml), [nsWindow.cpp](https://github.com/mozilla-firefox/firefox/blob/main/widget/gtk/nsWindow.cpp), [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc), [qwaylandinputdevice.cpp](https://github.com/qt/qtbase/blob/dev/src/plugins/platforms/wayland/qwaylandinputdevice.cpp)

### Inferences
- On KWin, 1 mm of finger travel ≈ (1000/25.4) × 0.9 × 0.2968 ≈ 10.5 axis units at ScrollFactor 1. This is my arithmetic from the libinput constants and assumes the default adaptive touchpad filter and the 1000-dpi normalisation. With GTK 4's ×2.5 that is about 26 px of content per mm, much faster than 1:1. A toolkit that wants "content sticks to fingers" feel should start near 1.0–2.5 px per unit and tune it on the target laptop.
- Recommended client state machine. Keep per-frame accumulators {source, dx, dy, v120x, v120y, stop_x, stop_y, rel_dir, time}. On `frame`:
  - if v120 ≠ 0, it is a wheel step;
  - else if a delta ≠ 0, it is a scroll update (finger, continuous or a legacy wheel);
  - else if stop is set and both deltas are 0, it is end-of-sequence (fling candidate);
  - default the source to wheel if none was received;
  - ignore a second stop if no scroll is active (the KWin 5.27 split-frame case).
- KWin scales value120 by ScrollFactor, so never assume |value120| ≥ 120 or that it is a multiple of 120.
- For wheels, ignore the `axis` value (15 on KWin, 10 on Mutter, scaled by ScrollFactor) and use value120/120 × your own step size. This is what GTK 4 does (it emits value120 events and drops the pixel delta).

### Gaps
- I did not find documentation of what KWin's System Settings "Scrolling speed" slider maps to numerically (the ScrollFactor values). The code only shows it is a multiplier with default 1.0.
- Whether KWin ever sends `axis_stop` for wheel sources: the code sends `axis_stop` whenever a libinput axis delta is 0, and libinput wheel events normally carry non-zero deltas. Unverified on hardware.
- I did not verify whether libinput's flat or custom touchpad acceleration profiles change scroll units (only the default touchpad filter was read).

## Q2. High-resolution wheels: value120 accumulation and smooth-wheel animation retargeting

### Takeaway
Treat value120/120 as a fractional notch count and apply it immediately as a fractional scroll distance. Do not wait for a full 120. Reset any discrete-step accumulator on direction reversal. For smooth wheel scrolling, keep one in-flight animation per axis: each new notch moves the target (target += step) and restarts the curve from the current position and current velocity. Firefox does this with duration derived from recent event intervals (50–200 ms). GTK 4 does not animate wheel steps.

### Cited Findings
- The protocol says that clients relying on discrete steps "should accumulate the value120 to multiples of 120". A value120 of 30 is "one quarter of a logical scroll step". — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- libinput: "Any multiple of 120 should be treated as one full wheel click". Hi-res wheels produce fractions (e.g. v120 40 for a 3-events-per-click wheel). — [wheel-api.rst](https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/doc/user/wheel-api.rst)
- wlroots' accumulator for pre-v8 clients resets on direction change (`should_reset_value120_accumulators(current, last)`) and emits `acc / WLR_POINTER_AXIS_DISCRETE_STEP` whole steps, keeping the remainder. GTK's `should_reset_discrete_acc` does the same: it resets when the sign flips. When rounding accumulated fractions to steps, GTK emits a step once |acc| ≥ 0.5 (`steps = trunc(acc); if steps == 0 steps = ±1`). — [wlr_seat_pointer.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/seat/wlr_seat_pointer.c), [gtkeventcontrollerscroll.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkeventcontrollerscroll.c)
- GTK 4 GtkScrolledWindow scrolls `delta × get_wheel_detent_scroll_step()` immediately for `GDK_SCROLL_UNIT_WHEEL`, where the step is `pow(page_size, 2.0/3.0)` (e.g. a 1000 px viewport gives 100 px per notch). There is no wheel animation in this path. `ANIMATION_DURATION 200` exists, but it is used for `gtk_adjustment_animate_to_value` (scrollbar/keyboard jumps). — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- GTK on Wayland v8+: `gdk_scroll_event_new_value120(..., value120_x, value120_y, ...)`. Below v8 it emits a discrete event only when `value120/120 != 0`. — [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/wayland/gdkseat-wayland.c)
- Chromium: `OnAxisValue120` makes `delta = -value120` (high-resolution path, so 120 = `MouseWheelEvent::kWheelDelta`, one notch). Wheel and wheel_tilt frames become `MouseWheelEvent`s. Chromium's renderer then handles wheel animation. — [wayland_pointer.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_pointer.cc), [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)
- Qt: `angleDelta = -delta120` ("1 click = 15 degrees, i.e. 120 is one click"). Without value120 it falls back to `delta * -12` ("TODO: why multiply by 12?"). — [qwaylandinputdevice.cpp](https://github.com/qt/qtbase/blob/dev/src/plugins/platforms/wayland/qwaylandinputdevice.cpp)
- Qt Quick Flickable converts wheel input into a velocity-based flick with `wheelDeceleration(15000)` (overridable by `QT_QUICK_FLICKABLE_WHEEL_DECELERATION`). — [qquickflickable.cpp](https://github.com/qt/qtdeclarative/blob/dev/src/quick/items/qquickflickable.cpp)
- Firefox smooth wheel prefs (Bezier physics by default):
  - `general.smoothScroll.mouseWheel = true`, `.mouseWheel.durationMinMS = 50`, `.mouseWheel.durationMaxMS = 200`.
  - `general.smoothScroll.durationToIntervalRatio = 200`. The pref comment says the animation duration "should be longer than scroll events intervals (or else the scroll will stop before the next event arrives - we're guessing the next interval by averaging recent intervals)".
  - `general.smoothScroll.currentVelocityWeighting = 0.25` and `general.smoothScroll.stopDecelerationWeighting = 0.4` "determine the timing function".
  - The alternative spring physics `general.smoothScroll.msdPhysics.enabled = @IS_NIGHTLY_BUILD@`, with `motionBeginSpringConstant 1250`, `regularSpringConstant 1000`, `slowdownSpringConstant 2000`, `continuousMotionMaxDeltaMS 120`, `slowdownMinDeltaMS 12`, `slowdownMinDeltaRatio 1.3`.
  — [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml)

### Inferences
- An implementable retargeting scheme modelled on Firefox's Bezier physics:
  - On each wheel frame: `target += value120/120 × step`, clamped to the scroll bounds (no overscroll for wheels).
  - `duration = clamp(avg_recent_interval × 2.0, 50 ms, 200 ms)`.
  - Start a cubic from the current position, with initial slope = current velocity × 0.25 weighting, ending at zero velocity (0.4 weighting on the stop end).
  - This keeps motion continuous (C¹) across rapid notches and never overshoots the target.
- A critically damped spring that chases `target` also gives natural retargeting with no extra bookkeeping. Firefox's msdPhysics uses spring constants around 1000–2000.
- Because KWin scales value120 by ScrollFactor, a hi-res wheel at factor 1 delivers e.g. ±15/±30/±40 per event. Apply fractions directly (smooth) rather than quantising, unless the widget is discrete (spin button, list stepping).

### Gaps
- I did not read Firefox's ScrollAnimationBezierPhysics.cpp, so the exact cubic control-point formulas behind the two weighting prefs are unverified.
- Chromium's renderer-side wheel animation (ScrollOffsetAnimationCurve, percent-based scrolling) was not examined.

## Q3. Starting a fling: velocity estimation, timestamps, minimum velocity; GTK/Qt/Chromium/Firefox

### Takeaway
All implementations start the fling on the frame where the axis_stop arrives with zero deltas, using a short window of recent finger-scroll samples:
- GTK 4: sum of deltas over the time span, within a 150 ms window, using compositor ms timestamps, and the stop event itself is included.
- Chromium: least-squares slope over up to 3 frames within 200 ms, using client receive time, anchored at the stop frame.
- Firefox: mean of per-sample velocities within 100 ms, at most 5 samples, ignoring samples less than 5 ms apart.
Including the stop event's timestamp in the window is what kills the fling when the user pauses before lifting.

### Cited Findings
**GTK 4 (GtkEventControllerScroll with `GTK_EVENT_CONTROLLER_SCROLL_KINETIC`)**
- Constants: `SCROLL_CAPTURE_THRESHOLD_MS 150`, `HOLD_TIMEOUT_MS 50`, `SURFACE_UNIT_DISCRETE_MAPPING 10`. — [gtkeventcontrollerscroll.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkeventcontrollerscroll.c)
- `scroll_history_push` drops entries older than `evtime - 150` and appends `{dx, dy, evtime}`, where `evtime = gdk_event_get_time(event)` (the compositor's ms timestamp). `scroll_history_finish` computes `velocity = Σdx × 1000 / (last_time - first_time)` (units per second), or 0 if `last == first`. — [gtkeventcontrollerscroll.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkeventcontrollerscroll.c)
- The stop event (`gdk_scroll_event_is_stop`, deltas 0) is pushed into the history before `scroll_end` runs. scroll_end emits `scroll-end`, then `decelerate(vel_x, vel_y)`. — [gtkeventcontrollerscroll.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkeventcontrollerscroll.c)
- GdkEvent time on Wayland is `seat->pointer_info.time`, taken from the `time` argument of `axis` and `axis_stop`. — [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/wayland/gdkseat-wayland.c)
- GtkScrolledWindow's `scroll_controller_decelerate` only acts if `priv->scrolling` (smooth scrolling was in progress). It multiplies the velocity by `MAGIC_SCROLL_FACTOR 2.5` for surface units (or by the wheel detent step for wheel units), swaps axes with Shift, then calls `gtk_scrolled_window_decelerate`. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- GTK kinetic constants: `MAX_OVERSHOOT_DISTANCE 100`, `DECELERATION_FRICTION 4`, `OVERSHOOT_FRICTION 20`, `VELOCITY_ACCUMULATION_FLOOR 0.33`, `VELOCITY_ACCUMULATION_CEIL 1.0`, `VELOCITY_ACCUMULATION_MAX 6.0`. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- GTK deceleration model (`gtk_kinetic_scrolling_new`/`_tick`): `c1 = v0/friction + x0`, `c2 = -v0/friction`, `x(t) = c1 + c2·e^(-friction·t)`, `v(t) = -friction·c2·e^(-friction·t)`, with t in seconds from the frame clock. It stops when `|v| < 0.1` (and rounds the position). There is no separate minimum start velocity: any non-zero velocity starts a deceleration, which ends quickly if small. — [gtkkineticscrolling.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c)
- Repeated flings accumulate (`gtk_scrolled_window_accumulate_velocity`). If the new velocity has the same sign and `|v| ≥ 0.33·|v_last|`, then `v += v_last · min((v - 0.33·v_last)/(1.0·v_last - 0.33·v_last), 6.0)`. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)

**Chromium Ozone/Wayland**
- Constants: `kPointerScrollDataSetMaxSize = 3` and `kFlingStartTimeout = 200 ms` ("Maximum cumulative time window before axis_stop for scroll samples to contribute to fling velocity"). — [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)
- `ComputeFlingVelocity()` is a least-squares regression "based on libgestures's RegressScrollVelocity() ... anchored at (0, 0)" at the newest frame. It stops at non-finger frames or once cumulative dt > 200 ms, and returns the slope `(n·Σtx − Σt·Σx)/(n·Σtt − (Σt)²)`. — [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)
- A fling is always started on a zero-delta axis_stop frame: "In Linux there is no axis event with 0 delta when start scrolling. A fling is therefore always started at this point" (`kScrollFlingStart` with vx, vy). Thresholding happens downstream. — [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)
- Chromium does not use protocol timestamps. Per-frame `dt = now - last_pointer_frame_time_`, and `EventMillisecondsToTimeTicks()` returns `ui::EventTimeForNow()` with the comment: "`milliseconds` comes from Weston that uses timestamp from libinput, which is different from TimeTicks. Use EventTimeForNow(), for now." — [wayland_util.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/common/wayland_util.cc), [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)

**Firefox (GTK 3 widget → APZ)**
- `nsWindow` turns touchpad smooth scroll events into `PanGestureInput` START/PAN/END. END comes from `gdk_event_is_scroll_stop_event`. `panEvent.mSimulateMomentum = apz.gtk.kinetic_scroll.enabled` (default `true`). `apz.gtk.pangesture.enabled = true`, `apz.gtk.pangesture.delta_mode = 0` (auto), `page_delta_mode_multiplier = 1.0`, `pixel_delta_mode_multiplier = 40.0`. — [nsWindow.cpp](https://github.com/mozilla-firefox/firefox/blob/main/widget/gtk/nsWindow.cpp), [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml)
- APZ velocity (SimpleVelocityTracker):
  - Each sample velocity = Δpos/Δt_ms, skipped if Δt ≤ `MIN_VELOCITY_SAMPLE_TIME = 5 ms`.
  - The queue holds `apz.max_velocity_queue_size = 5` samples.
  - The final velocity is the mean of samples newer than `apz.velocity_relevance_time_ms = 100`.
  — [SimpleVelocityTracker.cpp](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/SimpleVelocityTracker.cpp), [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml)
- APZ desktop fling: `apz.fling_friction = 0.002`, `apz.fling_stopped_threshold = 0.01`, `apz.fling_min_velocity_threshold = 0.5`, `apz.fling_accel_*` (base_mult 1.0, min_fling_velocity 1.5, min_pan_velocity 0.8, max_pause_interval_ms 50), `apz.max_velocity_inches_per_ms = -1` (off). DesktopFlingPhysics applies `v *= pow(1 - friction, Δt_ms)` and cancels when `|v| ≤ threshold`. — [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml), [DesktopFlingPhysics.h](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/DesktopFlingPhysics.h)

**Qt 6 Wayland / Qt Quick**
- Qt Wayland sends `Qt::ScrollBegin` before the first event of a finger sequence (`isDefinitelyTerminated(source) == (source == axis_source_finger)`), then `ScrollUpdate`, and on axis_stop `ScrollEnd`. Finger/continuous events are tagged `MouseEventSynthesizedBySystem`. — [qwaylandinputdevice.cpp](https://github.com/qt/qtbase/blob/dev/src/plugins/platforms/wayland/qwaylandinputdevice.cpp)
- Flickable's wheel handler on `ScrollEnd` calls `draggingEnding(); returnToBounds();` and returns. Only `ScrollMomentum` (which the Wayland plugin never sends) keeps motion going. — [qquickflickable.cpp](https://github.com/qt/qtdeclarative/blob/dev/src/quick/items/qquickflickable.cpp)
- KDE bug 456383 "Inertial scrolling is not supported with libinput" was still REPORTED at last check. — [KDE bug 456383 (mail archive)](https://www.mail-archive.com/kde-bugs-dist@kde.org/msg697451.html)
- A third-party GitHub issue claims Qt receives touchpad scroll with `NoScrollPhase` on Plasma 6.8. This conflicts with the Qt Wayland source above (ScrollBegin/Update/End for finger sources) and is low-confidence. — [thefalconry/talos issue #9](https://github.com/thefalconry/talos/issues/9); contradicted by [qwaylandinputdevice.cpp](https://github.com/qt/qtbase/blob/dev/src/plugins/platforms/wayland/qwaylandinputdevice.cpp)

### Inferences
- Recommended velocity estimator for zax:
  - Keep a ring buffer of (t_ms protocol timestamp, dx, dy) for finger-source frames.
  - On a stop frame, include the stop's timestamp as a zero-delta sample.
  - Take samples within the last 100–150 ms of the stop time.
  - Use either GTK's Σd/Δt (simple, robust) or a least-squares fit of cumulative position vs. time (Chromium).
  - If the time between the last non-zero sample and the stop exceeds ~50–100 ms, use velocity = 0 (the user paused).
- Use the protocol `time` for intervals only, never compare it with client clocks. The wl_callback and wl_pointer bases are "undefined", and Chromium explicitly distrusts them. Watch for 32-bit ms wraparound (use wrapping_sub).
- A minimum fling velocity is not enforced at the input layer by GTK or Chromium. For a toolkit, a threshold such as |v| < ~50–100 px/s means "no fling" avoids micro-drifts. This number is a judgment call, not sourced.
- In Firefox's units, `apz.fling_friction = 0.002`/ms means v decays by a factor of e^(−2.0) per second (since 0.998^1000 ≈ 0.135). GTK's friction 4/s decays by e^(−4) per second (total travel = v0/4). GTK's flings are therefore shorter: total distance is v0/4 versus about v0/2 for Firefox.

### Gaps
- The units of `apz.fling_min_velocity_threshold = 0.5` (likely px/ms or inches/ms) were not confirmed in this pass.
- I did not verify which APZ velocity tracker Linux desktop uses (SimpleVelocityTracker vs. AndroidVelocityTracker), nor how `apz.fling_accel_*` is applied.
- Chromium's downstream fling curve and minimum-velocity check (cc/ or ui/events/gestures fling_curve) were not read.

## Q4. Stopping a fling: zwp_pointer_gestures_v1 hold gestures and fallbacks

### Takeaway
Bind `zwp_pointer_gestures_v1` at version ≥ 3 and call `get_hold_gesture(wl_pointer)`. A `hold.begin` (1 or 2 fingers) means fingers have landed, so stop the fling at once. libinput uses a fast 40 ms hold timeout for 1–2 fingers precisely for this. KWin (since Plasma 5.25), Mutter and wlroots all advertise v3. Qt does not use it, binding at v1. Without hold gestures, the only stop signals are a new axis event, pointer motion, leave, a key or a click.

### Cited Findings
- Protocol: hold gesture "is usually initiated by one or more fingers being held down without significant movement ... In particular, this gesture may be used to cancel kinetic scrolling." It has begin(serial, time, surface, fingers) and end(serial, time, cancelled), with no update. "end ... may happen when the holding fingers are lifted or the gesture is cancelled, for example if the fingers move past an implementation-defined threshold, the finger count changes or the hold gesture changes into a different type of gesture." Requires `zwp_pointer_gestures_v1` v3 (`get_hold_gesture` since 3). — [pointer-gestures-unstable-v1.xml](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/unstable/pointer-gestures/pointer-gestures-unstable-v1.xml)
- libinput: `QUICK_GESTURE_HOLD_TIMEOUT 40 ms` vs `DEFAULT_GESTURE_HOLD_TIMEOUT 180 ms`. `tp_gesture_is_quick_hold`: "When 1 or 2 fingers are used to hold, always use a 'quick' hold to make the hold to stop kinetic scrolling user interaction feel more natural." Hold gestures arrived in libinput 1.19, work by José Expósito. — [evdev-mt-touchpad-gestures.c](https://gitlab.freedesktop.org/libinput/libinput/-/blob/main/src/evdev-mt-touchpad-gestures.c), [tuxmachines summary of Hutterer's post](https://news.tuxmachines.org/node/153853), [José Expósito on X](https://twitter.com/Jose__Exposito/status/1385295510496555011)
- KWin: `pointergestures_v1.cpp` has `s_version = 3` and implements `zwp_pointer_gestures_v1_get_hold_gesture`, with `sendBegin`/`sendEnd`/`sendCancel` to the focused client. A Mozilla bug thread says KWin hold support landed in 5.24.90 (the Plasma 5.25 beta). — [KWin pointergestures_v1.cpp](https://invent.kde.org/plasma/kwin/-/blob/master/src/wayland/pointergestures_v1.cpp), [Mozilla bug 1568722](https://bugzilla.mozilla.org/show_bug.cgi?id=1568722)
- Mutter: `META_ZWP_POINTER_GESTURES_V1_VERSION 3`, with `gestures_get_hold` implemented. wlroots: `POINTER_GESTURES_VERSION 3`, with `wlr_pointer_gestures_v1_send_hold_begin/end`. — [meta-wayland-versions.h](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/wayland/meta-wayland-versions.h), [meta-wayland-pointer-gestures.c](https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/wayland/meta-wayland-pointer-gestures.c), [wlr_pointer_gestures_v1.c](https://gitlab.freedesktop.org/wlroots/wlroots/-/blob/master/types/wlr_pointer_gestures_v1.c)
- GTK binding: when the wl_pointer is created, if `zwp_pointer_gestures_v1_get_version(...) >= ZWP_POINTER_GESTURES_V1_GET_HOLD_GESTURE_SINCE_VERSION`, GTK calls `zwp_pointer_gestures_v1_get_hold_gesture(gestures, wl_pointer)` and adds a listener. Hold begin/end become `GDK_TOUCHPAD_HOLD` events. — [gdkseat-wayland.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/wayland/gdkseat-wayland.c)
- GTK hold handling in the scroll controller:
  - It only reacts for `n_fingers == 1 || 2`.
  - BEGIN calls `scroll_begin` (emits `scroll-begin`). GtkScrolledWindow's capture-phase controller connects `scroll-begin` to `stop_kinetic_scrolling_cb`, which calls `gtk_kinetic_scrolling_stop` on both axes.
  - END calls `scroll_end`.
  - CANCEL (fingers started moving) arms a `HOLD_TIMEOUT_MS = 50` timer that ends the sequence unless a scroll event arrives first. Each scroll event clears the timer, so hold→scroll is treated as one continuous sequence.
  — [gtkeventcontrollerscroll.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkeventcontrollerscroll.c), [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- `gtk_kinetic_scrolling_stop` only stops the DECELERATING phase (rounding the position). An overshoot spring-back already in progress is not interrupted. — [gtkkineticscrolling.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c)
- GTK also stops a fling on any pointer motion: `captured_motion` calls `gtk_scrolled_window_decelerate(sw, 0, 0)` if x or y changed. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- Chromium: `OnHoldEvent` reacts only to press (begin). If a fling is active it emits `kScrollFlingCancel`, zeroes the pending scroll deltas and clears history ("Prevent fling start if axis stop arrives after hold gesture"). Without hold support, "it needs to be ensured that flings are aborted when new axis events arrive": a new finger or continuous axis frame cancels the active fling ("From Wayland 1.23 this will be done through hold event"). — [wayland_event_source.cc](https://chromium.googlesource.com/chromium/src/+/main/ui/ozone/platform/wayland/host/wayland_event_source.cc)
- Firefox: `OnTouchpadHoldEvent` maps BEGIN to `PANGESTURE_MAYSTART` (stops the APZ fling) and END/CANCEL to `PANGESTURE_CANCELLED`, gated by `apz.gtk.touchpad_hold.enabled = true`. — [nsWindow.cpp](https://github.com/mozilla-firefox/firefox/blob/main/widget/gtk/nsWindow.cpp), [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml)
- Qt Wayland binds `zwp_pointer_gestures_v1` with `qMin(version, uint(1))`, so it never gets hold gestures. — [qwaylandpointergestures.cpp](https://github.com/qt/qtbase/blob/dev/src/plugins/platforms/wayland/qwaylandpointergestures.cpp)

### Inferences
- zax binding with wayland-client (Rust):
  - Bind `zwp_pointer_gestures_v1` at `min(advertised, 3)`.
  - For each `wl_pointer` call `get_hold_gesture`.
  - On `begin` with fingers ∈ {1, 2} → stop the fling at its current position (no snap). If overshooting, let the spring continue, or freeze and respring on end.
  - On `end(cancelled = 0)` (fingers lifted without moving) → if overshoot ≠ 0, start the spring-back.
  - On `end(cancelled = 1)` → expect axis events to follow. Use GTK's 50 ms grace timer before declaring the sequence over.
  - Also bind swipe/pinch at v3 if wanted.
  - Destroy the gesture objects (`destroy` request, since 3) when the pointer goes away.
- Always keep the fallbacks, because hold may be missing (old compositor, disabled):
  - a new finger/continuous axis frame cancels the fling;
  - pointer motion, wl_pointer.leave, button press and key press cancel it (libinput docs recommend leave and key);
  - a wheel event during a fling should cancel it and apply the wheel step from the current position.

### Gaps
- I did not verify whether KWin forwards hold gestures when the pointer is over a surface without a bound hold object (it sends only to resources of the focused client), or how KWin's own global gestures (e.g. 3/4-finger swipes) interact with 1–2 finger holds.
- Exact Mutter/GNOME version that first shipped hold support was not confirmed (Mutter's current code has it at v3).

## Q5. Overscroll during touchpad drag and release-at-overscroll

### Takeaway
GTK 4 lets the unclamped value run linearly (no resistance) up to 100 px past the edge during a touchpad drag. Beyond that it stops consuming events and propagates them to parents. On release it runs a critically damped spring (friction 20 → ω = 10 rad/s) back to the edge; GTK 4 shows overshoot as a visual effect, not content displacement. Firefox applies strong, distance-dependent resistance (factor ≤ 1/16, step clamp ±8 px) and springs back with stiffness 200 and damping 1.1.

### Cited Findings
- GTK `_gtk_scrolled_window_set_adjustment_value` clamps the unclamped value to `[lower − 100, upper − page_size + 100]` (`MAX_OVERSHOOT_DISTANCE`) with no resistance function. In `captured_scroll_cb`, once `|overshoot| == MAX_OVERSHOOT_DISTANCE`, `priv->scrolling = FALSE` and the event propagates. `scroll_controller_scroll` returns PROPAGATE when there is overshoot, so parent scrollables can take it. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- On scroll end with overshoot and zero velocity, `gtk_scrolled_window_decelerate` still starts deceleration "if (x_velocity != 0 || y_velocity != 0 || overshoot)". `gtk_kinetic_scrolling_new` with `initial_position` outside [lower, upper] goes straight to the OVERSHOOTING phase. — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c), [gtkkineticscrolling.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c)
- GTK overshoot spring:
  - `c1 = x0 − eq`, `c2 = v0 + (friction/2)·c1`, `x(t) = e^(−friction/2·t)·(c1 + c2·t)`, `v = c2·e^(…) − friction/2·x`. This is a critically damped oscillator with ω = friction/2 = 10/s.
  - If the fling carries it past `±overshoot_width/2` (= 50 px), it is clamped there and re-initialised with v = 0.
  - It finishes when `|x| < 0.1`.
  - A fling that hits an edge while decelerating switches into this phase with its current velocity.
  — [gtkkineticscrolling.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c)
- For wheel (non-smooth) scrolling that ends in overshoot, GTK schedules spring-back after a 50 ms timeout (`g_timeout_add_once (50, start_scroll_deceleration_cb, ...)`). — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- Firefox APZ `Axis::ApplyResistance`: `resistanceFactor = (1 − |overscroll| / compositionLength) / 16`, so `result = requested × factor`, clamped to [−8, 8] per event (0 once the factor goes negative). Spring-back prefs: `apz.overscroll.enabled = true`, `apz.overscroll.spring_stiffness = 200`, `apz.overscroll.damping = 1.1`, `apz.overscroll.max_velocity = 10`, `apz.overscroll.stop_distance_threshold = 5.0`. — [Axis.cpp](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/Axis.cpp), [StaticPrefList.yaml](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml)
- Qt Quick Flickable on `ScrollEnd` calls `returnToBounds()` (spring-back after touchpad overscroll). Its drag overshoot uses `QML_FLICK_OVERSHOOTFRICTION`-scaled velocity terms. — [qquickflickable.cpp](https://github.com/qt/qtdeclarative/blob/dev/src/quick/items/qquickflickable.cpp)

### Inferences
- For zax on a touchpad, a rubber band with diminishing returns feels better than GTK's linear 100 px. One common shape is `display = d_max·(1 − 1/(raw/d_max·c + 1))`, or Firefox's incremental `Δ×(1−|o|/L)/16`. Keep the raw (unresisted) finger offset so that reversing direction returns symmetrically.
- On release while overscrolled:
  - if the fling velocity points further out, feed it to the spring as v0, as GTK does;
  - if it points inward, either spring or let the fling re-enter bounds and decelerate.
  Critically damped with ω ≈ 10/s settles in ~0.5 s (GTK).
- Wheel input should not overscroll (or only very little, with an immediate spring-back) because there is no "release" event for wheels (no axis_stop guarantee).

### Gaps
- I did not examine libadwaita's AdwSwipeTracker/AdwSpringAnimation or GTK 3's content-displacing overshoot, which may be better references for rubber-band curves. This may be covered by the physics researcher.

## Q6. Frame timing: frame callbacks, wp_presentation, predicted presentation time, zero wake-ups

### Takeaway
Drive the animation from `wl_surface.frame` callbacks. Request the next callback only while the animation is active. Evaluate physics at an absolute time, ideally the predicted presentation time from `wp_presentation` feedback (last presented + refresh), on a monotonic clock. The model must be closed-form in t so that big gaps (hidden surface, no callbacks) are safe. When the model reports finished, stop requesting callbacks so the app is idle again.

### Cited Findings
- `wl_surface.frame`: "useful for throttling redrawing operations, and driving animations ... The notification will only be posted for one frame unless requested again ... A server should avoid signaling the frame callbacks if the surface is not visible in any way ... The callback_data passed in the callback is the current time, in milliseconds, with an undefined base." — [wayland.xml](https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml)
- `wp_presentation_feedback.presented`: the timestamp "corresponds to the time when the content update turned into light the first time on the surface's main output". `refresh` is "the compositor's prediction of how many nanoseconds after tv_sec, tv_nsec the very next output refresh may occur ... If such prediction cannot usefully be done, the argument is zero". For VRR outputs (v2+) refresh is a chosen rate or 0. — [presentation-time.xml](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/presentation-time/presentation-time.xml)
- `wp_presentation.clock_id`: a clockid_t usable with clock_gettime. It "implies nothing about e.g. the timestamps used in the Wayland core protocol input events". Clients "must be able to query the current clock value directly". — [presentation-time.xml](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/presentation-time/presentation-time.xml)
- GTK evaluates kinetic scrolling at `gdk_frame_clock_get_frame_time(frame_clock)` inside a widget tick callback. The callback returns `G_SOURCE_REMOVE` once both axes report finished, which removes the tick callback (`gtk_widget_remove_tick_callback`). — [gtkscrolledwindow.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c)
- GTK's frame clock reports a "smoothed" frame time, "A grid-aligned version of frame_time (grid size == refresh period), never more than half a grid from frame_time". It converges toward real time to avoid jitter while staying monotonic. — [gdkframeclockidle.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gdk/gdkframeclockidle.c)
- GTK's physics is closed-form in elapsed time (`t = (frame_time − data->t)/G_USEC_PER_SEC` into exponentials), so dropped frames or large gaps don't change the trajectory. — [gtkkineticscrolling.c](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c)

### Inferences
- Recommended loop for zax:
  - When an animation starts, request `frame` and commit.
  - In the callback, compute `t_target = last_presented + n·refresh` (the next vblank after now plus your render latency), using the wp_presentation clock (usually CLOCK_MONOTONIC). Fall back to `now + refresh_estimate` if there is no feedback yet.
  - Evaluate position(t_target), render, request the next frame, and commit.
  - When the physics reports finished (GTK's thresholds: |v| < 0.1 units/s while decelerating, |offset| < 0.1 in the spring), snap to the final integer/device-pixel position, draw once, and do not request another frame callback. With no timers armed, the app returns to zero wake-ups.
- Don't use the frame-callback `time` argument (ms, undefined base) for physics. Use it at most as a hint. Keep input-event ms timestamps only for velocity intervals (Q3).
- Since hidden surfaces get no callbacks, a fling started while occluded will appear "already finished" when shown again. That matches the closed-form model. Avoid any per-frame integrator that depends on callback count.

### Gaps
- I did not investigate newer timing protocols (wp_commit_timing_v1, wp_fifo_v1) or how KWin's frame-callback timing (sent after compositing vs. ahead of vblank) affects latency. This is relevant for the power-first goal and may warrant a separate look.
- The Wayland input timestamp base (libinput uses CLOCK_MONOTONIC internally) is not guaranteed by the protocol. I found no authoritative statement that KWin's `seat->timestamp()` is CLOCK_MONOTONIC ms. Chromium's comment notes it differs from TimeTicks.
