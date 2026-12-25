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

mod edit;
mod motion;
mod object;
mod search;
#[cfg(test)]
mod tests;
mod text;
mod visual;

use std::ops::Range;

use edit::{chars_span, lines_span};
use motion::{Find, Memory, Mot, Motion, Query, Word};
use text::{
    block_at, char_at, char_class, clamp_normal, extend_fwd, line_end, line_start, next_char,
    prev_char, word_end,
};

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

impl Key {
    /// The command character for this key: arrows act like `h j k l`. `Esc`
    /// and `Ctrl-R` have none.
    fn as_char(self) -> Option<char> {
        match self {
            Key::Char(c) => Some(c),
            Key::Enter | Key::Down => Some('j'),
            Key::Up => Some('k'),
            Key::Left | Key::Backspace => Some('h'),
            Key::Right => Some('l'),
            Key::Esc | Key::CtrlR => None,
        }
    }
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

impl Effect {
    fn handled() -> Self {
        Self {
            handled: true,
            ..Self::default()
        }
    }

    fn redo() -> Self {
        Self {
            redo: true,
            ..Self::handled()
        }
    }
}

/// One change to the text, with the cursor and mode to leave behind.
struct Edit {
    range: Range<usize>,
    with: String,
    cursor: usize,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Op {
    Delete,
    Change,
    Yank,
}

impl Op {
    fn from_key(key: char) -> Option<Self> {
        match key {
            'd' => Some(Op::Delete),
            'c' => Some(Op::Change),
            'y' => Some(Op::Yank),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Op::Delete => "d",
            Op::Change => "c",
            Op::Yank => "y",
        }
    }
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
    memory: Memory,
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
            memory: Memory::default(),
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
        let number = |n: Option<usize>| n.map(|n| n.to_string()).unwrap_or_default();
        let pending = [
            number(self.count),
            self.op.map_or("", Op::key).to_string(),
            number(self.op_count),
            self.prefix.map(String::from).unwrap_or_default(),
        ]
        .concat();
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
        self.memory.want_col = None;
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

    /// Drops whatever was typed so far and only refreshes the cursor.
    fn cancel(&mut self, text: &str) -> Effect {
        self.clear_pending();
        self.show(text)
    }

    /// Consumes the key and shows the cursor or selection for the mode.
    fn show(&self, text: &str) -> Effect {
        let (lo, hi) = (self.anchor.min(self.head), self.anchor.max(self.head));
        let select = match self.mode {
            Mode::Insert => self.head..self.head,
            Mode::Normal => block_at(text, self.head),
            Mode::Visual => lo..next_char(text, hi),
            Mode::VisualLine => line_start(text, lo)..line_end(text, hi),
        };
        Effect {
            select: Some(select),
            ..Effect::handled()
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
        self.memory.want_col = None;
        self.cancel(text)
    }

    // ---- normal mode -----------------------------------------------------

    fn normal_key(&mut self, key: Key, text: &str) -> Effect {
        if self.search.is_some() {
            return self.search_key(key, text);
        }
        let Some(c) = key.as_char() else {
            let effect = self.cancel(text);
            return if key == Key::CtrlR {
                Effect::redo()
            } else {
                effect
            };
        };
        if let Some(prefix) = self.prefix.take() {
            return self.prefixed(prefix, c, text);
        }
        if let Some(effect) = self.search_command(c, text) {
            return effect;
        }
        if self.push_digit(c) {
            return self.show(text);
        }
        self.normal_command(c, text)
    }

    fn normal_command(&mut self, c: char, text: &str) -> Effect {
        match (Op::from_key(c), Mot::from_key(c)) {
            (Some(op), _) => self.operator(op, text),
            _ if self.takes_second_key(c) => {
                self.prefix = Some(c);
                self.show(text)
            }
            (_, Some(mot)) => self.motion_cmd(mot, text),
            // Not a motion: cancel the pending operator.
            _ if self.op.is_some() => self.cancel(text),
            _ => self.command(c, text),
        }
    }

    /// `d`, `c` or `y`: waits for a motion, or acts on lines when doubled.
    fn operator(&mut self, op: Op, text: &str) -> Effect {
        match self.op {
            None => {
                self.op = Some(op);
                self.show(text)
            }
            Some(current) if current == op => self.line_op(op, text),
            Some(_) => self.cancel(text),
        }
    }

    /// `i` and `a` start a text object, but only after an operator.
    fn takes_second_key(&self, c: char) -> bool {
        match c {
            'g' | 'f' | 'F' | 't' | 'T' | 'r' | 'z' => true,
            'i' | 'a' => self.op.is_some(),
            _ => false,
        }
    }

    /// Adds a digit to the count being typed. A leading `0` is a motion.
    fn push_digit(&mut self, c: char) -> bool {
        let slot = if self.op.is_some() {
            &mut self.op_count
        } else {
            &mut self.count
        };
        let Some(digit) = c.to_digit(10) else {
            return false;
        };
        if digit == 0 && slot.is_none() {
            return false;
        }
        let so_far = slot.unwrap_or(0);
        *slot = Some(so_far.saturating_mul(10).saturating_add(digit as usize));
        true
    }

    /// Handles the second key of `g`, `f`/`F`/`t`/`T`, `r`, `i`/`a` and `z`.
    fn prefixed(&mut self, prefix: char, c: char, text: &str) -> Effect {
        if let Some(effect) = self.jump(prefix, c, text) {
            return effect;
        }
        match prefix {
            'r' => self.replace_chars(c, text),
            'i' | 'a' => self.text_object(prefix == 'a', c, text),
            _ => self.cancel(text),
        }
    }

    /// The two-key motions: `gg`, and `f F t T` with a character.
    fn jump(&mut self, prefix: char, c: char, text: &str) -> Option<Effect> {
        let mot = match prefix {
            'g' if c == 'g' => Mot::File { end: false },
            'f' | 'F' | 't' | 'T' => {
                let find = Find {
                    ch: c,
                    forward: prefix.is_lowercase(),
                    till: prefix.eq_ignore_ascii_case(&'t'),
                };
                self.memory.last_find = Some(find);
                Mot::Find(find)
            }
            _ => return None,
        };
        Some(self.motion_cmd(mot, text))
    }

    // ---- motions ---------------------------------------------------------

    fn motion_cmd(&mut self, mot: Mot, text: &str) -> Effect {
        let query = Query {
            text,
            from: self.head,
            count: self.total_count(),
            explicit: self.explicit_count(),
            for_op: self.op.is_some(),
        };
        let motion = self
            .change_word(mot, &query)
            .or_else(|| query.resolve(mot, &mut self.memory));
        let op = self.op;
        self.clear_pending();
        match (motion, op) {
            (None, _) => self.show(text),
            (Some(motion), None) => self.move_to(motion, text),
            (Some(motion), Some(op)) => self.operate(op, motion, text),
        }
    }

    fn move_to(&mut self, motion: Motion, text: &str) -> Effect {
        self.head = if self.mode == Mode::Normal {
            clamp_normal(text, motion.to)
        } else {
            motion.to.min(text.len())
        };
        if !motion.vertical {
            self.memory.want_col = None;
        }
        self.show(text)
    }

    fn operate(&mut self, op: Op, motion: Motion, text: &str) -> Effect {
        let from = self.head;
        let span = if motion.linewise {
            lines_span(text, from, motion.to)
        } else {
            chars_span(text, from, motion.to, motion.inclusive)
        };
        self.apply_op(op, span, from, text)
    }

    /// `cw` on a word changes up to the end of the word, like `ce`, but
    /// without advancing when already on its last character.
    fn change_word(&self, mot: Mot, query: &Query) -> Option<Motion> {
        let Mot::Word(Word::Next, big) = mot else {
            return None;
        };
        if self.op != Some(Op::Change) {
            return None;
        }
        let text = query.text;
        let here = char_at(text, query.from).filter(|c| !c.is_whitespace())?;
        let class = char_class(here, big);
        let after = extend_fwd(text, query.from, text.len(), |c| {
            char_class(c, big) == class
        });
        let last = prev_char(text, after);
        let to = (1..query.count).fold(last, |p, _| word_end(text, p, big));
        Some(Motion::inclusive(to))
    }
}
