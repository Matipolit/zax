//! Styled runs of a text being typed: how an editor's styling hook says which stretches are bold,
//! code, a heading, and which characters are Markdown's own symbols. The flags are Kapelle's
//! (`kapelle_core::composer_style`), so its runs come through unchanged; the Markdown rules stay
//! with the caller, the editor only draws runs.

use std::ops::Range;

/// Bold.
pub const STRONG: u16 = 1 << 0;
/// Italic.
pub const EMPHASIS: u16 = 1 << 1;
/// Struck through.
pub const STRIKE: u16 = 1 << 2;
/// Inline code.
pub const CODE: u16 = 1 << 3;
/// A link's text.
pub const LINK: u16 = 1 << 4;
/// The body of a code block.
pub const CODE_BLOCK: u16 = 1 << 5;
/// A symbol hidden off the caret's line (`**`, backticks, `#`s): on it, shown dimmed.
pub const SYMBOL: u16 = 1 << 6;
/// A symbol always shown, dimmed: list markers, `>`, fences.
pub const BLOCK_SYMBOL: u16 = 1 << 7;
/// A heading's level, 1 to 6, in these bits; 0 outside headings.
pub const HEADING_SHIFT: u16 = 8;
pub const HEADING_MASK: u16 = 0b111 << HEADING_SHIFT;

/// A stretch of the text (bytes) styled as `flags` say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleRun {
    pub range: Range<usize>,
    pub flags: u16,
}

/// How much larger a heading of each level is (Kapelle's composer).
pub(crate) fn heading_scale(level: u16) -> f32 {
    match level {
        1 => 1.5,
        2 => 1.3,
        3 => 1.15,
        _ => 1.0,
    }
}
