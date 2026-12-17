# Scrolling physics: fling deceleration, edge overscroll/bounce, smooth wheel scrolling

Research date: 2026-12-17. Line numbers point at each project's main/dev branch as fetched that day and will drift. Raw sources were fetched directly from the source repos (AOSP googlesource and GitHub mirror, chromium/chromium, mozilla-firefox/firefox, gitlab.gnome.org, qt/qtbase, WebKit/WebKit). Apple's UIKit/AppKit are closed source, so the Apple numbers come from Apple docs and WWDC talks, Apple's own open-source WebKit (which calls AppKit SPI), and reverse-engineering write-ups. Each finding says which kind of source it rests on.

Notation used below: `x` = position or overscroll in px, `v` = velocity in px/s unless stated, `t` = seconds, `ω0 = sqrt(k/m)`, `ζ` = damping ratio.

---

## 1. iOS / macOS (UIScrollView, NSScrollView): deceleration, rubber band, bounce, fling into the edge, stop thresholds

### Takeaway
iOS deceleration is exponential decay applied once per millisecond: `v(t) = v0 · r^(1000·t)` with `r = 0.998` (`.normal`) or `0.99` (`.fast`). It has the closed form `x(t) = x0 + v0·(r^(1000t) − 1)/(1000·ln r)`, and the total throw distance is `−v0/(1000·ln r)`, about `0.4995·v0` for normal. WWDC's `v0/1000 · r/(1−r)` is a close approximation of that. The drag rubber band is `f(x) = (1 − 1/(x·c/d + 1))·d` with `c = 0.55` and `d` = the viewport dimension on that axis. AppKit ships the same hyperbolic function as private SPI, taking `(delta, c, d)` with `d` = viewport size. Apple has never published the bounce-back spring parameters. The best-documented reimplementation (Lobanov / Yandex) uses a critically damped spring with `m = 1`, `k = 100` (ω0 = 10 rad/s) and hands the fling's velocity at the moment it hits the edge to that spring.

### Cited Findings
**Deceleration rate (iOS)**
- `UIScrollView.decelerationRate` is "a floating-point value that determines the rate of deceleration after the user lifts their finger", and `.normal` is "the default deceleration rate for a scroll view". Apple's docs do **not** print the numeric values. — [Apple docs: decelerationRate](https://developer.apple.com/documentation/uikit/uiscrollview/decelerationrate-swift.property), [Apple docs: DecelerationRate.normal](https://developer.apple.com/documentation/uikit/uiscrollview/decelerationrate-swift.struct/normal)
- The rate is per **millisecond**: `v(t) = v0·d^t` with t in ms. `.normal = 0.998` and `.fast = 0.99`. The total-distance multipliers are 499.5 (exact, via log) or 499.0 (WWDC approximation) for normal, and 99.5 or 99.0 for fast. Lobanov notes that `log(d)` can be replaced by `(d − 1)/d` when d is close to 1, "as was suggested at WWDC". — [Ilya Lobanov, "Deceleration mechanics of UIScrollView" (via search summary; Medium returned 403 to direct fetch)](https://medium.com/@esskeetit/scrolling-mechanics-of-uiscrollview-142adee1142c)
- The WWDC 2018 "Designing Fluid Interfaces" projection function, as reproduced by Nathan Gitter: `func project(initialVelocity: CGFloat, decelerationRate: CGFloat) -> CGFloat { return (initialVelocity / 1000) * decelerationRate / (1 - decelerationRate) }`, used with `UIScrollView.DecelerationRate.normal.rawValue` and pan velocity in pt/s. — [Nathan Gitter, Building Fluid Interfaces](https://medium.com/@nathangitter/building-fluid-interfaces-ios-swift-9732bb934bf5). The talk transcript confirms that the PIP code uses `UIScrollView.DecelerationRate` to project an endpoint "where the PIP would stop if it were scrolled there", but it does not show the function body or the numeric rate. — [ASCIIwwdc transcript, WWDC18 session 803](https://asciiwwdc.com/2018/sessions/803)
- Closed-form implementation (Lobanov's open-source code), with `dCoeff = 1000·ln(r)`:
  - `destination = x0 − v0/dCoeff`
  - `value(t) = x0 + (r^(1000t) − 1)/dCoeff · v0`
  - `velocity(t) = v0 · r^(1000t)`
  - `duration = ln(−dCoeff·threshold/|v0|)/dCoeff` (time until the remaining distance falls below `threshold`)
  - `duration(to: p) = ln(1 + dCoeff·|p − x0|/|v0|)/dCoeff` (time to reach an intermediate point such as an edge)
  - The scroll view uses `threshold: 0.5` (px). — [super-ultra/ScrollMechanics DecelerationTimingParameters.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollMechanics/Sources/DecelerationTimingParameters.swift), [SimpleScrollView.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollExample/Sources/SimpleScrollView.swift)
- The same reimplementation treats a pan as "stopped" (zero release velocity) if the last pan update came ≥ 0.1 s before release, because "pan gesture recognizers report a non-zero terminal velocity even when the user had stopped dragging". — [SimpleScrollView.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollExample/Sources/SimpleScrollView.swift)

**Rubber band while dragging past an edge**
- Formula: `b = (1.0 − (1.0 / ((x * c / d) + 1.0))) * d`. Here x = distance past the edge, c = 0.55 (UIScrollView), and d = dimension (the width or height of the view). Grant Paul (@chpwn) published it in a 2013 tweet saying iOS 6 uses a new rubber-band formula ([tweet](https://twitter.com/chpwn/status/285540192096497664)). Example with c = 0.55, d = 960: 100 → 52.02, 400 → 178.98, 960 → 340.65, approaching d asymptotically. — [originell gist "Analysis of Apple's rubber band scrolling"](https://gist.github.com/originell/6961057)
- Equivalent form: `f(x,d,c) = x·d·c/(d + c·x)`. — [mmems calepin: Animation](https://mmems.gitbook.io/calepin/animation/animation)
- Lobanov's implementation is `rubberBandClamp(x, coeff: 0.55, dim:)`, with `dims = bounds.size` (the scroll view's viewport size). It applies the curve only to the part of the offset outside `[min, max]`. If the user releases out of bounds, it skips deceleration and goes straight to the bounce spring. — [ScrollMechanics RubberBand.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollMechanics/Sources/RubberBand.swift), [SimpleScrollView.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollExample/Sources/SimpleScrollView.swift)
- **Primary-source corroboration (macOS):** AppKit exposes the SPI `_NSHyperbolicElasticDeltaForReboundDelta(CGFloat delta, CGFloat c, CGFloat d)`, its inverse `_NSHyperbolicReboundDeltaForElasticDelta(delta, c, d)`, and the constants `NSScrollingBehaviorHyperbolicCoefficientTouch` / `NSScrollingBehaviorHyperbolicCoefficientTrackpad`. — [WebKit NSScrollViewSPI.h](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/PAL/pal/spi/mac/NSScrollViewSPI.h)
- WebKit calls these functions with `d = viewportSize.width()` or `viewportSize.height()`. It picks the touch coefficient when the wheel event's input source is Touch and the trackpad coefficient otherwise. — [WebKit mac/ScrollingEffectsController.mm L147–150, L211](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/mac/ScrollingEffectsController.mm#L147)
- Older AppKit SPI with no parameters, `_NSElasticDeltaForReboundDelta(delta)` and `_NSElasticDeltaForTimeDelta(initialPosition, initialVelocity, elapsedTime)`, is still declared and used when `!HAVE(APPKIT_GESTURES_SUPPORT)`. — [NSScrollViewSPI.h](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/PAL/pal/spi/mac/NSScrollViewSPI.h), [ScrollingEffectsController.mm L50](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/mac/ScrollingEffectsController.mm#L50)
- WebKit (macOS) requires 10 px of overscroll before the rubber band stretches (`rubberbandMinimumRequiredDeltaBeforeStretch = 10`). It uses a direction-lock stretch ratio of 1 and a 100 ms `scrollVelocityZeroingTimeout`. — [ScrollingEffectsController.mm L45–47](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/mac/ScrollingEffectsController.mm#L45)
- A 2025 PR fitted the curve to iOS Simulator measurements of the Safari share sheet and got c ≈ 0.54, d ≈ 440 pt for a sheet about 796 pt tall, with about 19 pt of touch slop. That suggests sheets may use d ≈ 0.55 × container rather than the full dimension. This is a single third-party measurement. — [ember-mobile-drawer PR #104 (search summary)](https://github.com/nickschot/ember-mobile-drawer/pull/104)

**Bounce back / fling into the edge**
- Apple publishes no spring constants for UIScrollView's bounce. WWDC18 only says that rubber banding "softly indicat[es] boundaries" and that released content "uses elasticity to pull back within the boundaries". Its spring guidance is to "start with 100% damping" and to describe springs by damping ratio and "response", not duration. The Music app uses 100% damping for tap-to-open and 80% for swipe-to-dismiss. — [ASCIIwwdc WWDC18 803](https://asciiwwdc.com/2018/sessions/803)
- Lobanov's reimplementation runs deceleration until the projected path crosses the bounds. The crossing time comes from `duration(to: intersection)`. It then starts a spring with `displacement = offset − clampedOffset`, `initialVelocity = deceleration.velocity(at: crossingTime)`, `Spring(mass: 1, stiffness: 100, dampingRatio: 1)` and `threshold = 0.5 / UIScreen.main.scale`, i.e. half a physical pixel. Per the search summary of his article, "due to the fact that we use the same concept of velocity in deceleration and spring animation, the junction of these two animations turned out to be smooth". — [SimpleScrollView.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollExample/Sources/SimpleScrollView.swift), [Lobanov, How UIScrollView works](https://medium.com/@esskeetit/how-uiscrollview-works-e418adc47060)
- The library's default spring is `Spring(mass: 1, stiffness: 200, dampingRatio: 1)`. The scroll example overrides it with stiffness 100. — [SpringTimingParameters.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollMechanics/Sources/SpringTimingParameters.swift)

**macOS momentum source**
- On macOS, WebKit does not compute trackpad momentum itself. It uses AppKit's private `_NSScrollingMomentumCalculator` (`initWithInitialOrigin:velocity:documentFrame:...tolerance:NSMakeSize(1,1)`, `positionAfterDuration:`, `durationUntilStop`) to predict and retarget momentum scrolls. — [WebKit ScrollingMomentumCalculatorMac.mm](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/mac/ScrollingMomentumCalculatorMac.mm)
- WebKit's non-platform fallback predicts the momentum destination as `16.7 × initialWheelDelta`, a value fitted by "logging scroll destination and initial wheel delta for many scroll gestures". — [WebKit ScrollingMomentumCalculator.cpp L44](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/ScrollingMomentumCalculator.cpp#L44)

### Inferences
- `r^(1000t) = e^(−k·t)` with `k = −1000·ln r`, so `k = 2.002 s⁻¹` for `.normal` (time constant τ ≈ 499.5 ms) and `k = 10.05 s⁻¹` for `.fast` (τ ≈ 99.5 ms). iOS "normal" deceleration is therefore plain viscous friction, `v' = −2.002·v`. It is the same model as GTK's (with friction 4 s⁻¹) and identical to Firefox's desktop fling (`(1−0.002)^ms`). See sections 3 and 4.
- Worked numbers (computed from the formulas above). With `.normal`, v0 = 1000 px/s travels 499 px and needs about 3.45 s until less than 0.5 px remains. With v0 = 4000 px/s it travels 1998 px in about 4.14 s. With `.fast`, the same velocities travel 99 px in 0.53 s and 398 px in 0.66 s. The long tail at `.normal` means a time-based stop threshold matters for power.
- Exact crossing time of an edge at distance Δ along the motion: `t_hit = ln(1 − k·Δ/|v0|)/(−k)`. A crossing exists only if `Δ < |v0|/k`. The velocity at impact is `v_hit = v0 − k·Δ·sign(v0)`: velocity falls linearly with distance travelled, so `v = v0 − k·(x − x0)`. This makes the fling-to-spring hand-off fully analytic.
- Inverse of the rubber band, needed when the user grabs content that is already overscrolled so it doesn't jump: from `y = x·c·d/(d + c·x)` it follows that `x = y·d/(c·(d − y))`. This is derived algebra, not quoted from a source.
- The rubber band's slope at 0 is exactly `c = 0.55`. Content first moves at 55% of finger speed and stiffens as `y → d`. With d = 800: 100 → 51.5, 400 → 172.5, 800 → 283.9 (computed).

### Gaps
- The numeric values 0.998 and 0.99 are not printed in Apple's documentation. They come from reverse engineering (Lobanov, and others). I found no Apple primary source stating them, and no evidence that they changed across iOS versions.
- UIScrollView's actual bounce-back spring (stiffness/response, damping) and its stop thresholds are undocumented. The values here (k = 100, ζ = 1, 0.5 physical px) are a reimplementer's choices that "feel right", not measured Apple constants.
- The numeric values of `NSScrollingBehaviorHyperbolicCoefficientTouch` and `...Trackpad` are private and were not found. Whether `c` is 0.55 on macOS is unverified.
- Medium blocked direct fetches of Lobanov's articles (HTTP 403). The article-level quotes are from search summaries; the code quotes are from his GitHub repo, fetched directly.

---

## 2. Android: OverScroller/SplineOverScroller fling curve, edge handling, Android 12+ stretch EdgeEffect

### Takeaway
An Android fling is not exponential. It follows a spline whose total distance and duration come from a "physical coefficient" (g × 39.37 in/m × ppi × 0.84). The parameters are friction 0.015, INFLEXION 0.35 and DECELERATION_RATE = ln 0.78/ln 0.9 ≈ 2.358. When a fling reaches an edge, OverScroller switches to constant-deceleration "ballistic" motion (GRAVITY 2000 px/s², or stronger so it stops within `mOver` px), then springs back with a cubic Hermite curve. The Android 12+ stretch `EdgeEffect` is a closed-form underdamped spring (ω0 = 24.657 rad/s, ζ = 0.98) with a linear "takeover" near rest.

### Cited Findings
**Constants (OverScroller.java SplineOverScroller, ViewConfiguration.java)**
- `GRAVITY = 2000.0f` ("constant gravity value, used in the deceleration phase", px/s²). — [OverScroller.java L581](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#581)
- `DECELERATION_RATE = (float)(Math.log(0.78) / Math.log(0.9))` (≈ 2.3582), `INFLEXION = 0.35f` ("tension lines cross at (INFLEXION, 1)"), `START_TENSION = 0.5f`, `END_TENSION = 1.0f`, `P1 = START_TENSION·INFLEXION`, `P2 = 1 − END_TENSION·(1 − INFLEXION)`, `NB_SAMPLES = 100`. — [OverScroller.java L586–596](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#586)
- `mPhysicalCoeff = SensorManager.GRAVITY_EARTH * 39.37f * ppi * 0.84f` ("look and feel tuning"), where `ppi = density * 160`. — [OverScroller.java L641–645](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#641)
- `SCROLL_FRICTION = 0.015f`, `MINIMUM_FLING_VELOCITY = 50`, `MAXIMUM_FLING_VELOCITY = 8000` (dp/s, scaled by density), `OVERSCROLL_DISTANCE = 0`, `OVERFLING_DISTANCE = 6` (dp). — [ViewConfiguration.java L240–285](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/view/ViewConfiguration.java#240)
- Distance and duration:
  - `l = ln(INFLEXION·|v| / (friction·physCoeff))`
  - `distance = friction·physCoeff·exp(DECELERATION_RATE/(DECELERATION_RATE − 1) · l)`
  - `duration_ms = 1000·exp(l/(DECELERATION_RATE − 1))`
  - Source: [OverScroller.java L783–798](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#783)
- Spline tables: `SPLINE_POSITION[i]` is built by bisection on the cubic Bézier `coef·((1−x)·P1 + x·P2) + x³` (tolerance 1e-5). `update()` interpolates the table linearly over `t = elapsed/splineDuration` and sets `velocity = velocityCoef·splineDistance/splineDuration·1000`. — [OverScroller.java static block and update()](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#598)

**Fling into the edge (classic OverScroller)**
- In `fling()`, if the spline's final position lies beyond min/max, the end is clamped and `adjustDuration` shortens the spline to the edge. When that shortened spline finishes, `continueWhenFinished` sets `mVelocity = mCurrVelocity` and calls `onEdgeReached()`. — [OverScroller.java L747–781, L873–905](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#747)
- `onEdgeReached()`: `distance = v²/(2·|decel|)`. If `distance > mOver` (the allowed overfling distance), it uses `mDeceleration = −sign·v²/(2·mOver)` instead. The state becomes BALLISTIC with `x(t) = v·t + decel·t²/2`. — [OverScroller.java L854–871](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#854)
- After the ballistic apex comes `startSpringback`. It is a CUBIC state with duration `1000·sqrt(−2·delta/decel)` ms (decel = ∓GRAVITY) and position `sign·mOver·(3t² − 2t³)`, a smoothstep. The code notes "TODO take velocity into account". — [OverScroller.java L733–745, L947–953](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#733)

**Android 12+ stretch EdgeEffect**
- `NATURAL_FREQUENCY = 24.657`, `DAMPING_RATIO = 0.98`, `ON_ABSORB_VELOCITY_ADJUSTMENT = 13f` (multiplies the fling's impact velocity on `onAbsorb`), `LINEAR_VELOCITY_TAKE_OVER = 200f`, `LINEAR_DISTANCE_TAKE_OVER = 8.0`, `VELOCITY_THRESHOLD = 0.01`, `VALUE_THRESHOLD = 0.001`. Also `LINEAR_STRETCH_INTENSITY = 0.016f`, `EXP_STRETCH_INTENSITY = 0.016f`, `SCROLL_DIST_AFFECTED_BY_EXP_STRETCH = 0.33f`. — [EdgeEffect.java L98–148](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#98)
- `updateSpring()` is the closed-form underdamped solution evaluated over the real elapsed time Δt:
  - `ωd = ωn·sqrt(1 − ζ²)`
  - `cos = x0`, `sin = (ζ·ωn·x0 + v0)/ωd`
  - `x = e^(−ζωnΔt)·(cos·cos(ωdΔt) + sin·sin(ωdΔt))`, with v as the analytic derivative
  - When `|v| ≤ 200 px/s`, `|x| < 8 px` and the motion is heading back to 0, it switches to constant 200 px/s linear motion "so that it arrives at its destination quicker".
  - Stretch is clamped to ≤ 1 (normalized), and the spring stops at displacement < 0 ("we don't want it stretching the opposite direction").
  - Source: [EdgeEffect.java L749–801, L820–829](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#749)
- The visual stretch per normalized offset u is `0.016·u + 0.016·(1 − exp(−u·e/0.33))`. — [EdgeEffect.java L831–838](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#831)
- The two thresholds' comments don't match their values. `VELOCITY_THRESHOLD = 0.01` is commented "less than 0.1 pixel per second" and `VALUE_THRESHOLD = 0.001` "around 0.01 pixel". — [EdgeEffect.java L94–112](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#94)
- Cross-check: the GitHub aosp-mirror copy last changed EdgeEffect.java on 2021-07-01, and its key constants match android.googlesource.com `refs/heads/main` (checked 2026-12-17). — [AOSP googlesource](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java)

### Inferences
- Computed from the formulas: at density 2.625 (420 dpi), a fling at v = 1000 px/s travels about 95 px in 0.27 s and v = 4000 px/s about 1060 px in 0.76 s. iOS normal travels about 2× farther (1998 px for 4000 px/s) and takes much longer. Android flings feel "shorter and snappier". At density 1.0, 4000 px/s gives 2157 px in 1.54 s, so Android tuning is density-dependent through ppi.
- Converted to spring parameters (unit mass), the stretch spring is k = ωn² ≈ 608 and c = 2ζωn ≈ 48.3. Its "response" is 2π/ωn ≈ 0.255 s, much stiffer than the iOS-like bounce springs in this report (ω0 ≈ 10–14 rad/s).
- The stretch effect does not move content; it scales it. Note also that onAbsorb multiplies the impact velocity by 13.

### Gaps
- I did not examine Jetpack Compose's `OverscrollEffect`/`SplineBasedFloatDecayAnimationSpec`. Compose ports the same spline, but this is unverified here.
- Android's quarterly AOSP source drops (2025+) mean `main` on googlesource may lag shipping builds. I found no evidence that the constants changed.

---

## 3. Browsers: Chromium and Firefox — fling, overscroll, smooth wheel scrolling

### Takeaway
Chromium's touch-fling curves are fixed analytic or Bézier curves. On macOS it rubber-bands with an exponential decay (stiffness 20 / period 1.6, i.e. ω ≈ 12.5 s⁻¹), and on Windows with a Bézier/tanh model. Wheel scrolling is a retargetable cubic-bezier(0.42, 0, 0.58, 1) ease-in-out lasting 100–200 ms depending on delta. Firefox's desktop fling is exactly iOS's 0.998/ms decay (`apz.fling_friction = 0.002`). Its overscroll is a mass-spring-damper with k = 200, ζ = 1.1 and drag resistance `(1 − |o|/L)/16`. Its wheel animation is a Bézier lasting 50–200 ms, scaled from the event rate, with an optional critically damped MSD ("msdPhysics", Nightly only).

### Cited Findings
**Chromium fling**
- `FlingCurve` (ui/events/gestures/fling_curve.cc): `x(t) = α·e^(−γt) − β·t − α` and `v(t) = −α·γ·e^(−γt) − β`, with `α = −5707.62`, `β = 172`, `γ = 3.7`. The start velocity is clamped to `v(0)`, and the curve is entered at the time where `v(t) = v0`, so the deceleration combines exponential and linear terms. — [fling_curve.cc L14–29](https://github.com/chromium/chromium/blob/main/ui/events/gestures/fling_curve.cc#L14)
- `PhysicsBasedFlingCurve` (Microsoft's Windows fling contribution):
  - Control points `P1 = (0.2, 1.0)`, `P2 = (0.55, 1.0)`.
  - `kDefaultPixelDeceleration = 2300` px/s², `kMaxCurveDurationForFling = 2.0` s, `kDefaultPhysicalDeceleration = 2.7559e-5` in/ms², `kDefaultPixelsPerInch = 96`.
  - Distance = constant-deceleration distance, capped at `bounds × 3` (`kDefaultBoundsMultiplier = 3`, times the boost multiplier).
  - Duration = `min(2 s, v/2300)`. P1 is adjusted so the curve's initial slope matches the release velocity.
  - Sources: [physics_based_fling_curve.cc L15–22, L131–150](https://github.com/chromium/chromium/blob/main/ui/events/gestures/physics_based_fling_curve.cc#L15), [physics_based_fling_curve.h L58](https://github.com/chromium/chromium/blob/main/ui/events/gestures/physics_based_fling_curve.h)
- Microsoft upstreamed "Impulse-style scroll animations", a "new Windows fling animation curve" and fling boosting to Chromium in 2019–2020. — [Microsoft Edge blog, Scrolling personality improvements (2020-04-02)](https://blogs.windows.com/msedgedev/2020/04/02/scrolling-personality-improvements/)
- **Version note:** in current Chromium main, `ScrollOffsetAnimationCurve::AnimationType` is only `{ kLinear, kEaseInOut }`. The impulse curve type no longer exists; only a comment still mentions "Impulse-style animation curves". — [scroll_offset_animation_curve.h L114](https://github.com/chromium/chromium/blob/main/cc/animation/scroll_offset_animation_curve.h#L114)

**Chromium smooth wheel scrolling**
- The wheel uses `kEaseInOut` with `DurationBehavior::kInverseDelta`. Keyboard uses `kConstant` (9 frames / 60 = 150 ms), programmatic uses `kDeltaBased` (`sqrt(|delta|)/60` s, capped by a feature param), and autoscroll is linear. — [scroll_offset_animation_curve_factory.cc](https://github.com/chromium/chromium/blob/main/cc/animation/scroll_offset_animation_curve_factory.cc), [scroll_offset_animation_curve.cc](https://github.com/chromium/chromium/blob/main/cc/animation/scroll_offset_animation_curve.cc#L28)
- Easing is cubic-bezier `(0.42, 0, 0.58, 1)`. Inverse-delta duration in 60 Hz frames is 12 frames (200 ms) at |Δ| ≤ 120 px, falling linearly to 6 frames (100 ms) at |Δ| ≥ 480 px. So **bigger wheel deltas get shorter animations**. — [scroll_offset_animation_curve.cc L28–55, L150–157](https://github.com/chromium/chromium/blob/main/cc/animation/scroll_offset_animation_curve.cc#L44)
- Retargeting with `UpdateTarget` keeps the current velocity: the new curve's first control point is `(x1, x1·slope)`, with slope clamped to ±1000 and derived from the current velocity. The new duration is bounded by `2.5 × remainingDelta/velocity` "to minimize the 'rubber-band' bouncing effect". The epsilon is 0.01. — [scroll_offset_animation_curve.cc L61–98](https://github.com/chromium/chromium/blob/main/cc/animation/scroll_offset_animation_curve.cc#L61)

**Chromium elastic overscroll**
- Controller selection: on Windows it is `ElasticOverscrollControllerBezier` (behind `features::kElasticOverscroll`); on every other platform with elastic overscroll (macOS, and Android when enabled) it is `ElasticOverscrollControllerExponential`. — [elastic_overscroll_controller.cc L69–77](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/widget/input/elastic_overscroll_controller.cc#L69)
- Exponential (macOS values; Android values in brackets): `kRubberbandStiffness = 20`, `kRubberbandAmplitude = 0.31` [0.2], `kRubberbandPeriod = 1.6` [1.1].
  - Release animation: `stretch(t) = (stretch0 + v0·t·amplitude)·exp(−t·stiffness/period)`.
  - Drag: `stretch = accumulatedOverscroll / stiffness`, i.e. linear 1/20.
  - Stretching starts only after 10 px of overscroll (`kRubberbandMinimumRequiredDeltaBeforeStretch = 10`).
  - Sources: [elastic_overscroll_controller_exponential.cc L11–60](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/widget/input/elastic_overscroll_controller_exponential.cc#L11), [elastic_overscroll_controller.cc L50, L290–320](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/widget/input/elastic_overscroll_controller.cc#L50)
- Bézier (Windows):
  - Drag stretch: `tanh(2·overscroll/viewport)·(0.1·viewport)`, so it saturates at 10% of the viewport. The inverse uses `atanh`.
  - Fling into the edge produces a forward "overbounce" of `35·sqrt(|v| px/ms)` px, capped at 10% of the viewport. It lasts `min(150 ms, 2.5 ms/px)` on bezier (0.25, 1, 0.99, 1), with P1 adjusted to the impact velocity.
  - Bounce back lasts `min(300 ms, 15 ms/px)` on bezier (0.05, 0.7, 0.25, 1).
  - Velocities below 200 px/s are ignored, to avoid jerks from stray motion.
  - Source: [elastic_overscroll_controller_bezier.cc L14–42, L88–145, L244–303](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/widget/input/elastic_overscroll_controller_bezier.cc#L14)

**Firefox APZ fling and overscroll (prefs in StaticPrefList.yaml)**
- `apz.fling_friction = 0.002`, `apz.fling_stopped_threshold = 0.01`, `apz.fling_min_velocity_threshold = 0.5`, `apz.fling_stop_on_tap_threshold = 0.05`, `apz.fling_curve_function_{x1,y1,x2,y2} = 0,0,1,1` (identity), `apz.velocity_relevance_time_ms = 100`, `apz.max_velocity_queue_size = 5`. — [StaticPrefList.yaml L596–636, L724–734, L892](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml#L621)
- DesktopFlingPhysics: `v *= pow(1 − friction, Δt_ms)`, with v in px/ms, and the fling is cancelled when `|v| ≤ 0.01` px/ms (10 px/s). This is exactly `0.998^ms`, the same as iOS `.normal`. — [DesktopFlingPhysics.h L45–56](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/DesktopFlingPhysics.h#L54)
- Overscroll prefs: `apz.overscroll.spring_stiffness = 200`, `apz.overscroll.damping = 1.1`, `apz.overscroll.max_velocity = 10`, `apz.overscroll.stop_distance_threshold = 5.0`, `apz.overscroll.min_pan_distance_ratio = 1.0`. — [StaticPrefList.yaml L754–790](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml#L777)
- Drag resistance:
  - `resistanceFactor = (1 − |overscroll|/compositionLength)/16`, applied per input delta.
  - Each event's overscroll increment is clamped to ±8 px.
  - The factor tends to 1/16 as overscroll → 0 and to 0 as overscroll → the composition length.
  - Source: [Axis.cpp L136–149](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/Axis.cpp#L136)
- Release or fling into the edge: `StartOverscrollAnimation` **halves** the velocity, clamps it to ±10 px/ms, and converts it to px/s as the MSD model's initial velocity. The animation stops immediately if it crosses the boundary (no oscillation past the edge). It "jumps" to rest when `IsFinished(1.0)`. — [Axis.cpp L196–245](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/Axis.cpp#L196)
- MSD model: unit mass, `a = (dest − p)·k − v·ζ·2·sqrt(k)`. It is integrated with RK4 at a fixed 120 Hz step (`kFixedTimestep = 1/120`) with interpolation. `IsFinished(eps)`: `|dest − p| < eps` and `|v| ≤ 2·eps`, a value "selected through experimentation that revealed that a critically damped system will terminate within 100ms". — [AxisPhysicsMSDModel.cpp L42–75](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/AxisPhysicsMSDModel.cpp#L42), [AxisPhysicsModel.cpp L23–80](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/AxisPhysicsModel.cpp#L23)

**Firefox smooth wheel scrolling**
- Current prefs: `general.smoothScroll.mouseWheel.durationMinMS = 50`, `durationMaxMS = 200`. Lines, pages, scrollbars, pixels and other all use 150/150. Also `durationToIntervalRatio = 200` (%), `currentVelocityWeighting = 0.25`, `stopDecelerationWeighting = 0.4`. — [StaticPrefList.yaml L7353–7468](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml#L7396)
- **Version note:** the wheel durations were 200–400 ms and became 50–200 ms around Firefox 82–83, with a `migrationPercent` rollout. Bug 1418822 says the old range "feels too slow, specially compared with Chrome/Edge". — [Bugzilla 1418822](https://bugzilla.mozilla.org/show_bug.cgi?id=1418822), [Bugzilla 1660933](https://bugzilla.mozilla.org/show_bug.cgi?id=1660933), [Bugzilla 1388848](https://bugzilla.mozilla.org/show_bug.cgi?id=1388848)
- Bézier wheel algorithm:
  - Duration = `clamp(avg of last 3 event intervals × 200%, 50, 200)` ms. A new gesture seeds the history with the maximum interval.
  - Timing function = spline `(dt, dxy, 1 − 0.4, 1)`, where the first control point encodes the current velocity: `slope = v·duration/(dest − pos)`, `dt = 0.25/sqrt(1 + slope²)`, `dxy = slope·0.25/sqrt(1 + slope²)`.
  - If a new event doesn't move the destination and wouldn't extend the end time, the animation is left as is.
  - Source: [ScrollAnimationBezierPhysics.cpp L56–113](https://github.com/mozilla-firefox/firefox/blob/main/layout/generic/ScrollAnimationBezierPhysics.cpp#L56)
- MSD wheel algorithm (`general.smoothScroll.msdPhysics.enabled = @IS_NIGHTLY_BUILD@`):
  - Critically damped (ζ = 1), "non-oscillating".
  - Spring constant `motionBeginSpringConstant = 1250` at gesture start or when the event gap is ≥ 120 ms; `regularSpringConstant = 1000`.
  - `slowdownSpringConstant = 2000` when the gap is ≥ 12 ms and ≥ 1.3× the previous gap ("the current scroll motion is coming to a stop. Use a stiffer spring").
  - Each event re-seeds the spring from the current position and velocity.
  - Source: [ScrollAnimationMSDPhysics.cpp L89–129](https://github.com/mozilla-firefox/firefox/blob/main/layout/generic/ScrollAnimationMSDPhysics.cpp#L89), [StaticPrefList.yaml L7474–7505](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml#L7474)

**WebKit (for comparison)**
- ScrollAnimationSmooth (keyboard and other smooth scrolls): duration = `min(distance/1000 px·s⁻¹, 200 ms)` with an ease-in-out cubic bezier (ease-out when retargeting), plus a time-warped critically damped `DocumentEdgeScrollSpring` for jumps to the document edge. — [WebKit ScrollAnimationSmooth.cpp L46–136](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/ScrollAnimationSmooth.cpp#L46)

### Inferences
- Firefox desktop fling, iOS `.normal` and GTK (friction 4 s⁻¹, roughly iOS at about 2× the friction) all use the same first-order exponential-decay family. Exponential decay is the de facto "desktop-class" fling model, and Android's spline is the outlier.
- Unit conversions (computed):
  - Firefox overscroll k = 200 → ω0 = 14.14 rad/s, response 0.444 s, ζ = 1.1 (slightly overdamped).
  - Chromium macOS exponential: decay rate 20/1.6 = 12.5 s⁻¹ (Android 18.2 s⁻¹). Its form `(x0 + A·v0·t)·e^(−λt)` resembles, but is not exactly, a critically damped spring, which would be `(x0 + (v0 + λx0)t)·e^(−λt)`.
  - Firefox MSD wheel springs: ω0 = 31.6 / 35.4 / 44.7 rad/s for k = 1000 / 1250 / 2000.
- For wheel input, both major browsers pick roughly **100–200 ms**, retarget mid-animation, and keep the current velocity when retargeting. Firefox makes the duration track the event cadence; Chromium makes it track the delta size.

### Gaps
- I did not retrieve the constants of the removed Chromium impulse curve or the commit that removed it.
- Units of `apz.fling_min_velocity_threshold = 0.5` and `apz.fling_stop_on_tap_threshold = 0.05` were not confirmed (likely px/ms or inches/ms). Firefox's AndroidFlingPhysics.cpp, a port of the Android spline, was downloaded but not analysed.
- I didn't find the definition of the `DocumentEdgeScrollSpring` constants in WebKit.

---

## 4. GTK4 / libadwaita and Qt (QScroller, Qt Quick Flickable)

### Takeaway
GTK4 has the cleanest closed-form design. Deceleration is `y'' = −m·y'` with m = 4 s⁻¹, and overshoot is a **critically damped** spring `y'' = −m·y' − (m²/4)·y` with m = 20, i.e. ω0 = 10 rad/s, the same as Lobanov's iOS reimplementation. Both are evaluated analytically from the frame timestamp, and the fling hands its position and velocity to the spring at the edge. libadwaita supplies an analytic damped-spring solver (under-, critically and over-damped) with epsilon 0.001. Qt's QScroller uses a constant-deceleration (OutQuad) model in physical units. Its overshoot is a fixed fraction of the viewport plus a time-based return.

### Cited Findings
**GTK4 GtkKineticScrolling**
- The file header documents the equations. Deceleration is `y'' = −m·y'` with base solutions `1` and `exp(−m·t)`. Overshoot is `y'' = −m·y' − k·y`, "We let k = m²/4, so that the system is critically damped (ie, returns to its equilibrium position as quickly as possible, without oscillating)", with base solutions `exp(−m·t/2)` and `t·exp(−m·t/2)`. — [gtkkineticscrolling.c L22–50](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c#L22)
- Decelerating phase:
  - Coefficients `c1 = v0/m + x0`, `c2 = −v0/m`.
  - `x(t) = c1 + c2·e^(−m·t)`, `v(t) = −m·c2·e^(−m·t)`.
  - If x crosses lower or upper, overshoot is initialised with the current position and velocity (velocity carried over). It stops when `|v| < 0.1` px/s and rounds the position.
  - Source: [gtkkineticscrolling.c L121–124, L181–211](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c#L181)
- Overshoot phase:
  - Coefficients `c1 = x0 − eq`, `c2 = v0 + (m/2)·c1`.
  - `pos = e^(−m·t/2)·(c1 + c2·t)`, `v = c2·e^(−m·t/2) − (m/2)·pos`.
  - If |pos| exceeds `overshoot_width/2`, it is clamped there and the spring restarts with v = 0.
  - It finishes when `|pos| < 0.1` px.
  - Source: [gtkkineticscrolling.c L166–177, L212–232](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c#L212)
- GtkScrolledWindow constants: `MAX_OVERSHOOT_DISTANCE 100` (px; passed as overshoot_width, so the effective clamp is 50 px), `DECELERATION_FRICTION 4`, `OVERSHOOT_FRICTION 20`, `VELOCITY_ACCUMULATION_FLOOR 0.33`, `CEIL 1.0`, `MAX 6.0`, `ANIMATION_DURATION 200`, `MAGIC_SCROLL_FACTOR 2.5`. That last factor multiplies `GDK_SCROLL_UNIT_SURFACE` (pixel-precise, i.e. touchpad) scroll deltas. It also multiplies the initial velocity of the kinetic deceleration started from the scroll controller's `decelerate` signal; for `GDK_SCROLL_UNIT_WHEEL` that velocity is scaled by the wheel-detent step instead. — [gtkscrolledwindow.c L181–201, L1398–1405, L1530–1545](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c#L181)
- Fling boosting (repeat flings): if a new fling is in the same direction and ≥ 0.33× the remaining velocity, it adds `last_v · min((v − 0.33·last_v)/(last_v − 0.33·last_v), 6)`. — [gtkscrolledwindow.c L3414–3432](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c#L3414)
- The `kinetic-scrolling` property doc says "Kinetic scrolling only applies to devices with source GDK_SOURCE_TOUCHSCREEN". The code, however, also starts `gtk_scrolled_window_decelerate` from the scroll controller's end-of-scroll velocity, for both surface (touchpad) and wheel units. — [gtkscrolledwindow.c L703–710](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkscrolledwindow.c#L703)
- WebKitGTK/WPE's `ScrollAnimationKinetic` copies GTK: `decelFriction = 4`, the same accumulation constants, `scrollCaptureThreshold = 150 ms`. It stops when `|v| < 1` or the per-frame movement is < 1 px. — [WebKit ScrollAnimationKinetic.cpp L44–106](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/ScrollAnimationKinetic.cpp#L68)
- Wayland context: `wl_pointer.axis_stop` "enables the client to implement kinetic scrolling". On Wayland the compositor does not generate momentum; the toolkit must. — [Wayland protocol, wl_pointer.axis_stop](https://wayland.app/protocols/wayland#wl_pointer:event:axis_stop)

**libadwaita AdwSpringAnimation**
- `adw_spring_params_new(damping_ratio, mass, stiffness)` uses `damping = damping_ratio · 2·sqrt(mass·stiffness)`. — [adw-spring-params.c L85–97](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-spring-params.c#L85)
- `oscillate()` is the closed form with `β = b/(2m)`, `ω0 = sqrt(k/m)`, `x0 = from − to`, `envelope = e^(−βt)`:
  - Critical: `to + env·(x0 + (β·x0 + v0)·t)`, velocity `env·(−β·t·v0 − β²·t·x0 + v0)`.
  - Under: `ω1 = sqrt(ω0² − β²)`, `to + env·(x0·cos ω1t + ((β·x0 + v0)/ω1)·sin ω1t)`.
  - Over: `ω2 = sqrt(β² − ω0²)`, the same with cosh/sinh.
  - Source: [adw-spring-animation.c L102–156](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-spring-animation.c#L102)
- Default `epsilon = 0.001`. The estimated duration is found by iterating until the value stays within epsilon of the target (`DELTA 0.001`, `MAX_ITERATIONS 20000`); for underdamped springs it starts from the envelope bound `x0 = −ln(ε)/β`. — [adw-spring-animation.c L15–16, L160–240, L528](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-spring-animation.c#L160)

**Qt QScroller (Widgets)**
- Defaults: `scrollingCurve = OutQuad`, `decelerationFactor = 0.125`, `minimumVelocity = 0.05`, `maximumVelocity = 0.5`, `dragVelocitySmoothingFactor = 0.8`, `acceleratingFlickMaximumTime = 1.25`, `acceleratingFlickSpeedupFactor = 3.0`, `overshootDragResistanceFactor = 0.5`, `overshootDragDistanceFactor = 1`, `overshootScrollDistanceFactor = 0.5`, `overshootScrollTime = 0.7`, `snapTime = 0.3`. Per the source comment, "QScrollerProperties are in physical units (meter, seconds) and are converted by QScroller using the current DPI". — [qscrollerproperties.cpp L22–66](https://github.com/qt/qtbase/blob/dev/src/widgets/util/qscrollerproperties.cpp#L22)
- Fling: `deltaTime = 2·|v|/(decelerationFactor·curve'(0))`, `deltaPos = v̂·ppm·deltaTime²·0.5·decelerationFactor`. The source says this "is only correct for QEasingCurve::OutQuad (linear velocity, constant deceleration)". — [qscroller.cpp L1345–1364](https://github.com/qt/qtbase/blob/dev/src/widgets/util/qscroller.cpp#L1345)
- Fling into the edge: it continues past the edge for `0.3 × overshootScrollTime` worth of curve progress, capped at `viewport × 0.5`, then pushes an overshoot segment of `0.7 × overshootScrollTime` (0.49 s) back to the edge on the same easing curve. — [qscroller.cpp L1298–1330](https://github.com/qt/qtbase/blob/dev/src/widgets/util/qscroller.cpp#L1298)
- Drag past the edge is **linear** resistance: overshoot = `excess × 0.5`, clamped to `viewport × 1`. — [qscroller.cpp L1730–1773](https://github.com/qt/qtbase/blob/dev/src/widgets/util/qscroller.cpp#L1730)
- Qt Quick Flickable caps overshoot at `min(QML_FLICK_OVERSHOOT, velocity/3)`. Its deceleration and maximum velocity come from the platform theme hints `FlickDeceleration` and `FlickMaximumVelocity`. — [qquickflickable.cpp L251–295](https://github.com/qt/qtdeclarative/blob/dev/src/quick/items/qquickflickable.cpp#L251)

### Inferences
- GTK's overshoot spring (m = 20 → ω0 = 10 rad/s, response 2π/10 ≈ 0.63 s, ζ = 1) is exactly Lobanov's iOS bounce spring (k = 100, m = 1, ζ = 1). Two independent "iOS-feel" implementations agree on ω0 ≈ 10 rad/s. Computed: a 100 px overshoot settles to < 0.5 px in about 0.74 s at ω0 = 10 and about 0.53 s at Firefox's ω0 = 14.1.
- GTK's deceleration friction of 4 s⁻¹ gives a throw distance of v0/4, half of iOS `.normal` (v0/2.002). GTK compensates partly with `MAGIC_SCROLL_FACTOR = 2.5` on the touchpad velocity.
- Qt's model (constant deceleration, linear drag resistance, time-based overshoot) is the least physical. It is not a good template for an iOS-like feel.

### Gaps
- I did not check whether the KDE Kirigami theme overrides `FlickDeceleration` or `FlickMaximumVelocity`, or what the `QML_FLICK_*` macro values currently are (the macros were not found in the fetched private header).
- libadwaita has no kinetic scrolling of its own; it relies on GtkScrolledWindow. Its swipe-tracker spring presets were not examined.

---

## 5. Spring math for the bounce: parametrizations, conversions, frame-rate-independent closed form

### Takeaway
Use a unit-mass damped harmonic oscillator and evaluate it in closed form at an absolute timestamp. Apple's (response, dampingRatio) or (duration, bounce) parametrization maps to physical parameters by `k = m·(2π/response)²`, `c = 4π·ζ·m/response`, `ζ = 1 − bounce` (for bounce ≥ 0). Apple's own documentation example checks out exactly: duration 0.5, bounce 0.3 gives (m, k, c) = (1, 157.9, 17.6).

### Cited Findings
- SwiftUI `Spring` "convert[s] between different representations of spring parameters". Apple's example: `Spring(duration: 0.5, bounce: 0.3)` gives `(mass, stiffness, damping) = (1.0, 157.9, 17.6)`, and `Spring(mass: 1, stiffness: 100, damping: 10)` gives `(duration, bounce) = (0.63, 0.5)`. — [Apple docs: Spring](https://developer.apple.com/documentation/swiftui/spring)
- `bounce`: "A value of 0 indicates no bounces (a critically damped spring), positive values indicate increasing amounts of bounciness up to a maximum of 1.0 (corresponding to undamped oscillation), and negative values indicate overdamped springs with a minimum value of -1.0." — [Apple docs: Spring.bounce](https://developer.apple.com/documentation/swiftui/spring/bounce)
- Initializers: `init(duration: TimeInterval = 0.5, bounce: Double = 0.0)`, `init(response: Double, dampingRatio: Double)`, `init(mass:stiffness:damping:allowOverDamping:)`, `init(settlingDuration:dampingRatio:epsilon:)`. `Animation.spring(response: 0.5, dampingFraction: 0.825, blendDuration: 0)` is the legacy default, which "preserv[es] velocity from one animation to the next". — [Apple docs: init(duration:bounce:)](https://developer.apple.com/documentation/swiftui/spring/init(duration:bounce:)), [init(response:dampingRatio:)](https://developer.apple.com/documentation/swiftui/spring/init(response:dampingratio:)), [Animation.spring(response:dampingFraction:blendDuration:)](https://developer.apple.com/documentation/swiftui/animation/spring(response:dampingfraction:blendduration:))
- WWDC18: designers tune "damping and response". Response "controls how quickly the value will try and get to the target". Start at 100% damping; add bounce only when the gesture has momentum. — [ASCIIwwdc WWDC18 803](https://asciiwwdc.com/2018/sessions/803)
- Closed forms used in production code, for displacement `x0 = from − to`, initial velocity `v0`, `β = c/(2m) = ζ·ω0`:
  - Critically damped: `x(t) = e^(−βt)·(x0 + (v0 + β·x0)·t)`.
  - Underdamped: `ωd = ω0·sqrt(1 − ζ²)`, `x(t) = e^(−βt)·(x0·cos ωd·t + ((v0 + β·x0)/ωd)·sin ωd·t)`.
  - Overdamped: the same with `ω2 = sqrt(β² − ω0²)` and cosh/sinh.
  - Sources: [libadwaita adw-spring-animation.c L102–156](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-spring-animation.c#L102), [ScrollMechanics SpringTimingParameters.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollMechanics/Sources/SpringTimingParameters.swift), [Android EdgeEffect.java L749–801](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#749)
- Analytic settle-time bounds (Lobanov), with threshold ε:
  - Underdamped: `T = ln((|c1| + |c2|)/ε)/β`, where `c1 = x0` and `c2 = (v0 + β·x0)/ωd`.
  - Critically damped: `T = max( (1/β)·ln(2|c1|/ε), (2/β)·ln(4|c2|/(e·β·ε)) )`, where `c2 = v0 + β·x0`.
  - Source: [SpringTimingParameters.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollMechanics/Sources/SpringTimingParameters.swift)
- Counter-example (integration, not closed form): Firefox integrates its MSD model with RK4 at a fixed 1/120 s step and interpolates. — [AxisPhysicsModel.cpp L23–80](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/AxisPhysicsModel.cpp#L23)

### Inferences
- Conversion table (derived; consistent with Apple's two examples):
  - `ω0 = 2π/response`, `k = m·ω0²`, `c = 2ζ·sqrt(k·m) = 4π·ζ·m/response`.
  - `response = 2π·sqrt(m/k)`, `ζ = c/(2·sqrt(k·m))`.
  - `bounce = 1 − ζ` for ζ ≤ 1.
  - Check: response 0.5 → ω0 = 12.566 → k = 157.9; ζ = 0.7 → c = 2·0.7·12.566 = 17.59 ✓. Second check: k = 100, c = 10 → ω0 = 10 → response 0.628 ✓; ζ = 0.5 → bounce 0.5 ✓.
- The scroll bounce springs found in this research, as SwiftUI-style (response, ζ):

  | Implementation | Response (s) | ζ |
  |---|---|---|
  | GTK and Lobanov (iOS reimplementation) | 0.628 | 1.0 |
  | Firefox APZ | 0.444 | 1.1 |
  | Chromium macOS exponential | ≈ 0.50 (λ = 12.5 equivalent) | critical-like |
  | Android stretch | 0.255 | 0.98 |
  | SwiftUI default (general UI, not scrolling) | 0.5 | 0.825 |

- For a fling that hits the edge mid-flight: start the spring at the crossing time with `x0 = 0` (at the edge, target = edge) and `v0 = v_hit`. A critically damped spring then travels out to a peak overshoot of `v_hit/(e·ω0)` (at `t = 1/ω0`) and returns without crossing back. For example, with ω0 = 10 and v_hit = 2000 px/s the peak is 2000/(2.718·10) ≈ 74 px. GTK caps this at 50 px and Firefox halves the velocity first. A cap or velocity scaling is needed for high-speed flings.
- Closed-form evaluation at absolute time `t = now − t_start` is frame-rate independent and lets the toolkit compute the end time in advance. It can then schedule exactly the frames needed and stop at T, which fits a power-first goal.

### Gaps
- Apple's mapping for negative bounce (overdamped) was not confirmed from a primary source. It is commonly stated as `ζ = 1/(1 + bounce)`, but that is unverified here.
- How SwiftUI computes `settlingDuration` is known only from the doc: target 1.0, initial velocity 0, epsilon 0.001.

---

## 6. When is an animation "settled" (position/velocity epsilons) so it stops producing frames?

### Takeaway
Production code uses thresholds of about 0.1–1 px for position and about 0.01–10 px/s for velocity, or a precomputed duration. The robust pattern is to stop when `|x − target| < ~0.5 physical px AND |v| < a small velocity`, then snap to the exact target. Android and Chromium also stop analytically at a precomputed curve duration.

### Cited Findings
| System | Stop rule | Source |
|---|---|---|
| iOS reimplementation (Lobanov) | fling: remaining distance < 0.5 px (closed-form duration); spring: 0.5/screenScale px (half a physical px) | [SimpleScrollView.swift](https://github.com/super-ultra/ScrollMechanics/blob/master/ScrollExample/Sources/SimpleScrollView.swift) |
| GTK4 kinetic | decel: `|v| < 0.1` px/s → stop and round position; overshoot: `|pos| < 0.1` px → snap | [gtkkineticscrolling.c L206, L227](https://gitlab.gnome.org/GNOME/gtk/-/blob/main/gtk/gtkkineticscrolling.c#L206) |
| WebKitGTK kinetic | `|v| < 1` px/s or moved < 1 px in a frame | [ScrollAnimationKinetic.cpp L106](https://github.com/WebKit/WebKit/blob/main/Source/WebCore/platform/ScrollAnimationKinetic.cpp#L106) |
| Firefox fling | `|v| ≤ 0.01` px/ms (10 px/s) | [DesktopFlingPhysics.h](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/DesktopFlingPhysics.h), [StaticPrefList.yaml L636](https://github.com/mozilla-firefox/firefox/blob/main/modules/libpref/init/StaticPrefList.yaml#L636) |
| Firefox overscroll spring | `|pos| < 1` px and `|v| ≤ 2` px/s, then "jump" to rest; also stop if it crosses the edge | [Axis.cpp L215–245](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/apz/src/Axis.cpp#L215), [AxisPhysicsMSDModel.cpp L60–75](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/AxisPhysicsMSDModel.cpp#L60) |
| Android stretch EdgeEffect | `|v| < 0.01` and displacement < 0.001 px (or < 0); linear 200 px/s takeover inside 8 px | [EdgeEffect.java L98–120, L820–829](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#820) |
| Android OverScroller | ends at the precomputed spline/ballistic/cubic duration (time-based) | [OverScroller.java update()](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/OverScroller.java#907) |
| Chromium fling and smooth scroll | ends at the curve duration; smooth-scroll epsilon 0.01 px for "already at target" | [scroll_offset_animation_curve.cc L58–70](https://github.com/chromium/chromium/blob/main/cc/animation/scroll_offset_animation_curve.cc#L58) |
| libadwaita spring | epsilon 0.001 (value units) | [adw-spring-animation.c L528](https://gitlab.gnome.org/GNOME/libadwaita/-/blob/main/src/adw-spring-animation.c#L528) |
| SwiftUI Spring.settlingDuration | epsilon 0.001 for target 1.0 and initial velocity 0, i.e. relative 0.1% | [Apple docs: settlingDuration](https://developer.apple.com/documentation/swiftui/spring/settlingduration) |
| Chromium macOS rubber band | 10 px minimum before stretch starts (hysteresis, not a settle rule) | [elastic_overscroll_controller.cc L50](https://github.com/chromium/chromium/blob/main/third_party/blink/renderer/platform/widget/input/elastic_overscroll_controller.cc#L50) |

- Firefox's comment on choosing the velocity threshold: "If finishVelocity is set too low, the animation may end long after oscillation has finished, resulting in unnecessary processing. If set too high, the animation may prematurely terminate when expected to overshoot the destination in an under-damped system." It uses 2× the position epsilon. — [AxisPhysicsMSDModel.cpp](https://github.com/mozilla-firefox/firefox/blob/main/gfx/layers/AxisPhysicsMSDModel.cpp#L60)
- Android's rationale for its linear takeover: "When using a spring, as it gets closer to the destination, the speed drops off exponentially. Instead of landing very slowly, a better experience is achieved if the final destination is arrived at quicker." — [EdgeEffect.java L100–106](https://android.googlesource.com/platform/frameworks/base/+/refs/heads/main/core/java/android/widget/EdgeEffect.java#100)

### Inferences
- Relative epsilons (0.001 of the displacement, as in libadwaita and SwiftUI) are a poor fit for scrolling: a 2000 px fling would end only within 2 px, while a 5 px bounce would run long. **Absolute thresholds in physical pixels** suit scrolling better: about 0.5 physical px for position (the Lobanov choice) and roughly ≤ 2–10 px/s for velocity.
- For exponential-decay flings, a velocity-only threshold is wasteful. GTK's 0.1 px/s at friction 4 means about 2.3–2.7 s of frames, mostly sub-pixel motion. A remaining-distance threshold such as `|v|/k < 0.5 px`, equivalent to `|v| < 0.5·k` px/s (about 1 px/s for iOS normal, 2 px/s for GTK), gives a closed-form end time `T = ln(|v0|/(0.5·k))/k`. Computed with r = 0.998: T ≈ 3.45 s for 1000 px/s. A coarser threshold of about 1 physical px, or a minimum-velocity cutoff of about 10–20 px/s like Firefox's 10 px/s, shortens this to about 2–2.5 s; that is a power/feel trade-off to measure.
- Suggested blend for an "iOS-like" toolkit (synthesis, not from any single source):
  1. **Fling:** `v0·0.998^ms` in closed form, with velocity estimated from the last ~100 ms of samples (Firefox `apz.velocity_relevance_time_ms = 100`, Lobanov's 0.1 s rule). Stop when the remaining distance is < 0.5 physical px. Allow `0.99` as a "fast" option.
  2. **Drag past the edge:** `y = (1 − 1/(x·0.55/d + 1))·d` with `d` = viewport extent, applied to the total excess. Use the inverse `x = y·d/(0.55·(d − y))` when the content is grabbed mid-bounce.
  3. **Release or fling into the edge:** a critically damped spring with ω0 ≈ 10–14 rad/s (k = 100–200, m = 1; response 0.44–0.63 s). The fling's analytic velocity at the crossing time is its v0. Optionally cap the overshoot (GTK 50 px; Chromium-Windows 10% of the viewport) or scale v0 (Firefox ×0.5).
  4. **Smooth wheel:** a retargetable ease-in-out of 100–200 ms that keeps the current velocity (Chromium), or a critically damped spring with k ≈ 1000–2000 re-seeded per event (Firefox MSD). Both evaluate analytically.

### Gaps
- No primary source gives Apple's actual frame-stop thresholds for UIScrollView or NSScrollView.
- None of the sources measures the perceptual or power cost of the threshold choices. Measuring that on the target hardware is left to the engineer.
