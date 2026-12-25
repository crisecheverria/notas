//! The reading settings: theme, typeface, size, width and spacing.

use super::*;

/// How the article's text is set.
pub(super) struct Typography {
    pub font: SharedString,
    pub size: Pixels,
    pub line_height: f32,
    pub color: Hsla,
    /// Width of the text column.
    pub width: f32,
}

impl Typography {
    pub fn apply(&self, element: Div) -> Div {
        element
            .font_family(self.font.clone())
            .text_size(self.size)
            .line_height(relative(self.line_height))
            .text_color(self.color)
    }
}

/// A theme or typeface to choose, drawn the way it will look.
struct Tile {
    id: (&'static str, usize),
    name: &'static str,
    preview: Div,
    selected: bool,
    settings: ReaderSettings,
}

fn font_family(font: ReaderFont, cx: &App) -> SharedString {
    match font {
        ReaderFont::Serif => "Charter".into(),
        ReaderFont::Sans => cx.theme().font_family.clone(),
        ReaderFont::Mono => cx.theme().mono_font_family.clone(),
    }
}

/// Background and text colors of the reading view. Themes keep to the app's
/// light or dark mode so links, code and headings stay readable.
fn reader_colors(theme: ReaderTheme, dark: bool, auto_bg: Hsla, auto_fg: Hsla) -> (Hsla, Hsla) {
    let (bg, fg) = match (theme, dark) {
        (ReaderTheme::Auto, _) => return (auto_bg, auto_fg),
        (ReaderTheme::Paper, false) => (0xf8f5ee, 0x2b2a26),
        (ReaderTheme::Paper, true) => (0x23221f, 0xe6e1d6),
        (ReaderTheme::Sepia, false) => (0xf3ead7, 0x4f3f2e),
        (ReaderTheme::Sepia, true) => (0x2a241b, 0xe2d4bb),
    };
    (gpui::rgb(bg).into(), gpui::rgb(fg).into())
}

impl NotasApp {
    pub(super) fn typography(&self, cx: &App) -> Typography {
        let settings = self.reader.settings;
        let (_, color) = self.reader_page_colors(cx);
        Typography {
            font: font_family(settings.font, cx),
            size: px(settings.size),
            line_height: match settings.spacing {
                ReaderSpacing::Snug => 1.4,
                ReaderSpacing::Normal => 1.65,
                ReaderSpacing::Airy => 1.9,
            },
            color,
            width: match settings.width {
                ReaderWidth::Narrow => 600.,
                ReaderWidth::Medium => 720.,
                ReaderWidth::Wide => 920.,
            },
        }
    }

    fn set_reader_settings(&mut self, settings: ReaderSettings, cx: &mut Context<Self>) {
        self.reader.settings = settings;
        let mut saved = Settings::load();
        saved.reader = settings;
        saved.save();
        cx.notify();
    }

    /// The size slider moved: resize the text live, and save once released.
    pub(in crate::app) fn on_size_slider(&mut self, event: &SliderEvent, cx: &mut Context<Self>) {
        let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
        let SliderValue::Single(size) = *value else {
            return;
        };
        let settings = ReaderSettings {
            size: size.round(),
            ..self.reader.settings
        };
        if matches!(event, SliderEvent::Release(_)) {
            self.set_reader_settings(settings, cx);
        } else {
            self.reader.settings = settings;
            cx.notify();
        }
    }

    /// The A− / A+ buttons: one point at a time, keeping the slider in step.
    fn nudge_size(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        let size = (self.reader.settings.size + delta)
            .clamp(ReaderSettings::MIN_SIZE, ReaderSettings::MAX_SIZE);
        self.reader
            .size_slider
            .update(cx, |s, cx| s.set_value(size, window, cx));
        self.set_reader_settings(
            ReaderSettings {
                size,
                ..self.reader.settings
            },
            cx,
        );
    }

    pub(in crate::app) fn toggle_reader_settings(&mut self, cx: &mut Context<Self>) {
        let show = !self.reader.settings_popup.shown();
        self.set_presence(modal::reader_settings, show, None, cx);
        cx.notify();
    }

    /// Background and text color of the reading theme, used for the whole
    /// note pane (toolbar, title, tags and article) in the reading view.
    pub(in crate::app) fn reader_page_colors(&self, cx: &App) -> (Hsla, Hsla) {
        let theme = cx.theme();
        reader_colors(
            self.reader.settings.theme,
            theme.is_dark(),
            self.surface(Surface::Editor, cx),
            theme.foreground,
        )
    }

    pub(in crate::app) fn reader_settings_open(&self) -> bool {
        self.reader.settings_popup.shown()
    }

    pub(super) fn render_reader_settings(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let right = if self.reader.show_panel {
            PANEL_WIDTH + PANEL_INSET * 2.
        } else {
            PANEL_INSET
        };
        let close = modal::close_button("reader-settings-close")
            .on_click(cx.listener(|this, _, _, cx| this.toggle_reader_settings(cx)));
        let section = |title: &'static str, control: Div| {
            let label = div()
                .text_xs()
                .font_semibold()
                .text_color(theme.muted_foreground)
                .child(title);
            v_flex().gap_2().child(label).child(control)
        };
        v_flex()
            .id("reader-settings")
            .occlude()
            .absolute()
            .top(px(PANEL_INSET))
            .right(px(right))
            .w(px(340.))
            .gap_4()
            .p_4()
            .rounded_xl()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .bg(self.surface(Surface::List, cx))
            .text_color(theme.foreground)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .child(div().flex_1().text_base().font_semibold().child("Reading"))
                    .child(close),
            )
            .child(section("Theme", self.theme_tiles(cx)))
            .child(section("Typeface", self.font_tiles(cx)))
            .child(section("Size", self.size_control(cx)))
            .child(section("Width", self.width_control(cx)))
            .child(section("Spacing", self.spacing_control(cx)))
            .with_spring(
                "settings-motion",
                modal::popup_spring(self.reader.settings_popup.shown()),
                |d, phase| {
                    d.opacity(phase.0.clamp(0., 1.))
                        .mt(px(-6. * (1. - phase.0)))
                },
            )
    }

    fn theme_tiles(&self, cx: &Context<Self>) -> Div {
        let current = self.reader.settings;
        let app_theme = cx.theme();
        let (auto_bg, auto_fg) = (self.surface(Surface::Editor, cx), app_theme.foreground);
        let tiles = [
            (ReaderTheme::Auto, "Auto"),
            (ReaderTheme::Paper, "Paper"),
            (ReaderTheme::Sepia, "Sepia"),
        ]
        .into_iter()
        .enumerate()
        .map(|(ix, (theme, name))| {
            let (bg, fg) = reader_colors(theme, app_theme.is_dark(), auto_bg, auto_fg);
            let tile = Tile {
                id: ("reader-theme", ix),
                name,
                preview: div()
                    .bg(bg)
                    .text_color(fg)
                    .font_family("Charter")
                    .text_lg()
                    .child("Aa"),
                selected: current.theme == theme,
                settings: ReaderSettings { theme, ..current },
            };
            render_tile(tile, cx)
        });
        h_flex().gap_2().children(tiles)
    }

    fn font_tiles(&self, cx: &Context<Self>) -> Div {
        let current = self.reader.settings;
        let theme = cx.theme();
        let tiles = [
            (ReaderFont::Serif, "Serif"),
            (ReaderFont::Sans, "Sans"),
            (ReaderFont::Mono, "Mono"),
        ]
        .into_iter()
        .enumerate()
        .map(|(ix, (font, name))| {
            let tile = Tile {
                id: ("reader-font", ix),
                name,
                preview: div()
                    .bg(theme.muted.opacity(0.35))
                    .text_color(theme.foreground)
                    .font_family(font_family(font, cx))
                    .text_xl()
                    .child("Ag"),
                selected: current.font == font,
                settings: ReaderSettings { font, ..current },
            };
            render_tile(tile, cx)
        });
        h_flex().gap_2().children(tiles)
    }

    fn size_control(&self, cx: &Context<Self>) -> Div {
        h_flex()
            .gap_2()
            .items_center()
            .child(
                Button::new("reader-size-down")
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .child(div().text_xs().child("A"))
                    .tooltip("Smaller")
                    .on_click(cx.listener(|this, _, window, cx| this.nudge_size(-1., window, cx))),
            )
            .child(div().flex_1().child(Slider::new(&self.reader.size_slider)))
            .child(
                Button::new("reader-size-up")
                    .ghost()
                    .xsmall()
                    .rounded_full()
                    .child(div().text_lg().child("A"))
                    .tooltip("Larger")
                    .on_click(cx.listener(|this, _, window, cx| this.nudge_size(1., window, cx))),
            )
            .child(
                div()
                    .w(px(28.))
                    .text_right()
                    .text_sm()
                    .font_semibold()
                    .child(format!("{}", self.reader.settings.size as i32)),
            )
    }

    fn width_control(&self, cx: &Context<Self>) -> Div {
        let choices = [
            (ReaderWidth::Narrow, "Narrow"),
            (ReaderWidth::Medium, "Medium"),
            (ReaderWidth::Wide, "Wide"),
        ];
        self.setting_control("reader-width", choices, |s, width| s.width = width, cx)
    }

    fn spacing_control(&self, cx: &Context<Self>) -> Div {
        let choices = [
            (ReaderSpacing::Snug, "Snug"),
            (ReaderSpacing::Normal, "Normal"),
            (ReaderSpacing::Airy, "Airy"),
        ];
        self.setting_control("reader-spacing", choices, |s, space| s.spacing = space, cx)
    }

    /// Picks one value of a setting; `set` stores a choice in the settings.
    fn setting_control<T>(
        &self,
        id: &'static str,
        choices: [(T, &'static str); 3],
        set: fn(&mut ReaderSettings, T),
        cx: &Context<Self>,
    ) -> Div {
        let current = self.reader.settings;
        let segments = choices.map(|(choice, label)| {
            let mut value = current;
            set(&mut value, choice);
            Segment {
                label,
                selected: value == current,
                value,
            }
        });
        segmented(id, segments, Self::set_reader_settings, cx)
    }
}

fn render_tile(tile: Tile, cx: &Context<NotasApp>) -> Stateful<Div> {
    let theme = cx.theme();
    let accent = modal::TINT_BLUE;
    let Tile {
        selected, settings, ..
    } = tile;
    v_flex()
        .id(tile.id)
        .flex_1()
        .items_center()
        .gap_1()
        .cursor_pointer()
        .child(
            tile.preview
                .w_full()
                .h(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .when(selected, |d| d.border_2().border_color(accent))
                .when(!selected, |d| {
                    d.border_1()
                        .border_color(theme.border.opacity(0.6))
                        .hover(|d| d.border_color(accent.opacity(0.5)))
                }),
        )
        .child(
            div()
                .text_xs()
                .when(selected, |d| d.text_color(theme.foreground).font_semibold())
                .when(!selected, |d| d.text_color(theme.muted_foreground))
                .child(tile.name),
        )
        .on_click(cx.listener(move |this, _, _, cx| this.set_reader_settings(settings, cx)))
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::reader_colors;
    use crate::settings::ReaderTheme;
    use gpui_kit::hsla;

    #[test]
    fn reader_themes_follow_the_app_mode() {
        let auto = (hsla(0., 0., 0., 1.), hsla(0., 0., 1., 1.));
        assert_eq!(reader_colors(ReaderTheme::Auto, true, auto.0, auto.1), auto);
        let (light_bg, light_fg) = reader_colors(ReaderTheme::Paper, false, auto.0, auto.1);
        let (dark_bg, dark_fg) = reader_colors(ReaderTheme::Paper, true, auto.0, auto.1);
        assert!(light_bg.l > light_fg.l);
        assert!(dark_bg.l < dark_fg.l);
    }
}
