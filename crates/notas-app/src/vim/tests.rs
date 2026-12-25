use std::ops::Range;

use super::text::block_at;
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

#[test]
fn empty_notes_and_lines_are_safe() {
    assert_eq!(run("|", "e"), "|");
    assert_eq!(run("|\nabc", "fa"), "|\nabc");
    assert_eq!(run("|\nabc", "dta"), "|\nabc");
    assert_eq!(run("one\n|", "ccx\u{1b}"), "one\n|x");
    assert_eq!(run("one\n|", "S"), "one\n|");
}
