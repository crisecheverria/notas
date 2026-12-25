//! `/` and `?` searches, and `n` / `N` to repeat them.

use super::{Effect, Key, Vim};

impl Vim {
    /// Handles the keys that start or repeat a search.
    pub(super) fn search_command(&mut self, c: char, text: &str) -> Option<Effect> {
        match c {
            '/' | '?' => {
                self.clear_pending();
                self.search = Some((c == '/', String::new()));
                Some(Effect::handled())
            }
            'n' | 'N' if self.op.is_none() => {
                self.clear_pending();
                Some(self.repeat_search(c == 'N', text))
            }
            _ => None,
        }
    }

    /// Handles a key typed on the `/` or `?` command line.
    pub(super) fn search_key(&mut self, key: Key, text: &str) -> Effect {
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
            // Backspace on an empty pattern leaves the search, as in Vim.
            Key::Backspace if query.is_empty() => return self.show(text),
            Key::Backspace => {
                query.pop();
            }
            Key::Char(c) => query.push(c),
            _ => {}
        }
        self.search = Some((forward, query));
        Effect::handled()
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
            self.memory.want_col = None;
        }
        self.show(text)
    }
}
