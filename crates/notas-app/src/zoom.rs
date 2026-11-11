//! The geometry of zooming and panning a picture in a viewport, in points.

/// How far a small diagram may be enlarged when fitted to the window.
const MAX_FIT: f32 = 2.;
const MAX_SCALE: f32 = 16.;
/// Space kept around a fitted picture, and beyond the edges when panning.
const MARGIN: f32 = 32.;
/// How much sharp picture to prepare beyond the visible part, as a share of
/// it per side, so that small pans stay sharp.
const TILE_PADDING: f32 = 0.25;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.x + other.width <= self.x + self.width
            && other.y + other.height <= self.y + self.height
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomView {
    content: (f32, f32),
    viewport: (f32, f32),
    fitted: bool,
    pub scale: f32,
    /// Where the picture's top-left corner is in the viewport.
    pub x: f32,
    pub y: f32,
}

impl ZoomView {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            content: (width.max(1.), height.max(1.)),
            viewport: (0., 0.),
            fitted: true,
            scale: 1.,
            x: 0.,
            y: 0.,
        }
    }

    /// Fitted views stay fitted as the viewport changes.
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        self.viewport = (width, height);
        if self.fitted {
            self.fit();
        } else {
            self.clamp();
        }
    }

    pub fn is_fitted(&self) -> bool {
        self.fitted
    }

    fn fit_scale(&self) -> f32 {
        let room = |viewport: f32| (viewport - 2. * MARGIN).max(1.);
        (room(self.viewport.0) / self.content.0)
            .min(room(self.viewport.1) / self.content.1)
            .min(MAX_FIT)
    }

    pub fn fit(&mut self) {
        self.fitted = true;
        self.scale = self.fit_scale();
        self.clamp();
    }

    /// Scales by `factor`, keeping the picture still under the point `at`.
    pub fn zoom_at(&mut self, at: (f32, f32), factor: f32) {
        let min = self.fit_scale().min(1.);
        let scale = (self.scale * factor).clamp(min, MAX_SCALE);
        let applied = scale / self.scale;
        self.x = at.0 - (at.0 - self.x) * applied;
        self.y = at.1 - (at.1 - self.y) * applied;
        self.scale = scale;
        self.fitted = false;
        self.clamp();
    }

    pub fn zoom_at_center(&mut self, factor: f32) {
        self.zoom_at((self.viewport.0 / 2., self.viewport.1 / 2.), factor);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
        self.fitted = false;
        self.clamp();
    }

    /// Centers a picture smaller than the viewport; otherwise keeps it from
    /// leaving more than a margin of empty space at an edge.
    fn clamp(&mut self) {
        let axis = |offset: f32, content: f32, viewport: f32| {
            if content <= viewport {
                (viewport - content) / 2.
            } else {
                offset.clamp(viewport - content - MARGIN, MARGIN)
            }
        };
        self.x = axis(self.x, self.content.0 * self.scale, self.viewport.0);
        self.y = axis(self.y, self.content.1 * self.scale, self.viewport.1);
    }

    /// The part of the picture on screen, in the picture's own coordinates.
    pub fn visible(&self) -> Rect {
        self.region(0.)
    }

    /// The part to draw sharply: what's on screen, plus some around it.
    pub fn tile(&self) -> Rect {
        self.region(TILE_PADDING)
    }

    fn region(&self, padding: f32) -> Rect {
        let axis = |offset: f32, viewport: f32, content: f32| {
            let start = -offset / self.scale;
            let length = viewport / self.scale;
            let low = (start - length * padding).max(0.);
            let high = (start + length * (1. + padding)).min(content);
            (low, (high - low).max(0.))
        };
        let (x, width) = axis(self.x, self.viewport.0, self.content.0);
        let (y, height) = axis(self.y, self.viewport.1, self.content.1);
        Rect {
            x,
            y,
            width,
            height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view() -> ZoomView {
        let mut view = ZoomView::new(400., 200.);
        view.set_viewport(1000., 800.);
        view
    }

    #[test]
    fn fits_and_centers_without_enlarging_too_far() {
        let view = view();
        assert_eq!(view.scale, MAX_FIT);
        assert_eq!((view.x, view.y), (100., 200.));

        let mut wide = ZoomView::new(3000., 60.);
        wide.set_viewport(1000., 800.);
        assert!(wide.scale < 1. && wide.is_fitted());
        assert_eq!(wide.content.0 * wide.scale, 1000. - 2. * MARGIN);
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_still() {
        let mut view = view();
        let at = (300., 300.);
        let before = ((at.0 - view.x) / view.scale, (at.1 - view.y) / view.scale);
        view.zoom_at(at, 3.);
        let after = ((at.0 - view.x) / view.scale, (at.1 - view.y) / view.scale);
        assert!((before.0 - after.0).abs() < 0.001);
        assert!((before.1 - after.1).abs() < 0.001);
        assert!(!view.is_fitted());
    }

    #[test]
    fn scale_stays_within_limits() {
        let mut view = view();
        view.zoom_at((0., 0.), 1000.);
        assert_eq!(view.scale, MAX_SCALE);
        view.zoom_at((0., 0.), 0.0001);
        assert_eq!(view.scale, 1.);
    }

    #[test]
    fn panning_cannot_lose_the_picture() {
        let mut view = view();
        view.zoom_at_center(4.);
        view.pan(1e6, 1e6);
        assert_eq!((view.x, view.y), (MARGIN, MARGIN));
        view.pan(-1e6, -1e6);
        assert_eq!(view.x, 1000. - 3200. - MARGIN);
        // Smaller than the viewport: stays centered.
        view.fit();
        let centered = (view.x, view.y);
        view.pan(50., 50.);
        assert_eq!((view.x, view.y), centered);
    }

    #[test]
    fn resizing_refits_only_a_fitted_view() {
        let mut view = view();
        view.set_viewport(500., 400.);
        assert_eq!(view.scale, (500. - 2. * MARGIN) / 400.);
        view.zoom_at_center(2.);
        let scale = view.scale;
        view.set_viewport(1000., 800.);
        assert_eq!(view.scale, scale);
    }

    #[test]
    fn tile_covers_what_is_visible_within_the_picture() {
        let mut view = view();
        view.zoom_at_center(4.);
        let (visible, tile) = (view.visible(), view.tile());
        assert_eq!(visible.width, 1000. / view.scale);
        assert!(tile.contains(&visible));
        assert!(tile.x >= 0. && tile.x + tile.width <= 400.);
        assert!(tile.y >= 0. && tile.y + tile.height <= 200.);
    }
}
