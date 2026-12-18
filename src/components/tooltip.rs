//! Tooltips: a few words about a view, shown in a small popup above it once the pointer has
//! rested on it for 600 ms. Leaving or pressing closes it; after a press it waits for the pointer
//! to leave and come back. It takes no input, nor any from its view, and, once shown, costs
//! nothing.

use std::rc::Rc;
use std::time::Duration;

use crate::reactive;
use crate::theme::{radius, space};
use crate::ui::NodeId;
use crate::view::{Cx, Prop, View, ViewExt};
use crate::widgets::{Popup, attach_popup, column, text};

/// How long the pointer rests before a tooltip shows.
pub(crate) const DELAY: Duration = Duration::from_millis(600);

/// Gives `id` a tooltip saying `words`; see `ViewExt::tooltip`.
pub(crate) fn attach(cx: &mut Cx, id: NodeId, words: Prop<String>) {
    let words: Rc<dyn Fn() -> String> = match words {
        Prop::Const(s) => Rc::new(move || s.clone()),
        Prop::Dyn(f) => f,
    };
    let (hover, presses, shown) = (reactive::signal(false), reactive::signal(0u32), reactive::signal(false));
    {
        let mut ui = cx.ui.borrow_mut();
        // Watched, not taken: a click on it goes on to what it is in (a row), and the pointer
        // over a button inside it is still over it.
        ui.add_hover_watcher(id, hover);
        // Counted, not watched: a quick click's press and release can come in one batch.
        ui.add_press_counter(id, presses);
    }
    // The presses there were when the pointer came: one more, and no tooltip until it leaves.
    let mut came = None;
    let said = words.clone();
    reactive::effect(move || {
        let (over, count) = (hover.get(), presses.get());
        if !over {
            came = None;
        } else if came.is_none() {
            came = Some(count);
        }
        if over && came == Some(count) {
            // Owned by this run: leaving or pressing reruns it, which stops the delay.
            let said = said.clone();
            reactive::timeout(DELAY, move || {
                if !said().is_empty() {
                    shown.set(true);
                }
            });
        } else {
            shown.set(false);
        }
    });
    let theme = cx.theme.clone();
    let spec = Popup::above().align_center().no_input().radius(radius::SMALL);
    let content = Rc::new(move |cx: &mut Cx| {
        let words = words.clone();
        column((text(move || words()).size(theme.type_scale.caption.size).color(theme.text),)).padding_xy(space::S, space::XS).build(cx)
    });
    attach_popup(cx, id, shown, spec, content);
}
