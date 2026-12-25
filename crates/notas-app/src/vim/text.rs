//! Finding positions in the text: characters, lines and words.

use std::ops::Range;

pub fn next_char(t: &str, p: usize) -> usize {
    t[p..].chars().next().map_or(t.len(), |c| p + c.len_utf8())
}

pub fn prev_char(t: &str, p: usize) -> usize {
    t[..p].chars().next_back().map_or(0, |c| p - c.len_utf8())
}

pub fn line_start(t: &str, p: usize) -> usize {
    t[..p].rfind('\n').map_or(0, |i| i + 1)
}

pub fn line_end(t: &str, p: usize) -> usize {
    t[p..].find('\n').map_or(t.len(), |i| p + i)
}

pub fn first_nonblank(t: &str, p: usize) -> usize {
    let ls = line_start(t, p);
    let le = line_end(t, p);
    let line = &t[ls..le];
    ls + (line.len() - line.trim_start().len())
}

pub fn line_starts(t: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(t.match_indices('\n').map(|(i, _)| i + 1));
    starts
}

pub fn line_index(starts: &[usize], p: usize) -> usize {
    starts.partition_point(|&s| s <= p).saturating_sub(1)
}

/// Byte range covering whole lines from the one containing `a` to the one
/// containing `b`, including the final newline when there is one.
pub fn line_range(t: &str, a: usize, b: usize) -> (usize, usize) {
    let s = line_start(t, a);
    let le = line_end(t, b);
    (s, if le < t.len() { le + 1 } else { le })
}

/// Normal mode keeps the cursor on a character, never past the line end.
pub fn clamp_normal(t: &str, p: usize) -> usize {
    let p = p.min(t.len());
    if p == t.len() || t[p..].starts_with('\n') {
        let ls = line_start(t, p);
        if p > ls { prev_char(t, p) } else { p }
    } else {
        p
    }
}

pub fn block_at(t: &str, p: usize) -> Range<usize> {
    let p = p.min(t.len());
    if p < t.len() && !t[p..].starts_with('\n') {
        p..next_char(t, p)
    } else {
        p..p
    }
}

pub fn char_class(c: char, big: bool) -> u8 {
    if c.is_whitespace() {
        0
    } else if big || c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

pub fn char_at(t: &str, p: usize) -> Option<char> {
    t[p..].chars().next()
}

/// Moves `p` forward while the character at it satisfies `keep`.
pub fn extend_fwd(t: &str, mut p: usize, limit: usize, keep: impl Fn(char) -> bool) -> usize {
    while p < limit && char_at(t, p).is_some_and(&keep) {
        p = next_char(t, p);
    }
    p
}

/// Moves `p` back while the character before it satisfies `keep`.
pub fn extend_back(t: &str, mut p: usize, limit: usize, keep: impl Fn(char) -> bool) -> usize {
    while p > limit && char_at(t, prev_char(t, p)).is_some_and(&keep) {
        p = prev_char(t, p);
    }
    p
}

/// Moves `count` characters forward, stopping at `limit`.
pub fn advance(t: &str, mut p: usize, count: usize, limit: usize) -> usize {
    for _ in 0..count {
        if p >= limit {
            break;
        }
        p = next_char(t, p);
    }
    p
}

pub fn word_fwd(t: &str, p: usize, big: bool) -> usize {
    let class = char_at(t, p).map_or(0, |c| char_class(c, big));
    let mut i = p;
    if class != 0 {
        i = extend_fwd(t, p, t.len(), |c| char_class(c, big) == class);
    }
    while let Some(c) = char_at(t, i).filter(|c| c.is_whitespace()) {
        let next = next_char(t, i);
        if c == '\n' && char_at(t, next) == Some('\n') {
            return next; // an empty line is a word of its own
        }
        i = next;
    }
    i
}

pub fn word_back(t: &str, p: usize, big: bool) -> usize {
    if p == 0 {
        return 0;
    }
    let mut i = prev_char(t, p);
    while i > 0 && char_at(t, i).is_some_and(char::is_whitespace) {
        i = prev_char(t, i);
    }
    let class = char_at(t, i).map_or(0, |c| char_class(c, big));
    extend_back(t, i, 0, |c| char_class(c, big) == class)
}

pub fn word_end(t: &str, p: usize, big: bool) -> usize {
    let start = extend_fwd(t, next_char(t, p), t.len(), char::is_whitespace);
    let Some(first) = char_at(t, start) else {
        return prev_char(t, t.len());
    };
    let class = char_class(first, big);
    prev_char(
        t,
        extend_fwd(t, start, t.len(), |c| char_class(c, big) == class),
    )
}
