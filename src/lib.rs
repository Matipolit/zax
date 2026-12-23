//! zax: a small UI toolkit for Wayland and Vulkan whose first goal is to do no work that isn't
//! needed: nothing at all while nothing changes, and only the changed pixels when something does.
//!
//! The path of a change:
//!
//! 1. A signal changes (`reactive`). Only the effects that read it run again, each setting one
//!    property of one node in the tree (`ui`).
//! 2. The tree classifies the change: paint damages the node where it is; layout marks it in
//!    Taffy, and the layout pass damages what moved.
//! 3. The run loop (`app`) waits for the compositor's frame callback, acquires a swapchain image,
//!    and works out what that image lacks (`damage`).
//! 4. The renderer (`render`) draws only the primitives under those rectangles, scissored to
//!    them, into the image's kept content.
//! 5. It presents the frame's damage to the compositor through `VK_KHR_incremental_present`.
//!
//! Views (`view`, `widgets`) build the nodes once.
//!
//! ```no_run
//! use zax::{Cx, Options, View, ViewExt, button, column, row, spinner, text, text_input};
//!
//! fn demo(cx: &mut Cx) -> impl View + use<> {
//!     let count = cx.signal(0);
//!     let spinning = cx.signal(false);
//!     column((
//!         text("zax").size(24.0),
//!         row((
//!             button("Click me").on_click(move || count.update(|c| *c += 1)),
//!             text(move || format!("Clicked {} times", count.get())),
//!         ))
//!         .gap(16.0)
//!         .align_center(),
//!         row((
//!             button(move || if spinning.get() { "Stop" } else { "Spin" })
//!                 .on_click(move || spinning.update(|s| *s = !*s)),
//!             spinner().visible(spinning),
//!         ))
//!         .gap(16.0),
//!         text_input().placeholder("Click to focus; the caret blinks"),
//!     ))
//!     .padding(24.0)
//!     .gap(12.0)
//! }
//!
//! fn main() {
//!     zax::run(Options { title: "demo".into(), ..Options::default() }, demo).unwrap();
//! }
//! ```

pub mod app;
mod clock;
mod damage;
mod geom;
mod icons;
mod images;
mod icons_data;
mod keys;
mod mail;
mod xkb;
pub mod motion;
mod platform;
pub mod reactive;
mod render;
mod scroll;
mod shot;
pub mod style;
mod text;
pub mod theme;
mod ui;
mod view;
mod wayland;
mod widgets;
pub mod components;

pub use app::{Driver, Options, PaintStats, run};
pub use taffy;
pub use geom::{LRect, Rect};
pub use icons::{Glyph, Icon, filled};
pub use keys::{Key, KeyEvent, Mods};
pub use reactive::Signal;
pub use mail::Sender;
pub use ui::{Align, Click, Color, CursorShape, Drag, DragPhase, DropKind, Dropped, EditMode, LineTint, MouseButton, NodeId, PopupInfo, PopupSpec, Side, Stroke, Wheel, WindowRequest, rgb};
pub use theme::{Controls, MenuStyle, Motion, Radii, Shadow, Theme, ToggleStyle, TypeScale, TypeSize, oklch, radius, space};
pub use view::{AnyView, Clipboard, Cx, IntoProp, Prop, Styled, View, ViewExt, ViewSeq, WindowControl, Selected};
pub use motion::{Ease, Transition};
pub use text::{LineStyler, Span, SpanStyle, span};
pub use components::{Cover, FieldControl, MenuItem, PanelPart, PickList, Screen, Screens, pick_list, screen, screens, Status, Suggestion, Suggestions, Tone, badge, banner, button, chip, code_block, code_editor, disclosure, markdown, elapsed, icon_button, item, panel, segmented, select, selectable, separator, state_mark, suggestion, text_area, text_input, toggle};
pub use widgets::{Editor, Empty, ImageView, Popup, Rows, ScrollControl, Strokes, Switch, column, editor, empty, for_each, for_rows, icon, image, rich, row, scroll, spinner, strokes, switch, text};
pub use images::{Fit, ImageData, clamp_center, fit_zoom};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod component_tests;
