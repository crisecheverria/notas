//! Operators and the commands that change the text.

use std::ops::Range;

use super::motion::{LinePos, Mot};
use super::text::{
    advance, clamp_normal, first_nonblank, line_end, line_index, line_range, line_start,
    line_starts, next_char, prev_char,
};
use super::{Edit, Effect, Mode, Op, Register, Vim, object};

/// The text an operator acts on. For linewise spans the range includes the
/// trailing newline when there is one.
pub struct Span {
    pub range: Range<usize>,
    pub linewise: bool,
}

type Command = fn(&mut Vim, &str) -> Effect;

/// Normal-mode commands that act on their own, without a motion.
const COMMANDS: &[(char, Command)] = &[
    ('x', |vim, text| {
        vim.shorthand(Op::Delete, Mot::Side { right: true }, text)
    }),
    ('X', |vim, text| {
        vim.shorthand(Op::Delete, Mot::Side { right: false }, text)
    }),
    ('D', |vim, text| {
        vim.shorthand(Op::Delete, Mot::Line(LinePos::End), text)
    }),
    ('C', |vim, text| {
        vim.shorthand(Op::Change, Mot::Line(LinePos::End), text)
    }),
    ('s', |vim, text| {
        vim.shorthand(Op::Change, Mot::Side { right: true }, text)
    }),
    ('S', |vim, text| vim.line_op(Op::Change, text)),
    ('Y', |vim, text| vim.line_op(Op::Yank, text)),
    ('p', |vim, text| vim.paste(true, text)),
    ('P', |vim, text| vim.paste(false, text)),
    ('u', |vim, _| vim.undo()),
    ('J', |vim, text| vim.join(text)),
    ('~', |vim, text| vim.toggle_case(text)),
    ('i', |vim, text| vim.enter_insert(vim.head, text)),
    ('a', |vim, text| {
        vim.enter_insert(vim.after_cursor(text), text)
    }),
    ('I', |vim, text| {
        vim.enter_insert(first_nonblank(text, vim.head), text)
    }),
    ('A', |vim, text| {
        vim.enter_insert(line_end(text, vim.head), text)
    }),
    ('o', |vim, text| vim.open_line(true, text)),
    ('O', |vim, text| vim.open_line(false, text)),
    ('v', |vim, text| vim.enter_visual(Mode::Visual, text)),
    ('V', |vim, text| vim.enter_visual(Mode::VisualLine, text)),
];

impl Vim {
    pub(super) fn command(&mut self, key: char, text: &str) -> Effect {
        match COMMANDS.iter().find(|(k, _)| *k == key) {
            Some((_, run)) => run(self, text),
            // Unsupported (`.`, `:`, `q`…): swallow it so it is not typed into
            // the note.
            None => self.cancel(text),
        }
    }

    fn undo(&mut self) -> Effect {
        self.clear_pending();
        Effect {
            undo: true,
            ..Effect::handled()
        }
    }

    fn enter_insert(&mut self, at: usize, text: &str) -> Effect {
        self.clear_pending();
        self.mode = Mode::Insert;
        self.head = at.min(text.len());
        self.show(text)
    }

    fn enter_visual(&mut self, mode: Mode, text: &str) -> Effect {
        self.mode = mode;
        self.anchor = self.head;
        self.cancel(text)
    }

    /// The position after the cursor, without leaving the line.
    fn after_cursor(&self, text: &str) -> usize {
        advance(text, self.head, 1, line_end(text, self.head))
    }

    /// Makes one edit and leaves the cursor and mode it asks for.
    fn apply(&mut self, text: &str, edit: Edit) -> Effect {
        let Edit {
            range,
            with,
            cursor,
            mode,
        } = edit;
        let new_text = [&text[..range.start], &with, &text[range.end..]].concat();
        let cursor = cursor.min(new_text.len());
        self.mode = mode;
        self.head = if mode == Mode::Insert {
            cursor
        } else {
            clamp_normal(&new_text, cursor)
        };
        Effect {
            edit: Some((range, with)),
            ..self.show(&new_text)
        }
    }

    // ---- operators -------------------------------------------------------

    /// `dd`, `cc`, `yy` (and `S`, `Y`) over `count` lines.
    pub(super) fn line_op(&mut self, op: Op, text: &str) -> Effect {
        let count = self.total_count();
        let from = self.head;
        let starts = line_starts(text);
        let line = line_index(&starts, from);
        let last = (line + count - 1).min(starts.len() - 1);
        let (s, e) = line_range(text, from, starts[last]);
        self.clear_pending();
        let span = Span {
            range: s..e,
            linewise: true,
        };
        self.apply_op(op, span, from, text)
    }

    fn shorthand(&mut self, op: Op, mot: Mot, text: &str) -> Effect {
        // `x` must not need a trailing char on an empty line.
        let empty_line = line_end(text, self.head) == line_start(text, self.head);
        let nothing_there = mot == Mot::Side { right: true } && empty_line;
        if text.is_empty() || nothing_there {
            return self.cancel(text);
        }
        self.op = Some(op);
        self.motion_cmd(mot, text)
    }

    /// Applies `op` to `span`; `from` is where the cursor was.
    pub(super) fn apply_op(&mut self, op: Op, span: Span, from: usize, text: &str) -> Effect {
        let mut yanked = text[span.range.clone()].to_string();
        if span.linewise && !yanked.ends_with('\n') {
            yanked.push('\n');
        }
        self.register = Register {
            text: yanked.clone(),
            linewise: span.linewise,
        };
        let effect = match op {
            Op::Yank => {
                let cursor = if span.linewise {
                    from
                } else {
                    span.range.start
                };
                self.head = clamp_normal(text, cursor);
                self.show(text)
            }
            Op::Delete => self.delete(span, text),
            Op::Change => self.change(span, text),
        };
        Effect {
            clipboard: Some(yanked),
            ..effect
        }
    }

    fn delete(&mut self, span: Span, text: &str) -> Effect {
        let Range { mut start, end } = span.range;
        let mut cursor = start;
        if span.linewise {
            let last_line = end == text.len() && !text[start..end].ends_with('\n');
            if last_line && start > 0 {
                start -= 1; // drop the newline before the last line too
            }
            // First non-blank of the line that moves into place.
            let preview = [&text[..start], &text[end..]].concat();
            cursor = first_nonblank(&preview, start);
        }
        self.replace(text, start..end, String::new(), cursor)
    }

    fn change(&mut self, span: Span, text: &str) -> Effect {
        let Range { start, mut end } = span.range;
        if span.linewise && text[start..end].ends_with('\n') {
            end -= 1; // keep the line itself
        }
        self.apply(
            text,
            Edit {
                range: start..end,
                with: String::new(),
                cursor: start,
                mode: Mode::Insert,
            },
        )
    }

    pub(super) fn text_object(&mut self, around: bool, key: char, text: &str) -> Effect {
        let from = self.head;
        let op = self.op;
        self.clear_pending();
        match op.zip(object::find(text, from, key, around)) {
            Some((op, range)) => {
                let span = Span {
                    range,
                    linewise: false,
                };
                self.apply_op(op, span, from, text)
            }
            None => self.show(text),
        }
    }

    fn paste(&mut self, after: bool, text: &str) -> Effect {
        let count = self.total_count();
        self.clear_pending();
        if self.register.text.is_empty() {
            return self.show(text);
        }
        let with = self.register.text.repeat(count);
        if self.register.linewise {
            return self.paste_lines(after, with, text);
        }
        let at = if after {
            self.after_cursor(text)
        } else {
            self.head
        };
        let cursor = at + prev_char(&with, with.len());
        self.replace(text, at..at, with, cursor)
    }

    fn paste_lines(&mut self, after: bool, lines: String, text: &str) -> Effect {
        let le = line_end(text, self.head);
        if after && le == text.len() {
            // No line break to paste after, so bring one.
            let with = format!("\n{}", lines.trim_end_matches('\n'));
            let cursor = le + 1 + first_nonblank(&with[1..], 0);
            return self.replace(text, le..le, with, cursor);
        }
        let at = if after {
            le + 1
        } else {
            line_start(text, self.head)
        };
        let cursor = at + first_nonblank(&lines, 0);
        self.replace(text, at..at, lines, cursor)
    }

    /// Replaces `range` and stays in Normal mode.
    fn replace(&mut self, text: &str, range: Range<usize>, with: String, cursor: usize) -> Effect {
        let mode = Mode::Normal;
        self.apply(
            text,
            Edit {
                range,
                with,
                cursor,
                mode,
            },
        )
    }

    fn open_line(&mut self, below: bool, text: &str) -> Effect {
        self.clear_pending();
        let ls = line_start(text, self.head);
        let le = line_end(text, self.head);
        let indent: String = text[ls..le]
            .chars()
            .take_while(|c| matches!(c, ' ' | '\t'))
            .collect();
        let (at, with, cursor) = if below {
            (le, format!("\n{indent}"), le + 1 + indent.len())
        } else {
            (ls, format!("{indent}\n"), ls + indent.len())
        };
        self.apply(
            text,
            Edit {
                range: at..at,
                with,
                cursor,
                mode: Mode::Insert,
            },
        )
    }

    pub(super) fn replace_chars(&mut self, c: char, text: &str) -> Effect {
        let count = self.total_count();
        self.clear_pending();
        let rest = &text[self.head..line_end(text, self.head)];
        if rest.chars().take(count).count() < count {
            return self.show(text);
        }
        let end = advance(text, self.head, count, text.len());
        let with: String = std::iter::repeat_n(c, count).collect();
        let cursor = self.head + with.len() - c.len_utf8();
        self.replace(text, self.head..end, with, cursor)
    }

    fn toggle_case(&mut self, text: &str) -> Effect {
        let count = self.total_count();
        self.clear_pending();
        let end = advance(text, self.head, count, line_end(text, self.head));
        if end == self.head {
            return self.show(text);
        }
        let with = text[self.head..end].chars().map(toggled).collect();
        self.replace(text, self.head..end, with, end)
    }

    fn join(&mut self, text: &str) -> Effect {
        let joins = self.total_count().max(2) - 1;
        self.clear_pending();
        let first_end = line_end(text, self.head);
        if first_end >= text.len() {
            return self.show(text);
        }
        // No space is added after a blank first line.
        let mut spaced = !text[line_start(text, first_end)..first_end]
            .trim()
            .is_empty();
        let mut with = String::new();
        let mut end = first_end;
        for _ in 0..joins {
            if end >= text.len() {
                break;
            }
            let next = end + 1;
            end = line_end(text, next);
            let body = text[next..end].trim_start();
            let glued = body.is_empty() || body.starts_with(')');
            if spaced && !glued {
                with.push(' ');
            }
            with.push_str(body);
            spaced = true;
        }
        self.replace(text, first_end..end, with, first_end)
    }
}

fn toggled(c: char) -> String {
    if c.is_uppercase() {
        c.to_lowercase().collect()
    } else {
        c.to_uppercase().collect()
    }
}

/// The lines from the one containing `a` to the one containing `b`.
pub fn lines_span(text: &str, a: usize, b: usize) -> Span {
    let (start, end) = line_range(text, a.min(b), a.max(b));
    Span {
        range: start..end,
        linewise: true,
    }
}

/// The characters from `a` up to `b`, with the one at `b` when `inclusive`.
pub fn chars_span(text: &str, a: usize, b: usize, inclusive: bool) -> Span {
    let (start, last) = (a.min(b), a.max(b));
    let end = if inclusive {
        next_char(text, last)
    } else {
        last
    };
    Span {
        range: start..end,
        linewise: false,
    }
}
