//! Visual and Visual-line mode.

use super::edit::{chars_span, lines_span};
use super::motion::Mot;
use super::text::clamp_normal;
use super::{Effect, Key, Mode, Op, Vim};

impl Vim {
    pub(super) fn visual_key(&mut self, key: Key, text: &str) -> Effect {
        let Some(c) = key.as_char() else {
            return if key == Key::CtrlR {
                Effect::redo()
            } else {
                self.leave_visual(text)
            };
        };
        if let Some(prefix) = self.prefix.take() {
            return self
                .jump(prefix, c, text)
                .unwrap_or_else(|| self.show(text));
        }
        if self.push_digit(c) {
            return self.show(text);
        }
        if let Some(op) = visual_op(c) {
            return self.operate_on_selection(op, c.is_uppercase(), text);
        }
        if let Some(mot) = Mot::from_key(c) {
            return self.motion_cmd(mot, text);
        }
        self.visual_command(c, text)
    }

    fn visual_command(&mut self, c: char, text: &str) -> Effect {
        match c {
            'v' => self.switch_visual(Mode::Visual, text),
            'V' => self.switch_visual(Mode::VisualLine, text),
            'o' => {
                std::mem::swap(&mut self.anchor, &mut self.head);
                self.show(text)
            }
            'g' | 'f' | 'F' | 't' | 'T' => {
                self.prefix = Some(c);
                self.show(text)
            }
            _ => self.show(text),
        }
    }

    /// Applies `op` to the selection; the uppercase keys take whole lines.
    fn operate_on_selection(&mut self, op: Op, whole_lines: bool, text: &str) -> Effect {
        let span = if whole_lines || self.mode == Mode::VisualLine {
            lines_span(text, self.anchor, self.head)
        } else {
            chars_span(text, self.anchor, self.head, true)
        };
        let from = self.anchor.min(self.head);
        self.mode = Mode::Normal;
        self.clear_pending();
        self.apply_op(op, span, from, text)
    }

    /// `v` and `V` switch between the two modes, or leave the current one.
    fn switch_visual(&mut self, mode: Mode, text: &str) -> Effect {
        if self.mode == mode {
            return self.leave_visual(text);
        }
        self.mode = mode;
        self.show(text)
    }

    fn leave_visual(&mut self, text: &str) -> Effect {
        self.mode = Mode::Normal;
        self.head = clamp_normal(text, self.head);
        self.cancel(text)
    }
}

fn visual_op(key: char) -> Option<Op> {
    match key {
        'd' | 'x' | 'D' | 'X' => Some(Op::Delete),
        'y' | 'Y' => Some(Op::Yank),
        'c' | 's' | 'C' | 'S' => Some(Op::Change),
        _ => None,
    }
}
