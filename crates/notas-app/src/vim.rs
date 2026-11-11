//! A small Vim engine for the note editor.
//!
//! Pure logic: [`Vim::handle`] takes a key plus the current text and selection
//! and returns an [`Effect`] describing the single edit to make and the
//! selection to show afterwards. The editor integration lives elsewhere.
//!
//! In Normal mode the cursor is drawn as a one-character selection (a "block"),
//! so `selection.start` is the Vim cursor. Offsets are byte offsets into the
//! text, always on character boundaries.
//!
//! Supported: modes Normal/Insert/Visual/Visual-line; motions `h j k l w b e W
//! B E 0 ^ $ gg G { } f F t T ; ,`; operators `d c y` with motions, counts and
//! the text objects `iw aw i" a" i( a( i[ a[ i{ a{`; `dd cc yy`; and `/ ? n N` search, `x X D C
//! s S Y p P J r ~ u Ctrl-R i a I A o O`.

use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Char(char),
    Esc,
    Enter,
    Backspace,
    Left,
    Right,
    Up,
    Down,
    CtrlR,
}

/// What the editor should do after a key.
#[derive(Default, Debug)]
pub struct Effect {
    /// The key was consumed; do not let the editor see it.
    pub handled: bool,
    /// Replace `range` with the string.
    pub edit: Option<(Range<usize>, String)>,
    /// Selection to set after the edit (offsets in the edited text).
    pub select: Option<Range<usize>>,
    pub undo: bool,
    pub redo: bool,
    /// Text to copy to the system clipboard.
    pub clipboard: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Delete,
    Change,
    Yank,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mot {
    Left,
    Right,
    Down,
    Up,
    WordFwd(bool),
    WordBack(bool),
    WordEnd(bool),
    LineStart,
    FirstNonBlank,
    LineEnd,
    FileEnd,
    FileStart,
    ParaFwd,
    ParaBack,
    Find { ch: char, forward: bool, till: bool },
    RepeatFind { reverse: bool },
}

struct Motion {
    to: usize,
    linewise: bool,
    inclusive: bool,
    vertical: bool,
}

#[derive(Default, Clone)]
struct Register {
    text: String,
    linewise: bool,
}

pub struct Vim {
    mode: Mode,
    count: Option<usize>,
    op: Option<Op>,
    op_count: Option<usize>,
    prefix: Option<char>,
    register: Register,
    anchor: usize,
    head: usize,
    want_col: Option<usize>,
    last_find: Option<(char, bool, bool)>,
    /// The `/` or `?` command line being typed: (forward, query).
    search: Option<(bool, String)>,
    /// Last executed search, repeated by `n` / `N`: (forward, query).
    last_search: Option<(bool, String)>,
    /// The selection we last asked the editor to show; a different one means
    /// the user moved the cursor with the mouse.
    shown: Option<Range<usize>>,
}

impl Default for Vim {
    fn default() -> Self {
        Self::new()
    }
}

impl Vim {
    pub fn new() -> Self {
        Self {
            mode: Mode::Normal,
            count: None,
            op: None,
            op_count: None,
            prefix: None,
            register: Register::default(),
            anchor: 0,
            head: 0,
            want_col: None,
            last_find: None,
            search: None,
            last_search: None,
            shown: None,
        }
    }

    #[cfg(test)]
    pub fn mode(&self) -> Mode {
        self.mode
    }

    /// Back to Normal mode with nothing pending.
    pub fn reset(&mut self) {
        self.mode = Mode::Normal;
        self.clear_pending();
        self.search = None;
        self.shown = None;
    }

    /// Status-bar text, e.g. `-- NORMAL --` or `-- VISUAL --  2d`.
    pub fn label(&self) -> String {
        if let Some((forward, query)) = &self.search {
            return format!("{}{query}", if *forward { '/' } else { '?' });
        }
        let mode = match self.mode {
            Mode::Normal => "-- NORMAL --",
            Mode::Insert => "-- INSERT --",
            Mode::Visual => "-- VISUAL --",
            Mode::VisualLine => "-- VISUAL LINE --",
        };
        let mut pending = String::new();
        if let Some(c) = self.count {
            pending.push_str(&c.to_string());
        }
        match self.op {
            Some(Op::Delete) => pending.push('d'),
            Some(Op::Change) => pending.push('c'),
            Some(Op::Yank) => pending.push('y'),
            None => {}
        }
        if let Some(c) = self.op_count {
            pending.push_str(&c.to_string());
        }
        if let Some(p) = self.prefix {
            pending.push(p);
        }
        if pending.is_empty() {
            mode.to_string()
        } else {
            format!("{mode}  {pending}")
        }
    }

    pub fn handle(&mut self, key: Key, text: &str, sel: Range<usize>) -> Effect {
        self.sync(text, &sel);
        let effect = match self.mode {
            Mode::Insert => self.insert_key(key, text),
            Mode::Normal => self.normal_key(key, text),
            Mode::Visual | Mode::VisualLine => self.visual_key(key, text),
        };
        if let Some(select) = &effect.select {
            self.shown = Some(select.clone());
        }
        effect
    }

    // ---- state helpers ---------------------------------------------------

    /// Adopts a selection the user changed (mouse, arrow keys in Insert mode).
    fn sync(&mut self, text: &str, sel: &Range<usize>) {
        if self.shown.as_ref() == Some(sel) {
            return;
        }
        let end = sel.end.min(text.len());
        let start = sel.start.min(text.len());
        match self.mode {
            Mode::Insert => self.head = end,
            Mode::Normal => self.head = clamp_normal(text, start),
            Mode::Visual | Mode::VisualLine => {
                self.anchor = start;
                self.head = if end > start {
                    prev_char(text, end)
                } else {
                    start
                };
            }
        }
        self.want_col = None;
    }

    fn clear_pending(&mut self) {
        self.count = None;
        self.op = None;
        self.op_count = None;
        self.prefix = None;
    }

    fn explicit_count(&self) -> bool {
        self.count.is_some() || self.op_count.is_some()
    }

    fn total_count(&self) -> usize {
        self.count.unwrap_or(1).max(1) * self.op_count.unwrap_or(1).max(1)
    }

    /// Selection that draws the Normal-mode block cursor at `head`.
    fn block(&self, text: &str) -> Range<usize> {
        block_at(text, self.head)
    }

    fn show(&mut self, text: &str) -> Effect {
        let select = match self.mode {
            Mode::Insert => self.head..self.head,
            Mode::Normal => self.block(text),
            Mode::Visual => {
                let (lo, hi) = (self.anchor.min(self.head), self.anchor.max(self.head));
                lo..next_char(text, hi)
            }
            Mode::VisualLine => {
                let (lo, hi) = (self.anchor.min(self.head), self.anchor.max(self.head));
                line_start(text, lo)..line_end(text, hi)
            }
        };
        Effect {
            handled: true,
            select: Some(select),
            ..Default::default()
        }
    }

    /// An edit plus the cursor to leave behind, handled for either mode.
    fn edit_effect(
        &mut self,
        text: &str,
        range: Range<usize>,
        replacement: String,
        cursor: usize,
        mode: Mode,
    ) -> Effect {
        let mut new_text = String::with_capacity(text.len() + replacement.len());
        new_text.push_str(&text[..range.start]);
        new_text.push_str(&replacement);
        new_text.push_str(&text[range.end..]);
        self.mode = mode;
        let select = if mode == Mode::Insert {
            let c = cursor.min(new_text.len());
            self.head = c;
            c..c
        } else {
            self.head = clamp_normal(&new_text, cursor.min(new_text.len()));
            block_at(&new_text, self.head)
        };
        Effect {
            handled: true,
            edit: Some((range, replacement)),
            select: Some(select),
            ..Default::default()
        }
    }

    // ---- insert mode -----------------------------------------------------

    fn insert_key(&mut self, key: Key, text: &str) -> Effect {
        if key != Key::Esc {
            return Effect::default();
        }
        self.mode = Mode::Normal;
        let at = self.head.min(text.len());
        self.head = if at > line_start(text, at) {
            prev_char(text, at)
        } else {
            at
        };
        self.want_col = None;
        self.clear_pending();
        self.show(text)
    }

    // ---- normal mode -----------------------------------------------------

    fn search_key(&mut self, key: Key, text: &str) -> Effect {
        let Some((forward, mut query)) = self.search.take() else {
            return Effect::default();
        };
        match key {
            Key::Esc => return self.show(text),
            Key::Enter => {
                if !query.is_empty() {
                    self.last_search = Some((forward, query));
                }
                return self.repeat_search(false, text);
            }
            Key::Backspace => {
                if query.pop().is_none() {
                    return self.show(text);
                }
            }
            Key::Char(c) => query.push(c),
            _ => {}
        }
        self.search = Some((forward, query));
        Effect {
            handled: true,
            ..Default::default()
        }
    }

    /// Jumps to the next match of the last search (`reverse` flips direction).
    fn repeat_search(&mut self, reverse: bool, text: &str) -> Effect {
        let Some((forward, query)) = self.last_search.clone() else {
            return self.show(text);
        };
        let forward = forward != reverse;
        // Smartcase: ignore case unless the query has an uppercase letter.
        let fold = !query.chars().any(|c| c.is_uppercase());
        let (hay, needle) = if fold {
            (text.to_ascii_lowercase(), query.to_ascii_lowercase())
        } else {
            (text.to_string(), query)
        };
        let starts: Vec<usize> = hay.match_indices(&needle).map(|(i, _)| i).collect();
        let found = if forward {
            starts.iter().find(|&&i| i > self.head).or(starts.first())
        } else {
            starts
                .iter()
                .rev()
                .find(|&&i| i < self.head)
                .or(starts.last())
        };
        if let Some(&at) = found {
            self.head = at;
            self.want_col = None;
        }
        self.show(text)
    }

    fn normal_key(&mut self, key: Key, text: &str) -> Effect {
        if self.search.is_some() {
            return self.search_key(key, text);
        }
        let c = match key {
            Key::Char(c) => c,
            Key::Esc => {
                self.clear_pending();
                return self.show(text);
            }
            Key::Enter | Key::Down => 'j',
            Key::Up => 'k',
            Key::Left | Key::Backspace => 'h',
            Key::Right => 'l',
            Key::CtrlR => {
                self.clear_pending();
                return Effect {
                    handled: true,
                    redo: true,
                    ..Default::default()
                };
            }
        };

        if let Some(prefix) = self.prefix.take() {
            return self.prefixed(prefix, c, text);
        }

        if matches!(c, '/' | '?') && key == Key::Char(c) {
            self.clear_pending();
            self.search = Some((c == '/', String::new()));
            return Effect {
                handled: true,
                ..Default::default()
            };
        }
        if matches!(c, 'n' | 'N') && self.op.is_none() {
            self.clear_pending();
            return self.repeat_search(c == 'N', text);
        }

        if c.is_ascii_digit() && (c != '0' || self.pending_count().is_some()) {
            let digit = c as usize - '0' as usize;
            let slot = if self.op.is_some() {
                &mut self.op_count
            } else {
                &mut self.count
            };
            *slot = Some(slot.unwrap_or(0).saturating_mul(10).saturating_add(digit));
            return self.show(text);
        }

        match c {
            'd' | 'c' | 'y' => {
                let op = match c {
                    'd' => Op::Delete,
                    'c' => Op::Change,
                    _ => Op::Yank,
                };
                match self.op {
                    None => {
                        self.op = Some(op);
                        self.show(text)
                    }
                    Some(current) if current == op => self.line_op(op, text),
                    Some(_) => {
                        self.clear_pending();
                        self.show(text)
                    }
                }
            }
            'g' | 'f' | 'F' | 't' | 'T' | 'r' | 'z' => {
                self.prefix = Some(c);
                self.show(text)
            }
            'i' | 'a' if self.op.is_some() => {
                self.prefix = Some(c);
                self.show(text)
            }
            'h' => self.motion_cmd(Mot::Left, text),
            'l' | ' ' => self.motion_cmd(Mot::Right, text),
            'j' => self.motion_cmd(Mot::Down, text),
            'k' => self.motion_cmd(Mot::Up, text),
            'w' => self.motion_cmd(Mot::WordFwd(false), text),
            'W' => self.motion_cmd(Mot::WordFwd(true), text),
            'b' => self.motion_cmd(Mot::WordBack(false), text),
            'B' => self.motion_cmd(Mot::WordBack(true), text),
            'e' => self.motion_cmd(Mot::WordEnd(false), text),
            'E' => self.motion_cmd(Mot::WordEnd(true), text),
            '0' => self.motion_cmd(Mot::LineStart, text),
            '^' => self.motion_cmd(Mot::FirstNonBlank, text),
            '$' => self.motion_cmd(Mot::LineEnd, text),
            'G' => self.motion_cmd(Mot::FileEnd, text),
            '{' => self.motion_cmd(Mot::ParaBack, text),
            '}' => self.motion_cmd(Mot::ParaFwd, text),
            ';' => self.motion_cmd(Mot::RepeatFind { reverse: false }, text),
            ',' => self.motion_cmd(Mot::RepeatFind { reverse: true }, text),
            _ if self.op.is_some() => {
                // Not a motion: cancel the pending operator.
                self.clear_pending();
                self.show(text)
            }
            'x' => self.shorthand(Op::Delete, Mot::Right, text),
            'X' => self.shorthand(Op::Delete, Mot::Left, text),
            'D' => self.shorthand(Op::Delete, Mot::LineEnd, text),
            'C' => self.shorthand(Op::Change, Mot::LineEnd, text),
            's' => self.shorthand(Op::Change, Mot::Right, text),
            'S' => self.line_op(Op::Change, text),
            'Y' => self.line_op(Op::Yank, text),
            'p' => self.paste(true, text),
            'P' => self.paste(false, text),
            'u' => {
                self.clear_pending();
                Effect {
                    handled: true,
                    undo: true,
                    ..Default::default()
                }
            }
            'J' => self.join(text),
            '~' => self.toggle_case(text),
            'i' => self.enter_insert(self.head, text),
            'a' => {
                let at = if self.head < line_end(text, self.head) {
                    next_char(text, self.head)
                } else {
                    self.head
                };
                self.enter_insert(at, text)
            }
            'I' => self.enter_insert(first_nonblank(text, self.head), text),
            'A' => self.enter_insert(line_end(text, self.head), text),
            'o' => self.open_line(true, text),
            'O' => self.open_line(false, text),
            'v' => {
                self.mode = Mode::Visual;
                self.anchor = self.head;
                self.clear_pending();
                self.show(text)
            }
            'V' => {
                self.mode = Mode::VisualLine;
                self.anchor = self.head;
                self.clear_pending();
                self.show(text)
            }
            _ => {
                // Unsupported command (`.`, `:`, `/`, `q`…): swallow it so it
                // is not typed into the note.
                self.clear_pending();
                self.show(text)
            }
        }
    }

    fn pending_count(&self) -> Option<usize> {
        if self.op.is_some() {
            self.op_count
        } else {
            self.count
        }
    }

    fn enter_insert(&mut self, at: usize, text: &str) -> Effect {
        self.clear_pending();
        self.mode = Mode::Insert;
        self.head = at.min(text.len());
        self.show(text)
    }

    /// Handles the second key of `g`, `f`/`F`/`t`/`T`, `r`, `i`/`a` and `z`.
    fn prefixed(&mut self, prefix: char, c: char, text: &str) -> Effect {
        match prefix {
            'g' if c == 'g' => self.motion_cmd(Mot::FileStart, text),
            'f' | 'F' | 't' | 'T' => {
                let (forward, till) = match prefix {
                    'f' => (true, false),
                    'F' => (false, false),
                    't' => (true, true),
                    _ => (false, true),
                };
                self.last_find = Some((c, forward, till));
                self.motion_cmd(
                    Mot::Find {
                        ch: c,
                        forward,
                        till,
                    },
                    text,
                )
            }
            'r' => self.replace_chars(c, text),
            'i' | 'a' => self.text_object(prefix == 'a', c, text),
            _ => {
                self.clear_pending();
                self.show(text)
            }
        }
    }

    // ---- motions ---------------------------------------------------------

    fn motion_cmd(&mut self, mut mot: Mot, text: &str) -> Effect {
        let count = self.total_count();
        let explicit = self.explicit_count();
        let from = self.head;
        let op = self.op;

        // `cw` on a word changes up to the end of the word, like `ce`.
        if op == Some(Op::Change)
            && let Mot::WordFwd(big) = mot
            && text[from..]
                .chars()
                .next()
                .is_some_and(|c| !c.is_whitespace())
        {
            let motion = self.change_word(text, from, count, big);
            return self.apply_motion(op, motion, from, text);
        }

        let motion = self.compute(mot, count, explicit, text, from, op.is_some());
        if let Mot::Find { .. } | Mot::RepeatFind { .. } = mot {
            mot = Mot::Right;
        }
        let _ = mot;
        self.apply_motion(op, motion, from, text)
    }

    fn apply_motion(
        &mut self,
        op: Option<Op>,
        motion: Option<Motion>,
        from: usize,
        text: &str,
    ) -> Effect {
        let Some(m) = motion else {
            self.clear_pending();
            return self.show(text);
        };
        match op {
            None => {
                self.head = if self.mode == Mode::Normal {
                    clamp_normal(text, m.to)
                } else {
                    m.to.min(text.len())
                };
                if !m.vertical {
                    self.want_col = None;
                }
                self.clear_pending();
                self.show(text)
            }
            Some(op) => {
                let (start, end, linewise) = if m.linewise {
                    let (s, e) = line_range(text, from.min(m.to), from.max(m.to));
                    (s, e, true)
                } else {
                    let (a, b) = (from.min(m.to), from.max(m.to));
                    (a, if m.inclusive { next_char(text, b) } else { b }, false)
                };
                self.clear_pending();
                self.apply_op(op, start, end, linewise, from, text)
            }
        }
    }

    fn change_word(&mut self, text: &str, from: usize, count: usize, big: bool) -> Option<Motion> {
        // End of the current word without advancing when already inside one.
        let class = |c: char| char_class(c, big);
        let mut to = from;
        let here = class(text[from..].chars().next()?);
        while to < text.len() {
            let next = next_char(text, to);
            match text[next..].chars().next() {
                Some(c) if class(c) == here && c != '\n' => to = next,
                _ => break,
            }
        }
        for _ in 1..count {
            to = word_end(text, to, big);
        }
        Some(Motion {
            to,
            linewise: false,
            inclusive: true,
            vertical: false,
        })
    }

    fn compute(
        &mut self,
        mot: Mot,
        count: usize,
        explicit: bool,
        text: &str,
        from: usize,
        for_op: bool,
    ) -> Option<Motion> {
        let simple = |to, inclusive| {
            Some(Motion {
                to,
                linewise: false,
                inclusive,
                vertical: false,
            })
        };
        match mot {
            Mot::Left => {
                let ls = line_start(text, from);
                let mut p = from;
                for _ in 0..count {
                    if p > ls {
                        p = prev_char(text, p);
                    }
                }
                if p == from { None } else { simple(p, false) }
            }
            Mot::Right => {
                let le = line_end(text, from);
                let max = if for_op || le == line_start(text, from) {
                    le
                } else {
                    prev_char(text, le)
                };
                let mut p = from;
                for _ in 0..count {
                    if p < max {
                        p = next_char(text, p);
                    }
                }
                if for_op && p == from && from < le {
                    p = next_char(text, from);
                }
                if p == from {
                    None
                } else {
                    simple(p.min(max.max(from)), false)
                }
            }
            Mot::Down | Mot::Up => {
                let starts = line_starts(text);
                let line = line_index(&starts, from);
                let target = if mot == Mot::Down {
                    (line + count).min(starts.len() - 1)
                } else {
                    line.saturating_sub(count)
                };
                if target == line && (for_op || starts.len() == 1) && count > 0 && line == target {
                    if for_op && starts.len() > 1 {
                        // `dj` on the last line (or `dk` on the first) fails in Vim.
                        return None;
                    }
                }
                let col = self
                    .want_col
                    .unwrap_or_else(|| text[starts[line]..from].chars().count());
                self.want_col = Some(col);
                let ls = starts[target];
                let le = line_end(text, ls);
                let mut p = ls;
                for _ in 0..col {
                    if p < le {
                        p = next_char(text, p);
                    }
                }
                if !for_op && p >= le && le > ls {
                    p = prev_char(text, le);
                }
                Some(Motion {
                    to: p,
                    linewise: true,
                    inclusive: false,
                    vertical: true,
                })
            }
            Mot::WordFwd(big) => {
                let mut p = from;
                for _ in 0..count {
                    p = word_fwd(text, p, big);
                }
                if for_op && p > line_end(text, from) && count == 1 {
                    p = line_end(text, from);
                }
                simple(p, false)
            }
            Mot::WordBack(big) => {
                let mut p = from;
                for _ in 0..count {
                    p = word_back(text, p, big);
                }
                simple(p, false)
            }
            Mot::WordEnd(big) => {
                let mut p = from;
                for _ in 0..count {
                    p = word_end(text, p, big);
                }
                simple(p, true)
            }
            Mot::LineStart => simple(line_start(text, from), false),
            Mot::FirstNonBlank => simple(first_nonblank(text, from), false),
            Mot::LineEnd => {
                let mut p = from;
                for _ in 1..count {
                    let le = line_end(text, p);
                    if le < text.len() {
                        p = le + 1;
                    }
                }
                let ls = line_start(text, p);
                let le = line_end(text, p);
                simple(if le > ls { prev_char(text, le) } else { ls }, true)
            }
            Mot::FileEnd | Mot::FileStart => {
                let starts = line_starts(text);
                let line = match (mot, explicit) {
                    (_, true) => (count - 1).min(starts.len() - 1),
                    (Mot::FileEnd, false) => starts.len() - 1,
                    _ => 0,
                };
                Some(Motion {
                    to: first_nonblank(text, starts[line]),
                    linewise: true,
                    inclusive: false,
                    vertical: false,
                })
            }
            Mot::ParaFwd | Mot::ParaBack => {
                let starts = line_starts(text);
                let mut line = line_index(&starts, from);
                for _ in 0..count {
                    let blank =
                        |i: usize| text[starts[i]..line_end(text, starts[i])].trim().is_empty();
                    if mot == Mot::ParaFwd {
                        while line < starts.len() && blank(line) {
                            line += 1;
                        }
                        while line < starts.len() && !blank(line) {
                            line += 1;
                        }
                    } else {
                        while line > 0 && blank(line) {
                            line -= 1;
                        }
                        while line > 0 && !blank(line) {
                            line -= 1;
                        }
                    }
                }
                simple(
                    if line < starts.len() {
                        starts[line]
                    } else {
                        text.len()
                    },
                    false,
                )
            }
            Mot::Find { ch, forward, till } => {
                self.find(text, from, ch, forward, till, count, false)
            }
            Mot::RepeatFind { reverse } => {
                let (ch, forward, till) = self.last_find?;
                self.find(text, from, ch, forward != reverse, till, count, true)
            }
        }
    }

    fn find(
        &self,
        text: &str,
        from: usize,
        ch: char,
        forward: bool,
        till: bool,
        count: usize,
        repeat: bool,
    ) -> Option<Motion> {
        let ls = line_start(text, from);
        let le = line_end(text, from);
        let mut pos = from;
        for n in 0..count {
            // When repeating a till-motion, skip the character we are next to.
            let skip = usize::from(till && n == 0 && repeat);
            let found = if forward {
                let start = next_char(text, pos);
                text[start..le]
                    .char_indices()
                    .filter(|&(_, c)| c == ch)
                    .map(|(i, _)| start + i)
                    .nth(
                        if skip == 1
                            && next_char(text, pos) < le
                            && text[next_char(text, pos)..].starts_with(ch)
                        {
                            1
                        } else {
                            0
                        },
                    )
            } else {
                text[ls..pos]
                    .char_indices()
                    .rev()
                    .filter(|&(_, c)| c == ch)
                    .map(|(i, _)| ls + i)
                    .nth(if skip == 1 && pos > ls && text[..pos].ends_with(ch) {
                        1
                    } else {
                        0
                    })
            }?;
            pos = found;
        }
        let to = match (till, forward) {
            (true, true) => prev_char(text, pos),
            (true, false) => next_char(text, pos),
            _ => pos,
        };
        Some(Motion {
            to,
            linewise: false,
            inclusive: forward,
            vertical: false,
        })
    }

    // ---- operators -------------------------------------------------------

    /// `dd`, `cc`, `yy` (and `S`, `Y`) over `count` lines.
    fn line_op(&mut self, op: Op, text: &str) -> Effect {
        let count = self.total_count();
        let from = self.head;
        let starts = line_starts(text);
        let line = line_index(&starts, from);
        let last = (line + count - 1).min(starts.len() - 1);
        let (s, e) = line_range(text, from, starts[last]);
        self.clear_pending();
        self.apply_op(op, s, e, true, from, text)
    }

    fn shorthand(&mut self, op: Op, mot: Mot, text: &str) -> Effect {
        self.op = Some(op);
        // `x` must not need a trailing char on an empty line.
        if text.is_empty()
            || (mot == Mot::Right && line_end(text, self.head) == line_start(text, self.head))
        {
            self.clear_pending();
            return self.show(text);
        }
        self.motion_cmd(mot, text)
    }

    /// Applies `op` to `start..end`. For linewise ranges `end` includes the
    /// trailing newline when there is one.
    fn apply_op(
        &mut self,
        op: Op,
        start: usize,
        end: usize,
        linewise: bool,
        from: usize,
        text: &str,
    ) -> Effect {
        let mut yanked = text[start..end].to_string();
        if linewise && !yanked.ends_with('\n') {
            yanked.push('\n');
        }
        self.register = Register {
            text: yanked.clone(),
            linewise,
        };
        match op {
            Op::Yank => {
                self.head = clamp_normal(text, if linewise { from } else { start });
                let mut effect = self.show(text);
                effect.clipboard = Some(yanked);
                effect
            }
            Op::Delete => {
                let (mut s, e) = (start, end);
                if linewise && e == text.len() && s > 0 && !text[s..e].ends_with('\n') {
                    s -= 1; // drop the newline before the last line too
                }
                let cursor = if linewise {
                    // First non-blank of the line that moves into place.
                    let mut preview = String::new();
                    preview.push_str(&text[..s]);
                    preview.push_str(&text[e..]);
                    let at = s.min(preview.len());
                    let ls = line_start(&preview, at);
                    first_nonblank(&preview, ls)
                } else {
                    s
                };
                let mut effect = self.edit_effect(text, s..e, String::new(), cursor, Mode::Normal);
                effect.clipboard = Some(yanked);
                effect
            }
            Op::Change => {
                let (s, e) = if linewise {
                    (
                        start,
                        end.saturating_sub(usize::from(text[..end].ends_with('\n'))),
                    )
                } else {
                    (start, end)
                };
                let mut effect = self.edit_effect(text, s..e, String::new(), s, Mode::Insert);
                effect.clipboard = Some(yanked);
                effect
            }
        }
    }

    fn text_object(&mut self, around: bool, c: char, text: &str) -> Effect {
        let Some(op) = self.op else {
            self.clear_pending();
            return self.show(text);
        };
        let range = match c {
            'w' => object_word(text, self.head, around, false),
            'W' => object_word(text, self.head, around, true),
            '(' | ')' | 'b' => object_pair(text, self.head, '(', ')', around),
            '[' | ']' => object_pair(text, self.head, '[', ']', around),
            '{' | '}' | 'B' => object_pair(text, self.head, '{', '}', around),
            '<' | '>' => object_pair(text, self.head, '<', '>', around),
            '"' | '\'' | '`' => object_quote(text, self.head, c, around),
            _ => None,
        };
        let from = self.head;
        self.clear_pending();
        match range {
            Some(r) if r.start <= r.end => self.apply_op(op, r.start, r.end, false, from, text),
            _ => self.show(text),
        }
    }

    // ---- other commands --------------------------------------------------

    fn paste(&mut self, after: bool, text: &str) -> Effect {
        let count = self.total_count();
        let reg = self.register.clone();
        self.clear_pending();
        if reg.text.is_empty() {
            return self.show(text);
        }
        let rep = reg.text.repeat(count);
        if reg.linewise {
            if after {
                let le = line_end(text, self.head);
                if le < text.len() {
                    let pos = le + 1;
                    let cursor = first_nonblank(&format!("{}{}", &text[..pos], rep), pos);
                    self.edit_effect(text, pos..pos, rep, cursor, Mode::Normal)
                } else {
                    let ins = format!("\n{}", rep.trim_end_matches('\n'));
                    let pos = text.len();
                    let cursor = first_nonblank(&format!("{text}{ins}"), pos + 1);
                    self.edit_effect(text, pos..pos, ins, cursor, Mode::Normal)
                }
            } else {
                let pos = line_start(text, self.head);
                let cursor = first_nonblank(&format!("{}{}", &text[..pos], rep), pos);
                self.edit_effect(text, pos..pos, rep, cursor, Mode::Normal)
            }
        } else {
            let pos = if after && self.head < line_end(text, self.head) {
                next_char(text, self.head)
            } else {
                self.head
            };
            let end = pos + rep.len();
            let cursor = prev_char(&format!("{}{}", &text[..pos], rep), end);
            self.edit_effect(text, pos..pos, rep, cursor, Mode::Normal)
        }
    }

    fn open_line(&mut self, below: bool, text: &str) -> Effect {
        self.clear_pending();
        let ls = line_start(text, self.head);
        let le = line_end(text, self.head);
        let indent: String = text[ls..le]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        if below {
            let ins = format!("\n{indent}");
            let cursor = le + ins.len();
            self.edit_effect(text, le..le, ins, cursor, Mode::Insert)
        } else {
            let ins = format!("{indent}\n");
            let cursor = ls + indent.len();
            self.edit_effect(text, ls..ls, ins, cursor, Mode::Insert)
        }
    }

    fn replace_chars(&mut self, c: char, text: &str) -> Effect {
        let count = self.total_count();
        self.clear_pending();
        let le = line_end(text, self.head);
        let mut end = self.head;
        for _ in 0..count {
            if end >= le {
                return self.show(text);
            }
            end = next_char(text, end);
        }
        let rep: String = std::iter::repeat_n(c, count).collect();
        let cursor = self.head + rep.len() - c.len_utf8();
        self.edit_effect(text, self.head..end, rep, cursor, Mode::Normal)
    }

    fn toggle_case(&mut self, text: &str) -> Effect {
        let count = self.total_count();
        self.clear_pending();
        let le = line_end(text, self.head);
        let mut end = self.head;
        for _ in 0..count {
            if end < le {
                end = next_char(text, end);
            }
        }
        if end == self.head {
            return self.show(text);
        }
        let rep: String = text[self.head..end]
            .chars()
            .flat_map(|c| {
                if c.is_uppercase() {
                    c.to_lowercase().collect::<Vec<_>>()
                } else {
                    c.to_uppercase().collect::<Vec<_>>()
                }
            })
            .collect();
        let cursor = if end < le || end == le {
            end
        } else {
            self.head
        };
        self.edit_effect(text, self.head..end, rep, cursor, Mode::Normal)
    }

    fn join(&mut self, text: &str) -> Effect {
        let joins = self.total_count().max(2) - 1;
        self.clear_pending();
        let first_end = line_end(text, self.head);
        if first_end >= text.len() {
            return self.show(text);
        }
        let mut end = first_end;
        let mut replacement = String::new();
        let mut cursor = first_end;
        for n in 0..joins {
            if end >= text.len() {
                break;
            }
            let next_ls = end + 1;
            let next_le = line_end(text, next_ls);
            let body = text[next_ls..next_le].trim_start();
            let before_empty = text[line_start(text, end)..end].trim().is_empty() && n == 0;
            if !body.is_empty() && !before_empty && !body.starts_with(')') {
                if n == 0 {
                    cursor = first_end;
                }
                replacement.push(' ');
            }
            replacement.push_str(body);
            end = next_le;
        }
        self.edit_effect(text, first_end..end, replacement, cursor, Mode::Normal)
    }

    // ---- visual mode -----------------------------------------------------

    fn visual_key(&mut self, key: Key, text: &str) -> Effect {
        let c = match key {
            Key::Char(c) => c,
            Key::Esc => return self.leave_visual(text),
            Key::Enter | Key::Down => 'j',
            Key::Up => 'k',
            Key::Left | Key::Backspace => 'h',
            Key::Right => 'l',
            Key::CtrlR => {
                return Effect {
                    handled: true,
                    redo: true,
                    ..Default::default()
                };
            }
        };

        if let Some(prefix) = self.prefix.take() {
            return match prefix {
                'g' if c == 'g' => self.motion_cmd(Mot::FileStart, text),
                'f' | 'F' | 't' | 'T' => {
                    let (forward, till) = match prefix {
                        'f' => (true, false),
                        'F' => (false, false),
                        't' => (true, true),
                        _ => (false, true),
                    };
                    self.last_find = Some((c, forward, till));
                    self.motion_cmd(
                        Mot::Find {
                            ch: c,
                            forward,
                            till,
                        },
                        text,
                    )
                }
                _ => self.show(text),
            };
        }

        if c.is_ascii_digit() && (c != '0' || self.count.is_some()) {
            let digit = c as usize - '0' as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            return self.show(text);
        }

        let linewise = self.mode == Mode::VisualLine;
        let (lo, hi) = (self.anchor.min(self.head), self.anchor.max(self.head));
        let selection = if linewise {
            let (s, e) = line_range(text, lo, hi);
            (s, e)
        } else {
            (lo, next_char(text, hi))
        };

        match c {
            'v' if !linewise => self.leave_visual(text),
            'V' if linewise => self.leave_visual(text),
            'v' => {
                self.mode = Mode::Visual;
                self.show(text)
            }
            'V' => {
                self.mode = Mode::VisualLine;
                self.show(text)
            }
            'o' => {
                std::mem::swap(&mut self.anchor, &mut self.head);
                self.show(text)
            }
            'd' | 'x' | 'X' | 'D' => {
                let linewise = linewise || c == 'D' || c == 'X';
                let range = if linewise {
                    line_range(text, lo, hi)
                } else {
                    selection
                };
                self.mode = Mode::Normal;
                self.clear_pending();
                self.apply_op(Op::Delete, range.0, range.1, linewise, lo, text)
            }
            'y' | 'Y' => {
                let linewise = linewise || c == 'Y';
                let range = if linewise {
                    line_range(text, lo, hi)
                } else {
                    selection
                };
                self.mode = Mode::Normal;
                self.clear_pending();
                self.apply_op(Op::Yank, range.0, range.1, linewise, lo, text)
            }
            'c' | 's' | 'C' | 'S' => {
                let linewise = linewise || c == 'C' || c == 'S';
                let range = if linewise {
                    line_range(text, lo, hi)
                } else {
                    selection
                };
                self.mode = Mode::Normal;
                self.clear_pending();
                self.apply_op(Op::Change, range.0, range.1, linewise, lo, text)
            }
            'h' => self.motion_cmd(Mot::Left, text),
            'l' | ' ' => self.motion_cmd(Mot::Right, text),
            'j' => self.motion_cmd(Mot::Down, text),
            'k' => self.motion_cmd(Mot::Up, text),
            'w' => self.motion_cmd(Mot::WordFwd(false), text),
            'W' => self.motion_cmd(Mot::WordFwd(true), text),
            'b' => self.motion_cmd(Mot::WordBack(false), text),
            'B' => self.motion_cmd(Mot::WordBack(true), text),
            'e' => self.motion_cmd(Mot::WordEnd(false), text),
            'E' => self.motion_cmd(Mot::WordEnd(true), text),
            '0' => self.motion_cmd(Mot::LineStart, text),
            '^' => self.motion_cmd(Mot::FirstNonBlank, text),
            '$' => self.motion_cmd(Mot::LineEnd, text),
            'G' => self.motion_cmd(Mot::FileEnd, text),
            '{' => self.motion_cmd(Mot::ParaBack, text),
            '}' => self.motion_cmd(Mot::ParaFwd, text),
            ';' => self.motion_cmd(Mot::RepeatFind { reverse: false }, text),
            ',' => self.motion_cmd(Mot::RepeatFind { reverse: true }, text),
            'g' | 'f' | 'F' | 't' | 'T' => {
                self.prefix = Some(c);
                self.show(text)
            }
            _ => self.show(text),
        }
    }

    fn leave_visual(&mut self, text: &str) -> Effect {
        self.mode = Mode::Normal;
        self.clear_pending();
        self.head = clamp_normal(text, self.head);
        self.show(text)
    }
}

// ---- text helpers --------------------------------------------------------

fn next_char(t: &str, p: usize) -> usize {
    t[p..].chars().next().map_or(t.len(), |c| p + c.len_utf8())
}

fn prev_char(t: &str, p: usize) -> usize {
    t[..p].chars().next_back().map_or(0, |c| p - c.len_utf8())
}

fn line_start(t: &str, p: usize) -> usize {
    t[..p].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(t: &str, p: usize) -> usize {
    t[p..].find('\n').map_or(t.len(), |i| p + i)
}

fn first_nonblank(t: &str, p: usize) -> usize {
    let ls = line_start(t, p);
    let le = line_end(t, p);
    let line = &t[ls..le];
    ls + (line.len() - line.trim_start().len())
}

fn line_starts(t: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(t.match_indices('\n').map(|(i, _)| i + 1));
    starts
}

fn line_index(starts: &[usize], p: usize) -> usize {
    starts.partition_point(|&s| s <= p).saturating_sub(1)
}

/// Byte range covering whole lines from the one containing `a` to the one
/// containing `b`, including the final newline when there is one.
fn line_range(t: &str, a: usize, b: usize) -> (usize, usize) {
    let s = line_start(t, a);
    let le = line_end(t, b);
    (s, if le < t.len() { le + 1 } else { le })
}

/// Normal mode keeps the cursor on a character, never past the line end.
fn clamp_normal(t: &str, p: usize) -> usize {
    let p = p.min(t.len());
    if p == t.len() || t[p..].starts_with('\n') {
        let ls = line_start(t, p);
        if p > ls { prev_char(t, p) } else { p }
    } else {
        p
    }
}

fn block_at(t: &str, p: usize) -> Range<usize> {
    let p = p.min(t.len());
    if p < t.len() && !t[p..].starts_with('\n') {
        p..next_char(t, p)
    } else {
        p..p
    }
}

fn char_class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn char_at(t: &str, p: usize) -> Option<char> {
    t[p..].chars().next()
}

fn word_fwd(t: &str, p: usize, big: bool) -> usize {
    let len = t.len();
    let mut i = p;
    let Some(c0) = char_at(t, i) else { return len };
    let class = char_class(c0, big);
    if class != 0 {
        while let Some(c) = char_at(t, i) {
            if char_class(c, big) != class {
                break;
            }
            i = next_char(t, i);
        }
    }
    while let Some(c) = char_at(t, i) {
        if c == '\n' {
            let n = next_char(t, i);
            if char_at(t, n) == Some('\n') {
                return n; // an empty line is a word of its own
            }
            i = n;
        } else if char_class(c, big) == 0 {
            i = next_char(t, i);
        } else {
            break;
        }
    }
    i
}

fn word_back(t: &str, p: usize, big: bool) -> usize {
    if p == 0 {
        return 0;
    }
    let mut i = prev_char(t, p);
    while i > 0 && char_at(t, i).is_some_and(|c| char_class(c, big) == 0) {
        i = prev_char(t, i);
    }
    let class = char_at(t, i).map_or(0, |c| char_class(c, big));
    while i > 0 {
        let prev = prev_char(t, i);
        if char_at(t, prev).is_some_and(|c| char_class(c, big) == class) {
            i = prev;
        } else {
            break;
        }
    }
    i
}

fn word_end(t: &str, p: usize, big: bool) -> usize {
    let len = t.len();
    let mut i = next_char(t, p);
    while let Some(c) = char_at(t, i) {
        if char_class(c, big) == 0 {
            i = next_char(t, i);
        } else {
            break;
        }
    }
    if i >= len {
        return prev_char(t, len.max(1)).min(len);
    }
    let class = char_class(char_at(t, i).unwrap_or(' '), big);
    loop {
        let n = next_char(t, i);
        match char_at(t, n) {
            Some(c) if char_class(c, big) == class => i = n,
            _ => break,
        }
    }
    i
}

fn object_word(t: &str, p: usize, around: bool, big: bool) -> Option<Range<usize>> {
    let c = char_at(t, p).filter(|c| *c != '\n')?;
    let ls = line_start(t, p);
    let le = line_end(t, p);
    let class = char_class(c, big);
    let mut s = p;
    while s > ls && char_at(t, prev_char(t, s)).is_some_and(|c| char_class(c, big) == class) {
        s = prev_char(t, s);
    }
    let mut e = next_char(t, p);
    while e < le && char_at(t, e).is_some_and(|c| char_class(c, big) == class) {
        e = next_char(t, e);
    }
    if around {
        if class != 0 {
            let mut e2 = e;
            while e2 < le && char_at(t, e2).is_some_and(|c| char_class(c, big) == 0) {
                e2 = next_char(t, e2);
            }
            if e2 > e {
                e = e2;
            } else {
                while s > ls && char_at(t, prev_char(t, s)).is_some_and(|c| char_class(c, big) == 0)
                {
                    s = prev_char(t, s);
                }
            }
        } else {
            let next_class = char_at(t, e)
                .filter(|_| e < le)
                .map_or(0, |c| char_class(c, big));
            while e < le && char_at(t, e).is_some_and(|c| char_class(c, big) == next_class) {
                e = next_char(t, e);
            }
        }
    }
    Some(s..e)
}

fn object_pair(t: &str, p: usize, open: char, close: char, around: bool) -> Option<Range<usize>> {
    // Find the opening delimiter at or before `p`, skipping nested pairs.
    let mut depth = 0usize;
    let mut start = None;
    let mut i = if char_at(t, p) == Some(open) {
        next_char(t, p)
    } else {
        p
    };
    if char_at(t, p) == Some(open) {
        start = Some(p);
    } else {
        while i > 0 {
            i = prev_char(t, i);
            match char_at(t, i) {
                Some(c) if c == close && i != p => depth += 1,
                Some(c) if c == open => {
                    if depth == 0 {
                        start = Some(i);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
        }
    }
    let start = start?;
    let mut depth = 0usize;
    let mut j = next_char(t, start);
    while j < t.len() {
        match char_at(t, j) {
            Some(c) if c == open => depth += 1,
            Some(c) if c == close => {
                if depth == 0 {
                    return Some(if around {
                        start..next_char(t, j)
                    } else {
                        next_char(t, start)..j
                    });
                }
                depth -= 1;
            }
            _ => {}
        }
        j = next_char(t, j);
    }
    None
}

fn object_quote(t: &str, p: usize, quote: char, around: bool) -> Option<Range<usize>> {
    let ls = line_start(t, p);
    let le = line_end(t, p);
    let positions: Vec<usize> = t[ls..le]
        .char_indices()
        .filter(|&(_, c)| c == quote)
        .map(|(i, _)| ls + i)
        .collect();
    positions.chunks(2).find_map(|pair| {
        let [a, b] = pair else { return None };
        (*a <= p && p <= *b).then(|| {
            if around {
                *a..next_char(t, *b)
            } else {
                next_char(t, *a)..*b
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies effects to a buffer the way the editor integration does.
    struct Sim {
        vim: Vim,
        text: String,
        sel: Range<usize>,
    }

    impl Sim {
        /// `|` in `s` marks the starting cursor.
        fn new(s: &str) -> Self {
            let cursor = s.find('|').expect("cursor marker");
            let text = s.replacen('|', "", 1);
            let mut vim = Vim::new();
            vim.head = cursor;
            let sel = block_at(&text, cursor);
            vim.shown = Some(sel.clone());
            Sim { vim, text, sel }
        }

        fn keys(&mut self, keys: &str) -> &mut Self {
            for ch in keys.chars() {
                let key = match ch {
                    '\u{1b}' => Key::Esc,
                    '\r' => Key::Enter,
                    c => Key::Char(c),
                };
                self.press(key);
            }
            self
        }

        fn press(&mut self, key: Key) {
            let effect = self.vim.handle(key, &self.text, self.sel.clone());
            if !effect.handled {
                // Typing in Insert mode.
                if let Key::Char(c) = key {
                    let at = self.sel.end;
                    self.text.insert(at, c);
                    let caret = at + c.len_utf8();
                    self.sel = caret..caret;
                }
                return;
            }
            if let Some((range, replacement)) = effect.edit {
                self.text.replace_range(range, &replacement);
            }
            if let Some(select) = effect.select {
                self.sel = select;
            }
        }

        /// The buffer with `|` at the cursor.
        fn view(&self) -> String {
            let mut s = self.text.clone();
            s.insert(self.sel.start.min(self.text.len()), '|');
            s
        }
    }

    fn run(start: &str, keys: &str) -> String {
        Sim::new(start).keys(keys).view()
    }

    #[test]
    fn basic_motions() {
        assert_eq!(run("|hello world", "l"), "h|ello world");
        assert_eq!(run("|hello world", "w"), "hello |world");
        assert_eq!(run("hello |world", "b"), "|hello world");
        assert_eq!(run("|hello world", "e"), "hell|o world");
        assert_eq!(run("|hello world", "$"), "hello worl|d");
        assert_eq!(run("hello wor|ld", "0"), "|hello world");
        assert_eq!(run("  |x y", "^"), "  |x y");
        assert_eq!(run("a|bc\ndef", "j"), "abc\nd|ef");
        assert_eq!(run("|one\ntwo\nthree", "G"), "one\ntwo\n|three");
        assert_eq!(run("one\ntwo\n|three", "gg"), "|one\ntwo\nthree");
        assert_eq!(run("|a b c d", "3w"), "a b c |d");
        // `l` stops on the last character of the line.
        assert_eq!(run("|ab\ncd", "5l"), "a|b\ncd");
    }

    #[test]
    fn find_motions() {
        assert_eq!(run("|a,b,c", "f,"), "a|,b,c");
        assert_eq!(run("|a,b,c", "f,;"), "a,b|,c");
        assert_eq!(run("|a,b,c", "t,"), "|a,b,c");
        assert_eq!(run("|ab,c", "t,"), "a|b,c");
        assert_eq!(run("a,b,|c", "F,"), "a,b|,c");
    }

    #[test]
    fn vertical_motion_keeps_column() {
        assert_eq!(run("long|er\nab\nlonger", "jj"), "longer\nab\nlong|er");
    }

    #[test]
    fn delete_and_change() {
        assert_eq!(run("|hello world", "dw"), "|world");
        assert_eq!(run("hello |world", "dw"), "hello| ");
        assert_eq!(run("|one two three", "d2w"), "|three");
        assert_eq!(run("|hello", "x"), "|ello");
        assert_eq!(run("hel|lo", "x"), "hel|o");
        assert_eq!(run("hell|o", "x"), "hel|l");
        assert_eq!(run("|hello world", "D"), "|");
        assert_eq!(run("one\n|two\nthree", "dd"), "one\n|three");
        assert_eq!(run("one\ntwo\n|three", "dd"), "one\n|two");
        assert_eq!(run("|a\nb\nc\nd", "2dd"), "|c\nd");
        assert_eq!(run("|hello world", "cwbye\u{1b}"), "by|e world");
        assert_eq!(run("|hello world", "d$"), "|");
        assert_eq!(run("one |two three", "diw"), "one | three");
        assert_eq!(run("one |two three", "daw"), "one |three");
        assert_eq!(run("say \"he|llo\" now", "di\""), "say \"|\" now");
        assert_eq!(run("f(a, |b)", "di("), "f(|)");
        assert_eq!(run("f(a, |b)", "da("), "|f");
        assert_eq!(run("|one two", "ciwX\u{1b}"), "|X two");
    }

    #[test]
    fn yank_and_paste() {
        assert_eq!(run("|one\ntwo", "yyp"), "one\n|one\ntwo");
        assert_eq!(run("one\n|two", "yyP"), "one\n|two\ntwo");
        assert_eq!(run("one\n|two", "yyp"), "one\ntwo\n|two");
        assert_eq!(run("|ab cd", "ywP"), "ab| ab cd");
        assert_eq!(run("|ab cd", "yw$p"), "ab cdab| ");
        assert_eq!(run("|ab", "xp"), "b|a");
        assert_eq!(run("|ab", "x3p"), "baa|a");
    }

    #[test]
    fn insert_commands() {
        assert_eq!(run("|ab", "ixy\u{1b}"), "x|yab");
        assert_eq!(run("|ab", "axy\u{1b}"), "ax|yb");
        assert_eq!(run("a|b", "Axy\u{1b}"), "abx|y");
        assert_eq!(run("  a|b", "Ixy\u{1b}"), "  x|yab");
        assert_eq!(run("one|\ntwo", "onew\u{1b}"), "one\nne|w\ntwo");
        assert_eq!(run("one\n|two", "Onew\u{1b}"), "one\nne|w\ntwo");
        assert_eq!(run("  |item", "onew\u{1b}"), "  item\n  ne|w");
    }

    #[test]
    fn small_edits() {
        assert_eq!(run("|abc", "rx"), "|xbc");
        assert_eq!(run("|abc", "3rx"), "xx|x");
        assert_eq!(run("|aBc", "~~"), "Ab|c");
        assert_eq!(run("a|\nb", "J"), "a| b");
        assert_eq!(run("|one\n  two\nthree", "2J"), "one| two\nthree");
    }

    #[test]
    fn visual_mode() {
        assert_eq!(run("|hello world", "vwd"), "|orld");
        assert_eq!(run("|hello world", "vey$p"), "hello worldhell|o");
        assert_eq!(run("one\n|two\nthree", "Vd"), "one\n|three");
        assert_eq!(run("|a\nb\nc", "Vjd"), "|c");
        assert_eq!(run("|hello", "vlly"), "|hello");
        assert_eq!(run("|hello world", "vecX\u{1b}"), "|X world");
        assert_eq!(run("|ab", "v\u{1b}"), "|ab");
    }

    #[test]
    fn escape_from_insert_steps_back() {
        let mut sim = Sim::new("|abc");
        sim.keys("A");
        assert_eq!(sim.vim.mode(), Mode::Insert);
        sim.keys("\u{1b}");
        assert_eq!(sim.vim.mode(), Mode::Normal);
        assert_eq!(sim.view(), "ab|c");
    }

    #[test]
    fn insert_mode_passes_keys_through() {
        let mut vim = Vim::new();
        vim.mode = Mode::Insert;
        let effect = vim.handle(Key::Char('a'), "x", 1..1);
        assert!(!effect.handled);
        assert!(vim.handle(Key::Esc, "x", 1..1).handled);
    }

    #[test]
    fn unicode_is_safe() {
        assert_eq!(run("|héllo wörld", "w"), "héllo |wörld");
        assert_eq!(run("|héllo", "lx"), "h|llo");
        assert_eq!(run("日本|語", "x"), "日|本");
        assert_eq!(run("|日本語", "dd"), "|");
    }

    #[test]
    fn unknown_keys_are_swallowed_not_typed() {
        let mut vim = Vim::new();
        assert!(vim.handle(Key::Char('Q'), "abc", 0..1).handled);
        assert!(vim.handle(Key::Char(':'), "abc", 0..1).handled);
    }

    #[test]
    fn undo_and_redo_are_delegated() {
        let mut vim = Vim::new();
        assert!(vim.handle(Key::Char('u'), "abc", 0..1).undo);
        assert!(vim.handle(Key::CtrlR, "abc", 0..1).redo);
    }

    #[test]
    fn label_shows_pending_input() {
        let mut vim = Vim::new();
        vim.handle(Key::Char('2'), "abc", 0..1);
        vim.handle(Key::Char('d'), "abc", 0..1);
        assert_eq!(vim.label(), "-- NORMAL --  2d");
    }

    #[test]
    fn paragraphs() {
        assert_eq!(run("|a\nb\n\nc", "}"), "a\nb\n|\nc");
        assert_eq!(run("a\nb\n\n|c", "{"), "a\nb\n|\nc");
    }

    #[test]
    fn search_and_repeat() {
        assert_eq!(
            run("|foo bar foo baz foo", "/foo\r"),
            "foo bar |foo baz foo"
        );
        assert_eq!(
            run("|foo bar foo baz foo", "/foo\rn"),
            "foo bar foo baz |foo"
        );
        assert_eq!(
            run("|foo bar foo baz foo", "/foo\rnn"),
            "|foo bar foo baz foo"
        );
        assert_eq!(
            run("|foo bar foo baz foo", "/foo\rnN"),
            "foo bar |foo baz foo"
        );
        assert_eq!(run("foo |bar", "/FOO\r"), "foo |bar");
        assert_eq!(run("Foo |bar", "/Foo\r"), "|Foo bar");
        assert_eq!(run("foo |bar", "/foo\r"), "|foo bar");
        assert_eq!(run("a |b a", "?a\r"), "|a b a");
        assert_eq!(run("|ab", "/b\u{1b}"), "|ab");
    }
}
