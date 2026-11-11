//! One look for every popup: a dimmed backdrop, a rounded card on the same
//! surface as the Notebook panel, and a header with a tinted icon badge.
//! Also the colored pills used for labels and counts.

use gpui_kit::component::Theme;

use super::*;

/// How dark the backdrop behind a modal is.
const BACKDROP_ALPHA: f32 = 0.6;

/// Popups open and close on a spring: critically damped and quick, so they
/// feel responsive and reverse smoothly if reopened while closing.
const POPUP_SPRING: SpringConfig = SpringConfig::new(420., 41., 1.);
/// A closed popup stays mounted this long so its closing spring can play.
pub(super) const POPUP_LINGER: Duration = Duration::from_millis(280);

/// Whether a popup is open, and whether it is still on screen while closing.
#[derive(Default, Clone, Copy)]
pub(super) struct Presence {
    shown: bool,
    mounted: bool,
    generation: u64,
}

impl Presence {
    /// Open, or opening.
    pub(super) fn shown(&self) -> bool {
        self.shown
    }

    /// On screen: open, or still animating closed.
    pub(super) fn mounted(&self) -> bool {
        self.mounted
    }
}

/// Picks one popup's presence out of the app.
pub(super) type PresenceOf = fn(&mut NotasApp) -> &mut Presence;

/// Springs toward open or closed. A newly mounted popup starts closed, so it
/// animates open; a closing one keeps its position and velocity.
pub(super) fn popup_spring(shown: bool) -> SpringAnimation<AnimationPhase> {
    SpringAnimation::new(POPUP_SPRING)
        .to(AnimationPhase::from(shown))
        .from(AnimationPhase::from(false))
}

/// Fades a modal's backdrop, and the card on it, in and out.
pub(super) fn backdrop_motion(
    id: &'static str,
    shown: bool,
    backdrop: Stateful<Div>,
) -> SpringAnimationElement<Stateful<Div>> {
    backdrop.with_spring(id, popup_spring(shown), |d, phase| {
        d.opacity(phase.0.clamp(0., 1.))
    })
}

/// Lifts a card into place as it opens and lets it sink as it closes.
pub(super) fn card_motion(
    id: &'static str,
    shown: bool,
    card: Stateful<Div>,
    rise: f32,
) -> SpringAnimationElement<Stateful<Div>> {
    card.with_spring(id, popup_spring(shown), move |d, phase| {
        d.mt(px(rise * (1. - phase.0)))
    })
}

/// Accent colors for popup icons.
pub(super) const TINT_BLUE: Hsla = Hsla {
    h: 0.58,
    s: 0.85,
    l: 0.66,
    a: 1.,
};
pub(super) const TINT_GREEN: Hsla = Hsla {
    h: 0.38,
    s: 0.60,
    l: 0.52,
    a: 1.,
};
pub(super) const TINT_ORANGE: Hsla = Hsla {
    h: 0.07,
    s: 0.90,
    l: 0.62,
    a: 1.,
};

/// Background and text of a colored pill. Bright accent text glares on a
/// light surface, so light mode uses a deeper shade of the same hue.
pub(super) fn pill_colors(tint: Hsla, dark: bool) -> (Hsla, Hsla) {
    if dark {
        (tint.opacity(0.18), tint)
    } else {
        (
            tint.opacity(0.12),
            hsla(tint.h, (tint.s * 0.75).min(1.), 0.36, 1.),
        )
    }
}

/// A small rounded label in `tint`.
pub(super) fn pill(label: impl Into<SharedString>, tint: Hsla, dark: bool) -> Div {
    let (bg, fg) = pill_colors(tint, dark);
    div()
        .px_2()
        .py(px(1.))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_xs()
        .font_semibold()
        .child(label.into())
}

/// The full-window dimmed backdrop a modal card sits on.
pub(super) fn modal_backdrop(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., BACKDROP_ALPHA))
}

/// A round close button for modal headers.
pub(super) fn close_button(id: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .xsmall()
        .rounded_full()
        .icon(IconName::X)
}

/// Icon badge, title, optional subtitle and an optional close button.
pub(super) fn modal_header(
    icon: IconName,
    tint: Hsla,
    title: impl Into<SharedString>,
    subtitle: Option<SharedString>,
    close: Option<Button>,
    theme: &Theme,
) -> Div {
    h_flex()
        .gap_3()
        .items_start()
        .child(
            div()
                .flex_none()
                .size(px(36.))
                .rounded_full()
                .bg(tint.opacity(0.16))
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(icon).small().text_color(tint)),
        )
        .child(
            // min_w_0 lets long text wrap instead of pushing the close
            // button out of the card.
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(div().text_base().font_semibold().child(title.into()))
                .when_some(subtitle, |d, subtitle| {
                    d.child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child(subtitle),
                    )
                }),
        )
        .children(close.map(|button| button.flex_none()))
}

impl NotasApp {
    /// Opens or closes a popup. Closing keeps it on screen for the closing
    /// spring, then unmounts it and runs `on_gone` (e.g. to drop its state),
    /// unless it was reopened in the meantime.
    pub(super) fn set_presence(
        &mut self,
        of: PresenceOf,
        show: bool,
        on_gone: Option<fn(&mut NotasApp)>,
        cx: &mut Context<Self>,
    ) {
        let presence = of(self);
        if presence.shown == show && presence.mounted == show {
            return;
        }
        presence.generation += 1;
        presence.shown = show;
        if show {
            presence.mounted = true;
            cx.notify();
            return;
        }
        let generation = presence.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(POPUP_LINGER).await;
            this.update(cx, |this, cx| {
                let presence = of(this);
                if presence.generation == generation && !presence.shown {
                    presence.mounted = false;
                    if let Some(on_gone) = on_gone {
                        on_gone(this);
                    }
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    /// The card every modal uses: the Notebook panel's surface, rounded,
    /// with a soft border and shadow. It swallows clicks so the backdrop
    /// only closes when clicked outside.
    pub(super) fn modal_card(&self, id: &'static str, width: f32, cx: &App) -> Stateful<Div> {
        let theme = cx.theme();
        v_flex()
            .id(id)
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .w(px(width))
            .max_w(px(width))
            .gap_4()
            .p_5()
            .rounded_xl()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .bg(self.surface(Surface::List, cx))
            .text_color(theme.foreground)
            .shadow_lg()
    }
}

// Each popup's presence, as plain functions so they coerce to `PresenceOf`.
pub(super) fn mcp(app: &mut NotasApp) -> &mut Presence {
    &mut app.mcp
}
pub(super) fn update(app: &mut NotasApp) -> &mut Presence {
    &mut app.update_popup
}
pub(super) fn finder(app: &mut NotasApp) -> &mut Presence {
    &mut app.finder_popup
}
pub(super) fn import(app: &mut NotasApp) -> &mut Presence {
    &mut app.reader.import
}
pub(super) fn reader_settings(app: &mut NotasApp) -> &mut Presence {
    &mut app.reader.settings_popup
}
pub(super) fn diagram_viewer(app: &mut NotasApp) -> &mut Presence {
    &mut app.diagram_viewer_popup
}
pub(super) fn toolbar(app: &mut NotasApp) -> &mut Presence {
    &mut app.reader.toolbar
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::{TINT_GREEN, pill_colors};

    #[test]
    fn light_mode_pills_use_a_deeper_text_shade() {
        let (dark_bg, dark_fg) = pill_colors(TINT_GREEN, true);
        let (light_bg, light_fg) = pill_colors(TINT_GREEN, false);
        assert_eq!(dark_fg, TINT_GREEN);
        assert!(light_fg.l < 0.4, "readable on white");
        assert!(light_bg.a < dark_bg.a);
        assert_eq!(light_fg.h, TINT_GREEN.h);
    }
}
