//! The glowing multicolor ring around Claude's content, like Apple Intelligence.

use super::*;

/// The Apple Intelligence palette: orange, pink, purple, blue.
const AI_COLORS: [(f32, f32, f32); 4] = [
    (0.07, 0.95, 0.62),
    (0.92, 0.85, 0.68),
    (0.76, 0.78, 0.70),
    (0.58, 0.92, 0.64),
];
/// One full turn of the glow while Claude is working.
const GLOW_TURN: Duration = Duration::from_secs(4);
const RING: f32 = 1.5;

pub(super) fn ai_color(ix: usize) -> Hsla {
    let (h, s, l) = AI_COLORS[ix % AI_COLORS.len()];
    hsla(h, s, l, 1.)
}

/// Light backgrounds show colored halos far more than dark ones, so the glow
/// is scaled down there.
const LIGHT_GLOW: f32 = 0.4;

/// Four soft colored halos orbiting the element; `turn` is 0..1 around the circle.
fn ai_glow(turn: f32, strength: f32, dark: bool) -> Vec<BoxShadow> {
    let (strength, blur) = if dark {
        (strength, 18.)
    } else {
        (strength * LIGHT_GLOW, 12.)
    };
    (0..AI_COLORS.len())
        .map(|ix| {
            let angle = (turn + ix as f32 / AI_COLORS.len() as f32) * std::f32::consts::TAU;
            BoxShadow {
                color: ai_color(ix).opacity(0.55 * strength),
                offset: point(px(angle.cos() * 7.), px(angle.sin() * 4.)),
                blur_radius: px(blur),
                spread_radius: px(-3.),
                inset: false,
            }
        })
        .collect()
}

/// Looks of a ring. Two crossing gradients make its four colors; with
/// `animate` the ring and its glow rotate slowly (held still under reduce
/// motion).
pub(super) struct Ring {
    pub key: String,
    pub radius: Pixels,
    pub background: Hsla,
    /// Strength of the halo around the ring.
    pub glow: f32,
    pub opacity: f32,
    pub animate: bool,
    pub dark: bool,
}

impl Ring {
    /// The ring of a card: glowing and turning while Claude thinks, quiet
    /// once it answered.
    pub fn card(key: String, pending: bool, background: Hsla, cx: &App) -> Self {
        let (glow, opacity) = if pending { (0.9, 1.) } else { (0., 0.45) };
        Self {
            key,
            radius: px(12.),
            background,
            glow,
            opacity,
            animate: pending,
            dark: cx.theme().is_dark(),
        }
    }

    pub fn wrap(self, child: impl IntoElement) -> AnyElement {
        let Self {
            radius,
            glow,
            opacity,
            dark,
            ..
        } = self;
        let content = div()
            .relative()
            .rounded(radius - px(RING))
            .bg(self.background)
            .child(child);
        let outer = div()
            .relative()
            .rounded(radius)
            .p(px(RING))
            .child(self.overlay())
            .child(content);
        let paint = move |d: Div, turn: f32| {
            d.bg(gradient(turn * 360., opacity, (0, 3)))
                .shadow(ai_glow(turn, glow, dark))
        };
        if self.animate {
            outer
                .with_animation(
                    ElementId::Name(format!("{}-ring-a", self.key).into()),
                    Animation::new(GLOW_TURN).repeat_synced(),
                    paint,
                )
                .into_any_element()
        } else {
            outer
                .bg(gradient(0., opacity, (0, 3)))
                .shadow(ai_glow(0.125, glow, dark))
                .into_any_element()
        }
    }

    /// The second gradient, a quarter turn ahead of the first.
    fn overlay(&self) -> AnyElement {
        let opacity = self.opacity;
        let paint = move |d: Div, turn: f32| d.bg(gradient(turn * 360. + 90., opacity, (1, 2)));
        let overlay = div().absolute().inset_0().rounded(self.radius).opacity(0.7);
        if self.animate {
            overlay
                .with_animation(
                    ElementId::Name(format!("{}-ring-b", self.key).into()),
                    Animation::new(GLOW_TURN).repeat_synced(),
                    paint,
                )
                .into_any_element()
        } else {
            paint(overlay, 0.).into_any_element()
        }
    }
}

fn gradient(angle: f32, opacity: f32, (from, to): (usize, usize)) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(ai_color(from).opacity(opacity), 0.),
        linear_color_stop(ai_color(to).opacity(opacity), 1.),
    )
}

#[cfg(test)]
mod tests {
    // Not `use super::*`: through the app module's glob imports that would
    // bring in gpui's `test` attribute and shadow the standard one.
    use super::ai_glow;

    #[test]
    fn the_ai_glow_orbits_with_four_colors() {
        let start = ai_glow(0., 1., true);
        let quarter = ai_glow(0.25, 1., true);
        assert_eq!(start.len(), 4);
        // A quarter turn moves each halo to where the next one was.
        let close = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(close(
            f32::from(quarter[0].offset.x),
            f32::from(start[1].offset.x)
        ));
        assert!(close(
            f32::from(quarter[0].offset.y),
            f32::from(start[1].offset.y)
        ));
        assert!(ai_glow(0., 0., true).iter().all(|s| s.color.a == 0.));
        // Light mode glows less.
        assert!(ai_glow(0., 1., false)[0].color.a < start[0].color.a);
    }
}
