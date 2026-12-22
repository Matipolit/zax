//! The components: finished parts built from the views in `widgets`, every value taken from the
//! theme (see the components design in `docs/superpowers/specs`).

mod blocks;
mod buttons;
mod chips;
mod code;
mod controls;
mod fields;
pub(crate) mod markdown;
mod menus;
mod pick;
mod screens;
mod status;
mod suggest;
pub(crate) mod tooltip;

pub use blocks::{CodeBlock, Disclosure, Panel, PanelPart, code_block, disclosure, panel};
pub(crate) use blocks::apply_panel_part;
pub use buttons::{Button, IconButton, button, icon_button};
pub use chips::{Badge, Chip, Separator, badge, chip, separator};
pub use code::{CodeEditor, code_editor};
pub use controls::{Segmented, Toggle, segmented, toggle};
pub use fields::{FieldControl, TextArea, TextInput, selectable, text_area, text_input};
pub use menus::{MenuItem, Select, item, select};
pub use markdown::{Markdown, markdown};
pub use suggest::{Suggestion, Suggestions, suggestion};
pub use pick::{PickList, pick_list};
pub use screens::{Cover, Screen, Screens, screen, screens};
pub use status::{Banner, Elapsed, StateMark, Status, banner, describe, elapsed, next_change, state_mark};
pub(crate) use menus::attach as attach_menu;
pub(crate) use menus::attach_context as attach_context_menu;

use crate::theme::Theme;
use crate::ui::Color;

/// What a status-coloured part says: nothing in particular, the accent's, or a status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tone {
    #[default]
    Neutral,
    Accent,
    Positive,
    Negative,
    Warning,
}

impl Tone {
    /// Its colour: for text, icons and dots.
    pub fn color(self, theme: &Theme) -> Color {
        match self {
            Tone::Neutral => theme.text_dim,
            Tone::Accent => theme.accent,
            Tone::Positive => theme.positive,
            Tone::Negative => theme.negative,
            Tone::Warning => theme.warning,
        }
    }

    /// Its colour, faint: behind its text (a badge, a banner).
    pub fn soft(self, theme: &Theme) -> Color {
        let [r, g, b, _] = self.color(theme);
        [r, g, b, 0.14]
    }
}
