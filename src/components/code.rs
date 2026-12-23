//! An editor of code and plain text: monospace, scrolled both ways or wrapped, its lines numbered
//! and coloured one by one. Tab and Shift+Tab indent, Enter keeps the indentation, Page Up and Down
//! move by what shows; what it finds or selects shows without the keyboard too.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use taffy::{FlexDirection, LengthPercentage, LengthPercentageAuto, Style};

use super::fields::{FieldControl, FieldExtras, dress, extras};
use crate::keys::{Key, KeyEvent, Mods};
use crate::reactive::{Scope, Signal};
use crate::text::{LineStyler, TextStyle};
use crate::theme::{TypeSize, space};
use crate::ui::{Axes, BoxStyle, LineTint, NodeId};
use crate::view::{Cx, IntoProp, Prop, View};
use crate::widgets::Editor;

pub struct CodeEditor {
    value: Signal<String>,
    control: FieldControl,
    wrap: Prop<bool>,
    lines: Prop<Option<LineStyler>>,
    indent: Prop<String>,
    caret: Option<Signal<usize>>,
    size: Option<TypeSize>,
    tab: u8,
    numbers: bool,
    tints: Prop<Vec<LineTint>>,
}

/// Edits `value` (two-way) as code: it fills what it is given (`.grow(1.0)`), scrolls, and numbers
/// its lines. Setting `value` starts its undo history again; a change through its control doesn't.
pub fn code_editor(value: Signal<String>) -> CodeEditor {
    CodeEditor { value, control: FieldControl::new(), wrap: Prop::Const(false), lines: Prop::Const(None), indent: Prop::Const("    ".into()), caret: None, size: None, tab: 4, numbers: true, tints: Prop::Const(Vec::new()) }
}

impl CodeEditor {
    /// Lets `control` drive it: focus it, select, replace.
    pub fn control(mut self, control: FieldControl) -> CodeEditor {
        self.control = control;
        self
    }

    /// Whether lines wider than it wrap; else it scrolls sideways.
    pub fn wrap(mut self, on: impl IntoProp<bool>) -> CodeEditor {
        self.wrap = on.into_prop();
        self
    }

    /// Colours its lines, or none: see `LineStyler`.
    pub fn lines(mut self, styler: impl Fn() -> Option<LineStyler> + 'static) -> CodeEditor {
        self.lines = Prop::Dyn(Rc::new(styler));
        self
    }

    /// What Tab puts in: a tab, or so many spaces (four unless told).
    pub fn indent(mut self, unit: impl IntoProp<String>) -> CodeEditor {
        self.indent = unit.into_prop();
        self
    }

    /// Told where the caret is, a byte of the text.
    pub fn caret(mut self, caret: Signal<usize>) -> CodeEditor {
        self.caret = Some(caret);
        self
    }

    pub fn size(mut self, size: TypeSize) -> CodeEditor {
        self.size = Some(size);
        self
    }

    /// How many characters apart its tab stops are (four unless told).
    pub fn tab_stops(mut self, every: u8) -> CodeEditor {
        self.tab = every.max(1);
        self
    }

    /// Runs of its lines tinted behind the text, across its width (the lines a change put in).
    pub fn tints(mut self, tints: impl IntoProp<Vec<LineTint>>) -> CodeEditor {
        self.tints = tints.into_prop();
        self
    }

    /// Whether its lines are numbered (they are unless told).
    pub fn numbers(mut self, on: bool) -> CodeEditor {
        self.numbers = on;
        self
    }
}

impl View for CodeEditor {
    fn build(self, cx: &mut Cx) -> NodeId {
        let theme = cx.theme.clone();
        let size = self.size.unwrap_or(theme.type_scale.body);
        let editor = Editor { value: self.value, multiline: true, placeholder: Prop::Const(String::new()), size: Some(size), styling: None, code: Some(self.tab) };
        let (holder, text, focus) = editor.build_parts(cx);
        let zero = LengthPercentageAuto::length(0.0);
        let lp = LengthPercentage::length;
        let (outer, area) = {
            let mut ui = cx.ui.borrow_mut();
            ui.set_keep_selection(text, true);
            if let Some(caret) = self.caret {
                ui.set_edit_caret(text, caret);
            }
            ui.update_style(holder, |s| {
                s.flex_grow = 1.0;
                s.flex_shrink = 0.0;
                s.padding = taffy::Rect { left: lp(space::S), right: lp(space::L), top: lp(space::S), bottom: lp(space::L) };
            });
            let fill = Style { flex_grow: 1.0, min_size: taffy::Size { width: zero, height: zero }, ..Style::default() };
            let area = ui.new_scroll(Style { flex_basis: taffy::Dimension::length(0.0), ..fill.clone() }, Axes::BOTH);
            ui.set_children(area, &[holder]);
            let outer = ui.new_box(BoxStyle::default(), Style { flex_direction: FlexDirection::Row, ..fill });
            if self.numbers {
                let style = TextStyle { family: theme.ui_font.clone(), mono_family: theme.mono_font.clone(), size: size.size, line: Some(size.line), color: theme.text_faint, code: Some(self.tab) };
                let numbers = ui.new_numbers(text, style, theme.text_dim, (space::M, space::S));
                ui.set_children(outer, &[numbers, area]);
            } else {
                ui.set_children(outer, &[area]);
            }
            (outer, area)
        };
        extras(cx, text, focus, FieldExtras { control: Some(self.control.clone()), ..FieldExtras::default() });
        dress(cx, area, text, focus, Prop::Const(true), Prop::Const(true), true);
        let ui = cx.ui.clone();
        self.wrap.bind(move |on| ui.borrow_mut().set_scroll_axes(area, if on { Axes::VERTICAL } else { Axes::BOTH }));
        let ui = cx.ui.clone();
        self.lines.bind(move |styler| ui.borrow_mut().set_line_styler(text, styler));
        let ui = cx.ui.clone();
        self.tints.bind(move |tints| ui.borrow_mut().set_line_tints(text, tints));
        let (value, control, indent) = (self.value, self.control, self.indent);
        let keys = move |ev: &KeyEvent| {
            let Some(sel) = control.selection() else { return false };
            let edit = if ev.is(Key::Tab, Mods::NONE) {
                value.with_untracked(|t| indented(t, sel, &indent.get_untracked(), false))
            } else if ev.is(Key::Tab, Mods::SHIFT) {
                value.with_untracked(|t| indented(t, sel, &indent.get_untracked(), true))
            } else if ev.is(Key::Enter, Mods::NONE) {
                // Nothing to keep: the line break is typed as any character.
                match value.with_untracked(|t| indentation(t, sel.start).to_owned()) {
                    ws if ws.is_empty() => return false,
                    ws => Some(Edit { select: sel.start + 1 + ws.len()..sel.start + 1 + ws.len(), range: sel, insert: format!("\n{ws}") }),
                }
            } else {
                return false;
            };
            if let Some(e) = edit {
                control.replace(e.range, &e.insert);
                control.select(e.select);
            }
            true
        };
        cx.ui.borrow_mut().set_on_key(area, Rc::new(RefCell::new(keys)), Scope::current());
        outer
    }
}

/// `range` of a text becomes `insert`, and `select` of the new text is selected.
#[derive(Debug, PartialEq)]
struct Edit {
    range: Range<usize>,
    insert: String,
    select: Range<usize>,
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The spaces and tabs the line of byte `at` starts with, up to `at`.
fn indentation(text: &str, at: usize) -> &str {
    let line = &text[line_start(text, at)..at];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// What Tab (`out`: Shift+Tab) does with `sel` selected: the lines it is on are indented by `unit`
/// or back; within one line, Tab goes to the next stop instead. `None`: nothing.
fn indented(text: &str, sel: Range<usize>, unit: &str, out: bool) -> Option<Edit> {
    let first = line_start(text, sel.start);
    if !out && !text[sel.clone()].contains('\n') {
        let insert = match unit {
            "\t" => "\t".to_owned(),
            _ => " ".repeat(unit.len() - text[first..sel.start].chars().count() % unit.len()),
        };
        let caret = sel.start + insert.len();
        return Some(Edit { range: sel, insert, select: caret..caret });
    }
    // A selection that ends at a line's start isn't on that line.
    let last = if sel.end > sel.start && text[..sel.end].ends_with('\n') { sel.end - 1 } else { sel.end };
    let end = text[last..].find('\n').map_or(text.len(), |i| last + i);
    let width = if unit == "\t" { 4 } else { unit.len() };
    let mut insert = String::new();
    let (mut start, mut stop, mut at) = (sel.start, sel.end, first);
    for (i, line) in text[first..end].split('\n').enumerate() {
        if i > 0 {
            insert.push('\n');
        }
        let (add, cut) = if out {
            ("", if line.starts_with('\t') { 1 } else { line.bytes().take(width).take_while(|b| *b == b' ').count() })
        } else {
            (if line.is_empty() { "" } else { unit }, 0)
        };
        insert.push_str(add);
        insert.push_str(&line[cut..]);
        if i == 0 {
            // From the line's very start, what is put in is selected too.
            start = if sel.start == first { first } else { (sel.start + add.len()).saturating_sub(cut).max(first) };
        }
        if at <= sel.end {
            stop = stop + add.len() - cut.min(sel.end - at);
        }
        at += line.len() + 1;
    }
    (insert != text[first..end]).then(|| Edit { range: first..end, insert, select: start..stop.max(start) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` with its selection between `[` and `]` (a caret: `|`), after Tab or Shift+Tab.
    fn tab(marked: &str, unit: &str, out: bool) -> Option<String> {
        let plain = marked.replace(['[', ']', '|'], "");
        let sel = match marked.find('|') {
            Some(i) => i..i,
            None => marked.find('[').unwrap()..marked.find(']').unwrap() - 1,
        };
        let e = indented(&plain, sel, unit, out)?;
        let mut now = plain;
        now.replace_range(e.range, &e.insert);
        if e.select.is_empty() {
            now.insert(e.select.start, '|');
        } else {
            now.insert(e.select.end, ']');
            now.insert(e.select.start, '[');
        }
        Some(now)
    }

    #[test]
    fn tab_goes_to_the_next_stop() {
        assert_eq!(tab("|a", "    ", false).unwrap(), "    |a");
        assert_eq!(tab("x\nab|c", "    ", false).unwrap(), "x\nab  |c");
        assert_eq!(tab("ab|", "\t", false).unwrap(), "ab\t|");
        assert_eq!(tab("a[b]c", "  ", false).unwrap(), "a |c", "a selection in a line is typed over");
    }

    #[test]
    fn tab_indents_the_lines_selected() {
        assert_eq!(tab("[a\n\nb]\nc", "  ", false).unwrap(), "[  a\n\n  b]\nc", "an empty line stays so");
        assert_eq!(tab("a[a\nb]", "\t", false).unwrap(), "\ta[a\n\tb]");
        assert_eq!(tab("[a\nb\n]c", "  ", false).unwrap(), "[  a\n  b\n]c", "not the line it ends before");
    }

    #[test]
    fn shift_tab_takes_a_step_back() {
        assert_eq!(tab("      a|", "    ", true).unwrap(), "  a|");
        assert_eq!(tab("  |  a", "    ", true).unwrap(), "|a");
        assert_eq!(tab("[\ta\n  b\nc]", "    ", true).unwrap(), "[a\nb\nc]");
        assert_eq!(tab("a|", "    ", true), None);
    }

    #[test]
    fn a_new_line_starts_as_deep_as_the_one_before() {
        assert_eq!(indentation("a\n  \tb c", 7), "  \t");
        assert_eq!(indentation("    b", 2), "  ", "no deeper than the caret was");
        assert_eq!(indentation("b", 1), "");
    }
}
