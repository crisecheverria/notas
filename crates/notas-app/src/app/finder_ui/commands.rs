//! The commands behind `>` in the finder.

use super::*;

pub(super) type Run = fn(&mut NotasApp, &mut Window, &mut Context<NotasApp>);

pub(super) struct Command {
    pub name: &'static str,
    /// Its shortcut, or how else to reach it.
    pub keys: &'static str,
    pub run: Run,
}

const fn command(name: &'static str, keys: &'static str, run: Run) -> Command {
    Command { name, keys, run }
}

pub(super) const COMMANDS: &[Command] = &[
    command("New note", "⌘N", |app, window, cx| {
        app.create_note(window, cx)
    }),
    command("Save note", "⌘S", |app, window, cx| {
        app.on_save(&SaveNote, window, cx)
    }),
    command("Show editor only", "", |app, _, cx| {
        app.set_mode(ViewMode::Edit, cx)
    }),
    command(
        "Show editor and preview side by side",
        "⌘\\",
        |app, _, cx| app.set_mode(ViewMode::Split, cx),
    ),
    command("Show preview only", "⌘E", |app, _, cx| {
        app.set_mode(ViewMode::Preview, cx)
    }),
    command("Pin or unpin note", "⌘⇧P", |app, _, cx| {
        app.toggle_pin(cx)
    }),
    command(
        "Move note to another notebook…",
        "⇧⏎ on a note",
        NotasApp::move_open_note,
    ),
    command("Move note to trash", "", |app, window, cx| {
        app.delete_current(window, cx)
    }),
    command("Toggle dark mode", "⌘⇧L", |app, window, cx| {
        app.on_toggle_theme(&ToggleTheme, window, cx)
    }),
    command("MCP server for agents", "⌘,", |app, window, cx| {
        app.on_show_mcp(&ShowMcp, window, cx)
    }),
    command("Toggle Vim mode", "⌘⇧V", |app, window, cx| {
        app.on_toggle_vim(&ToggleVim, window, cx)
    }),
    command(
        "Toggle full width (hide sidebar and note list)",
        "⌘⇧D",
        |app, window, cx| app.on_toggle_full_width(&ToggleFullWidth, window, cx),
    ),
    command("Search the note list", "⌘K", |app, window, cx| {
        app.on_focus_search(&FocusSearch, window, cx)
    }),
    command("Go to All Notes", "", |app, window, cx| {
        app.select_section(Section::All, window, cx)
    }),
    command("Go to Pinned notes", "", |app, window, cx| {
        app.select_section(Section::Pinned, window, cx)
    }),
];

impl NotasApp {
    fn set_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.mode = mode;
        cx.notify();
    }

    /// Opens the finder to pick a notebook for the open note.
    fn move_open_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = &self.open {
            let moving = Some((open.id.clone(), open.title.clone()));
            self.open_finder(moving, window, cx);
        }
    }
}
