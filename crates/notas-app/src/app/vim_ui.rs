//! Connects the Vim engine to the editor: translates keystrokes, applies the
//! edits it asks for, and handles the on/off setting.

use gpui_kit::component::input::{Redo, Undo};

use super::*;
use crate::settings::Settings;
use crate::vim::{Effect, Key};

impl NotasApp {
    pub(super) fn on_toggle_vim(
        &mut self,
        _: &ToggleVim,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.vim_enabled = !self.vim_enabled;
        self.vim.reset();
        let mut settings = Settings::load();
        settings.vim = self.vim_enabled;
        settings.save();
        self.status = if self.vim_enabled {
            "Vim mode on: Esc for Normal mode, i to insert. Toggle again with ⌘⇧V.".into()
        } else {
            "Vim mode off".into()
        };
        if self.vim_enabled {
            self.editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        }
        cx.notify();
    }

    /// Called for every keystroke ahead of normal dispatch. Returns true when
    /// Vim consumed it.
    pub(super) fn vim_key(
        &mut self,
        event: &KeystrokeEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.vim_enabled || self.finder.is_some() || self.mcp.shown() {
            return false;
        }
        if !self.editor.read(cx).focus_handle(cx).is_focused(window) {
            return false;
        }
        let keystroke = &event.keystroke;
        let mods = keystroke.modifiers;
        if mods.platform || mods.alt || mods.function {
            return false;
        }
        let key = match keystroke.key.as_str() {
            "escape" => Key::Esc,
            "enter" => Key::Enter,
            "backspace" => Key::Backspace,
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "r" if mods.control => Key::CtrlR,
            "[" if mods.control => Key::Esc,
            _ if mods.control => return false,
            _ => match keystroke.key_char.as_deref().and_then(|s| s.chars().next()) {
                Some(c) => Key::Char(c),
                None => return false,
            },
        };

        let (text, selection) = {
            let editor = self.editor.read(cx);
            (editor.value().to_string(), editor.selected_range())
        };
        let effect = self.vim.handle(key, &text, selection);
        if !effect.handled {
            return false;
        }
        self.apply_vim_effect(effect, window, cx);
        true
    }

    fn apply_vim_effect(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) {
        if effect.undo {
            window.dispatch_action(Box::new(Undo), cx);
        }
        if effect.redo {
            window.dispatch_action(Box::new(Redo), cx);
        }
        let edited = effect.edit.is_some();
        if let Some((range, replacement)) = effect.edit {
            self.editor.update(cx, |editor, cx| {
                editor.set_selected_range(range, cx);
                editor.replace(replacement, window, cx);
            });
        }
        if let Some(selection) = effect.select {
            self.editor
                .update(cx, |editor, cx| editor.set_selected_range(selection, cx));
        }
        if let Some(text) = effect.clipboard {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if edited {
            self.on_body_changed(cx);
        }
        cx.notify();
    }
}
