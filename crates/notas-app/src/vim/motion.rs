//! Working out where a motion such as `w`, `j` or `f,` lands.

use super::text::{
    advance, first_nonblank, line_end, line_index, line_start, line_starts, next_char, prev_char,
    word_back, word_end, word_fwd,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mot {
    Side { right: bool },
    Vertical { down: bool },
    Word(Word, bool),
    Line(LinePos),
    File { end: bool },
    Paragraph { forward: bool },
    Find(Find),
    RepeatFind { reverse: bool },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Word {
    Next,
    Back,
    End,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LinePos {
    Start,
    FirstNonBlank,
    End,
}

/// An `f F t T` search for a character within the line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Find {
    pub ch: char,
    pub forward: bool,
    pub till: bool,
}

/// The single-key motions. The flag on words is for the big ones (`W B E`).
const KEYS: &[(char, Mot)] = &[
    ('h', Mot::Side { right: false }),
    ('l', Mot::Side { right: true }),
    (' ', Mot::Side { right: true }),
    ('j', Mot::Vertical { down: true }),
    ('k', Mot::Vertical { down: false }),
    ('w', Mot::Word(Word::Next, false)),
    ('W', Mot::Word(Word::Next, true)),
    ('b', Mot::Word(Word::Back, false)),
    ('B', Mot::Word(Word::Back, true)),
    ('e', Mot::Word(Word::End, false)),
    ('E', Mot::Word(Word::End, true)),
    ('0', Mot::Line(LinePos::Start)),
    ('^', Mot::Line(LinePos::FirstNonBlank)),
    ('$', Mot::Line(LinePos::End)),
    ('G', Mot::File { end: true }),
    ('{', Mot::Paragraph { forward: false }),
    ('}', Mot::Paragraph { forward: true }),
    (';', Mot::RepeatFind { reverse: false }),
    (',', Mot::RepeatFind { reverse: true }),
];

impl Mot {
    pub fn from_key(key: char) -> Option<Self> {
        KEYS.iter().find(|(k, _)| *k == key).map(|(_, mot)| *mot)
    }
}

/// Where a motion lands, and how an operator should treat it.
pub struct Motion {
    pub to: usize,
    pub linewise: bool,
    pub inclusive: bool,
    pub vertical: bool,
}

impl Motion {
    pub fn exclusive(to: usize) -> Self {
        Self {
            to,
            linewise: false,
            inclusive: false,
            vertical: false,
        }
    }

    pub fn inclusive(to: usize) -> Self {
        Self {
            inclusive: true,
            ..Self::exclusive(to)
        }
    }

    pub fn linewise(to: usize) -> Self {
        Self {
            linewise: true,
            ..Self::exclusive(to)
        }
    }
}

/// The starting point of a motion.
pub struct Query<'a> {
    pub text: &'a str,
    pub from: usize,
    pub count: usize,
    /// The user typed the count, rather than it defaulting to 1.
    pub explicit: bool,
    /// An operator is waiting for this motion.
    pub for_op: bool,
}

/// What motions remember from one key to the next.
#[derive(Default)]
pub struct Memory {
    pub want_col: Option<usize>,
    pub last_find: Option<Find>,
}

impl Query<'_> {
    pub fn resolve(&self, mot: Mot, memory: &mut Memory) -> Option<Motion> {
        match mot {
            Mot::Side { right } => self.side(right),
            Mot::Vertical { down } => self.vertical(down, &mut memory.want_col),
            Mot::Word(word, big) => Some(self.word(word, big)),
            Mot::Line(pos) => Some(self.line(pos)),
            Mot::File { end } => Some(self.file(end)),
            Mot::Paragraph { forward } => Some(self.paragraph(forward)),
            Mot::Find(find) => self.find(find, false),
            Mot::RepeatFind { reverse } => self.repeat_find(memory.last_find, reverse),
        }
    }

    fn side(&self, right: bool) -> Option<Motion> {
        let to = if right { self.right() } else { self.left() };
        (to != self.from).then(|| Motion::exclusive(to))
    }

    fn left(&self) -> usize {
        let start = line_start(self.text, self.from);
        let mut p = self.from;
        for _ in 0..self.count {
            if p <= start {
                break;
            }
            p = prev_char(self.text, p);
        }
        p
    }

    fn right(&self) -> usize {
        let ls = line_start(self.text, self.from);
        let le = line_end(self.text, self.from);
        // Only an operator can reach past the last character.
        let max = if self.for_op || le == ls {
            le
        } else {
            prev_char(self.text, le)
        };
        advance(self.text, self.from, self.count, max)
    }

    fn vertical(&self, down: bool, want_col: &mut Option<usize>) -> Option<Motion> {
        let text = self.text;
        let starts = line_starts(text);
        let line = line_index(&starts, self.from);
        let target = if down {
            (line + self.count).min(starts.len() - 1)
        } else {
            line.saturating_sub(self.count)
        };
        // `dj` on the last line (or `dk` on the first) fails in Vim.
        let stuck = target == line && starts.len() > 1;
        if self.for_op && stuck {
            return None;
        }
        let col = *want_col.get_or_insert_with(|| text[starts[line]..self.from].chars().count());
        let (ls, le) = (starts[target], line_end(text, starts[target]));
        let mut to = advance(text, ls, col, le);
        let past_end = to >= le && le > ls;
        if past_end && !self.for_op {
            to = prev_char(text, le);
        }
        Some(Motion {
            vertical: true,
            ..Motion::linewise(to)
        })
    }

    fn word(&self, word: Word, big: bool) -> Motion {
        let step = match word {
            Word::Next => word_fwd,
            Word::Back => word_back,
            Word::End => word_end,
        };
        let to = (0..self.count).fold(self.from, |p, _| step(self.text, p, big));
        match word {
            Word::End => Motion::inclusive(to),
            Word::Back => Motion::exclusive(to),
            // `dw` on the last word of a line leaves the line break alone.
            Word::Next if self.for_op && self.count == 1 => {
                Motion::exclusive(to.min(line_end(self.text, self.from)))
            }
            Word::Next => Motion::exclusive(to),
        }
    }

    fn line(&self, pos: LinePos) -> Motion {
        match pos {
            LinePos::Start => Motion::exclusive(line_start(self.text, self.from)),
            LinePos::FirstNonBlank => Motion::exclusive(first_nonblank(self.text, self.from)),
            LinePos::End => self.line_end(),
        }
    }

    /// The last character of the line, or of `count - 1` lines further down.
    fn line_end(&self) -> Motion {
        let mut p = self.from;
        for _ in 1..self.count {
            let le = line_end(self.text, p);
            if le < self.text.len() {
                p = le + 1;
            }
        }
        let (ls, le) = (line_start(self.text, p), line_end(self.text, p));
        Motion::inclusive(if le > ls {
            prev_char(self.text, le)
        } else {
            ls
        })
    }

    fn file(&self, end: bool) -> Motion {
        let starts = line_starts(self.text);
        let last = starts.len() - 1;
        let line = match (self.explicit, end) {
            (true, _) => (self.count - 1).min(last),
            (false, true) => last,
            (false, false) => 0,
        };
        Motion::linewise(first_nonblank(self.text, starts[line]))
    }

    fn paragraph(&self, forward: bool) -> Motion {
        let starts = line_starts(self.text);
        let mut line = line_index(&starts, self.from);
        for _ in 0..self.count {
            line = if forward {
                self.next_paragraph(&starts, line)
            } else {
                self.prev_paragraph(&starts, line)
            };
        }
        Motion::exclusive(starts.get(line).copied().unwrap_or(self.text.len()))
    }

    fn next_paragraph(&self, starts: &[usize], mut line: usize) -> usize {
        while line < starts.len() && self.is_blank(starts[line]) {
            line += 1;
        }
        while line < starts.len() && !self.is_blank(starts[line]) {
            line += 1;
        }
        line
    }

    fn prev_paragraph(&self, starts: &[usize], mut line: usize) -> usize {
        while line > 0 && self.is_blank(starts[line]) {
            line -= 1;
        }
        while line > 0 && !self.is_blank(starts[line]) {
            line -= 1;
        }
        line
    }

    fn is_blank(&self, line_start: usize) -> bool {
        self.text[line_start..line_end(self.text, line_start)]
            .trim()
            .is_empty()
    }

    fn repeat_find(&self, last: Option<Find>, reverse: bool) -> Option<Motion> {
        let last = last?;
        let find = Find {
            forward: last.forward != reverse,
            ..last
        };
        self.find(find, true)
    }

    fn find(&self, find: Find, repeat: bool) -> Option<Motion> {
        let mut pos = self.from;
        for n in 0..self.count {
            // When repeating a till-motion, skip the character we are next to.
            let skip_adjacent = repeat && find.till && n == 0;
            pos = if find.forward {
                self.find_after(pos, find.ch, skip_adjacent)
            } else {
                self.find_before(pos, find.ch, skip_adjacent)
            }?;
        }
        Some(match (find.forward, find.till) {
            (true, true) => Motion::inclusive(prev_char(self.text, pos)),
            (true, false) => Motion::inclusive(pos),
            (false, true) => Motion::exclusive(next_char(self.text, pos)),
            (false, false) => Motion::exclusive(pos),
        })
    }

    fn find_after(&self, pos: usize, ch: char, skip_adjacent: bool) -> Option<usize> {
        let start = next_char(self.text, pos);
        // `None` when the cursor is on the line break of an empty line.
        let rest = self.text.get(start..line_end(self.text, self.from))?;
        let skip = skip_adjacent && rest.starts_with(ch);
        let (i, _) = rest.match_indices(ch).nth(usize::from(skip))?;
        Some(start + i)
    }

    fn find_before(&self, pos: usize, ch: char, skip_adjacent: bool) -> Option<usize> {
        let ls = line_start(self.text, self.from);
        let before = &self.text[ls..pos];
        let skip = skip_adjacent && before.ends_with(ch);
        let (i, _) = before.rmatch_indices(ch).nth(usize::from(skip))?;
        Some(ls + i)
    }
}
