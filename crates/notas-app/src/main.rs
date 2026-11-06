mod annotations;
mod app;
mod article;
mod claude;
mod finder;
mod glass;
mod markdown;
mod mermaid;
mod settings;
mod updater;
mod vim;
mod watcher;
mod zoom;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

use app::NotasApp;

actions!(
    notas,
    [
        Quit,
        NewNote,
        SaveNote,
        TogglePreview,
        ToggleSplit,
        FocusSearch,
        ToggleTheme,
        DeleteNote,
        TogglePin,
        ShowMcp,
        CheckForUpdates,
        ImportArticle,
        OpenFinder,
        ToggleVim,
        ToggleFullWidth,
    ]
);

fn main() {
    let root = notas_core::Vault::default_root();
    let vault = match notas_core::Vault::open(&root) {
        Ok(vault) => std::sync::Arc::new(vault),
        Err(err) => {
            eprintln!("notas: cannot open vault at {}: {err:#}", root.display());
            std::process::exit(1);
        }
    };

    application()
        .with_assets(assets::AllAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            cx.set_reduce_motion(glass::system_reduce_motion());
            bind_keys(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.set_menus(vec![
                Menu {
                    name: "Notas".into(),
                    items: vec![
                        MenuItem::action("Check for Updates…", CheckForUpdates),
                        MenuItem::action("MCP Server…", ShowMcp),
                        MenuItem::separator(),
                        MenuItem::action("Quit Notas", Quit),
                    ],
                    disabled: false,
                },
                Menu {
                    name: "Note".into(),
                    items: vec![
                        MenuItem::action("New Note", NewNote),
                        MenuItem::action("Import Article from Link…", ImportArticle),
                        MenuItem::action("Save", SaveNote),
                        MenuItem::separator(),
                        MenuItem::action("Toggle Preview", TogglePreview),
                        MenuItem::action("Toggle Split View", ToggleSplit),
                        MenuItem::action("Pin / Unpin", TogglePin),
                        MenuItem::separator(),
                        MenuItem::action("Move to Trash", DeleteNote),
                    ],
                    disabled: false,
                },
                Menu {
                    name: "View".into(),
                    items: vec![
                        MenuItem::action("Quick Open…", OpenFinder),
                        MenuItem::action("Search Notes", FocusSearch),
                        MenuItem::action("Toggle Dark Mode", ToggleTheme),
                        MenuItem::action("Toggle Vim Mode", ToggleVim),
                        MenuItem::action("Toggle Full Width", ToggleFullWidth),
                    ],
                    disabled: false,
                },
            ]);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(1280.), px(820.)), cx)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Notas".into()),
                    ..Default::default()
                }),
                window_min_size: Some(size(px(720.), px(420.))),
                ..Default::default()
            };
            let vault = vault.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                Theme::sync_system_appearance(Some(window), cx);
                if std::env::var("NOTAS_THEME").as_deref() == Ok("dark") {
                    Theme::change(ThemeMode::Dark, Some(window), cx);
                }
                let glass = glass::install(window);
                cx.new(|cx| NotasApp::new(vault, glass, window, cx))
            })
            .expect("failed to open the Notas window");
            cx.activate(true);
        });
}

fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-,", ShowMcp, None),
        KeyBinding::new("cmd-p", OpenFinder, None),
        KeyBinding::new("cmd-shift-v", ToggleVim, None),
        KeyBinding::new("cmd-shift-d", ToggleFullWidth, None),
        KeyBinding::new("cmd-n", NewNote, None),
        KeyBinding::new("cmd-shift-i", ImportArticle, None),
        KeyBinding::new("cmd-s", SaveNote, None),
        KeyBinding::new("cmd-e", TogglePreview, None),
        KeyBinding::new("cmd-\\", ToggleSplit, None),
        KeyBinding::new("cmd-k", FocusSearch, None),
        KeyBinding::new("cmd-shift-l", ToggleTheme, None),
        KeyBinding::new("cmd-shift-p", TogglePin, None),
        KeyBinding::new("cmd-backspace", DeleteNote, Some("NotasList")),
    ]);
}
