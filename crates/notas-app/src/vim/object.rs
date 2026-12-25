//! Text objects: `iw aw`, quotes and bracket pairs.

use std::ops::Range;

use super::text::{char_at, char_class, extend_back, extend_fwd, line_end, line_start, next_char};

/// The keys that name each bracket pair, and the pair itself.
const PAIRS: &[(&str, (char, char))] = &[
    ("()b", ('(', ')')),
    ("[]", ('[', ']')),
    ("{}B", ('{', '}')),
    ("<>", ('<', '>')),
];

/// The range of the object named by `key` around the position `p`.
pub fn find(t: &str, p: usize, key: char, around: bool) -> Option<Range<usize>> {
    match key {
        'w' | 'W' => word(t, p, around, key == 'W'),
        '"' | '\'' | '`' => quote(t, p, key, around),
        _ => {
            let (_, delimiters) = PAIRS.iter().find(|(keys, _)| keys.contains(key))?;
            pair(t, p, *delimiters, around)
        }
    }
}

fn word(t: &str, p: usize, around: bool, big: bool) -> Option<Range<usize>> {
    let c = char_at(t, p).filter(|c| *c != '\n')?;
    let (ls, le) = (line_start(t, p), line_end(t, p));
    let is = |class: u8| move |c: char| char_class(c, big) == class;

    let class = char_class(c, big);
    let start = extend_back(t, p, ls, is(class));
    let end = extend_fwd(t, next_char(t, p), le, is(class));
    if !around {
        return Some(start..end);
    }
    if class == 0 {
        // On a space: take the word after it too.
        let next = char_at(t, end).map_or(0, |c| char_class(c, big));
        return Some(start..extend_fwd(t, end, le, is(next)));
    }
    // On a word: take the spaces after it, or else the ones before it.
    let spaces_end = extend_fwd(t, end, le, is(0));
    Some(if spaces_end > end {
        start..spaces_end
    } else {
        extend_back(t, start, ls, is(0))..end
    })
}

fn pair(t: &str, p: usize, (open, close): (char, char), around: bool) -> Option<Range<usize>> {
    let start = if char_at(t, p) == Some(open) {
        p
    } else {
        unmatched(t[..p].char_indices().rev(), close, open)?
    };
    let inner = next_char(t, start);
    let end = inner + unmatched(t[inner..].char_indices(), open, close)?;
    Some(if around {
        start..next_char(t, end)
    } else {
        inner..end
    })
}

/// The first `target` that is not paired with a `nested` before it.
fn unmatched(
    chars: impl Iterator<Item = (usize, char)>,
    nested: char,
    target: char,
) -> Option<usize> {
    let mut depth = 0usize;
    for (i, c) in chars {
        if c == nested {
            depth += 1;
        } else if c == target {
            if depth == 0 {
                return Some(i);
            }
            depth -= 1;
        }
    }
    None
}

fn quote(t: &str, p: usize, quote: char, around: bool) -> Option<Range<usize>> {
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
