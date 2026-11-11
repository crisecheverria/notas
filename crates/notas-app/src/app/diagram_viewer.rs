//! The full-window diagram viewer: click a diagram to zoom and pan it.
//!
//! The diagram is laid out naturally here, since panning makes room for wide
//! ones. While a gesture is under way the existing raster is simply scaled,
//! which is instant. Once it settles, the part on screen is drawn again at the
//! exact scale, so diagrams stay sharp at any zoom while memory use stays
//! bounded by the window's size rather than the zoom level.

use std::cell::Cell;
use std::rc::Rc;

use super::diagram_ui::release_image;
use super::*;
use crate::mermaid::{self, Palette};
use crate::zoom::{Rect, ZoomView};

const SETTLE: Duration = Duration::from_millis(150);
const BUTTON_ZOOM: f32 = 1.25;
const ARROW_PAN: f32 = 60.;
/// Zoom per line of a mouse wheel, and per pixel of a ⌘-scroll.
const WHEEL_ZOOM: f32 = 1.15;
const PIXEL_ZOOM: f32 = 1.005;
const DOUBLE_CLICK_ZOOM: f32 = 2.;
/// The raster of the whole diagram already looks sharp up to this scale.
const BASE_SHARP_UP_TO: f32 = 1.;

struct Tile {
    image: Arc<RenderImage>,
    region: Rect,
    scale: f32,
}

struct Loaded {
    svg: Arc<String>,
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
}

pub(super) struct DiagramViewer {
    palette: Palette,
    view: Option<ZoomView>,
    loaded: Option<Loaded>,
    error: Option<SharedString>,
    tile: Option<Tile>,
    /// Where the pointer last was while dragging.
    dragging: Option<Point<Pixels>>,
    /// The viewport's bounds, measured during layout.
    bounds: Rc<Cell<Bounds<Pixels>>>,
    _load: Task<()>,
    tile_task: Option<Task<()>>,
}

impl DiagramViewer {
    fn local(&self, position: Point<Pixels>) -> (f32, f32) {
        let origin = self.bounds.get().origin;
        (
            f32::from(position.x - origin.x),
            f32::from(position.y - origin.y),
        )
    }
}

fn draw_base(source: &str, palette: &Palette, renderer: &SvgRenderer) -> Result<Loaded, String> {
    let diagram = mermaid::render(source, None)?;
    let svg = mermaid::flatten(&diagram.svg, palette);
    let image = renderer
        .render_single_frame(svg.as_bytes(), 1.)
        .map_err(|error| error.to_string())?;
    Ok(Loaded {
        svg: Arc::new(svg),
        image,
        width: diagram.width,
        height: diagram.height,
    })
}

impl NotasApp {
    pub(super) fn open_diagram_viewer(&mut self, source: String, cx: &mut Context<Self>) {
        self.drop_diagram_viewer(cx);
        let palette = self.diagram_palette(cx);
        let renderer = cx.svg_renderer();
        let load = cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move { draw_base(&source, &palette, &renderer) })
                .await;
            this.update(cx, |this, cx| {
                let Some(viewer) = &mut this.diagram_viewer else {
                    return;
                };
                match loaded {
                    Ok(loaded) => {
                        viewer.view = Some(ZoomView::new(loaded.width, loaded.height));
                        viewer.loaded = Some(loaded);
                    }
                    Err(error) => viewer.error = Some(error.into()),
                }
                cx.notify();
            })
            .ok();
        });
        self.diagram_viewer = Some(DiagramViewer {
            palette,
            view: None,
            loaded: None,
            error: None,
            tile: None,
            dragging: None,
            bounds: Default::default(),
            _load: load,
            tile_task: None,
        });
        self.set_presence(modal::diagram_viewer, true, None, cx);
    }

    fn close_diagram_viewer(&mut self, cx: &mut Context<Self>) {
        self.set_presence(modal::diagram_viewer, false, None, cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(modal::POPUP_LINGER).await;
            this.update(cx, |this, cx| {
                if !this.diagram_viewer_popup.shown() {
                    this.drop_diagram_viewer(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn drop_diagram_viewer(&mut self, cx: &mut App) {
        if let Some(viewer) = self.diagram_viewer.take() {
            if let Some(loaded) = viewer.loaded {
                release_image(loaded.image, cx);
            }
            if let Some(tile) = viewer.tile {
                release_image(tile.image, cx);
            }
        }
    }

    /// Applies a change to the view, then arranges for a sharp tile.
    fn change_view(&mut self, change: impl FnOnce(&mut ZoomView), cx: &mut Context<Self>) {
        let Some(view) = self.diagram_viewer.as_mut().and_then(|v| v.view.as_mut()) else {
            return;
        };
        change(view);
        self.schedule_tile(cx);
        cx.notify();
    }

    fn schedule_tile(&mut self, cx: &mut Context<Self>) {
        let Some(viewer) = &mut self.diagram_viewer else {
            return;
        };
        let (Some(view), Some(loaded)) = (&viewer.view, &viewer.loaded) else {
            return;
        };
        if view.scale <= BASE_SHARP_UP_TO {
            viewer.tile_task = None;
            if let Some(tile) = viewer.tile.take() {
                release_image(tile.image, cx);
            }
            return;
        }
        let scale = view.scale;
        if viewer
            .tile
            .as_ref()
            .is_some_and(|t| t.scale == scale && t.region.contains(&view.visible()))
        {
            viewer.tile_task = None;
            return;
        }
        let region = view.tile();
        let svg = loaded.svg.clone();
        let background = viewer.palette.background;
        let renderer = cx.svg_renderer();
        viewer.tile_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let image = cx
                .background_spawn(async move {
                    let tile = mermaid::crop(&svg, &region, scale, background)?;
                    renderer.render_single_frame(tile.as_bytes(), 1.).ok()
                })
                .await;
            let Some(image) = image else { return };
            this.update(cx, |this, cx| {
                let Some(viewer) = &mut this.diagram_viewer else {
                    return;
                };
                let tile = Tile {
                    image,
                    region,
                    scale,
                };
                if let Some(old) = viewer.tile.replace(tile) {
                    release_image(old.image, cx);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Called for every keystroke ahead of normal dispatch. While the viewer
    /// is open nothing reaches the note behind it, except quitting the app.
    pub(super) fn diagram_viewer_key(
        &mut self,
        event: &KeystrokeEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.diagram_viewer_popup.shown() {
            return false;
        }
        let keystroke = &event.keystroke;
        match keystroke.key.as_str() {
            "q" if keystroke.modifiers.platform => return false,
            "escape" => self.close_diagram_viewer(cx),
            "=" | "+" => self.change_view(|v| v.zoom_at_center(BUTTON_ZOOM), cx),
            "-" => self.change_view(|v| v.zoom_at_center(1. / BUTTON_ZOOM), cx),
            "0" => self.change_view(ZoomView::fit, cx),
            "left" => self.change_view(|v| v.pan(ARROW_PAN, 0.), cx),
            "right" => self.change_view(|v| v.pan(-ARROW_PAN, 0.), cx),
            "up" => self.change_view(|v| v.pan(0., ARROW_PAN), cx),
            "down" => self.change_view(|v| v.pan(0., -ARROW_PAN), cx),
            _ => {}
        }
        true
    }

    fn on_viewer_scroll(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let Some(viewer) = &self.diagram_viewer else {
            return;
        };
        let at = viewer.local(event.position);
        let held = event.modifiers.platform || event.modifiers.control;
        match event.delta {
            ScrollDelta::Lines(lines) => {
                self.change_view(|v| v.zoom_at(at, WHEEL_ZOOM.powf(lines.y)), cx)
            }
            ScrollDelta::Pixels(pixels) if held => {
                let factor = PIXEL_ZOOM.powf(f32::from(pixels.y));
                self.change_view(|v| v.zoom_at(at, factor), cx)
            }
            ScrollDelta::Pixels(pixels) => {
                let (dx, dy) = (f32::from(pixels.x), f32::from(pixels.y));
                self.change_view(|v| v.pan(dx, dy), cx)
            }
        }
    }

    fn on_viewer_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(viewer) = &mut self.diagram_viewer else {
            return;
        };
        let Some(last) = viewer.dragging else { return };
        // The button may have been released outside the window.
        if !event.dragging() {
            viewer.dragging = None;
            cx.notify();
            return;
        }
        viewer.dragging = Some(event.position);
        let (dx, dy) = (
            f32::from(event.position.x - last.x),
            f32::from(event.position.y - last.y),
        );
        self.change_view(|v| v.pan(dx, dy), cx);
    }

    pub(super) fn render_diagram_viewer(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Layout measured the viewport last frame; a change there moves the view.
        if let Some(viewer) = &mut self.diagram_viewer {
            let size = viewer.bounds.get().size;
            let (width, height) = (f32::from(size.width), f32::from(size.height));
            if let Some(view) = &mut viewer.view
                && width > 0.
            {
                let before = *view;
                view.set_viewport(width, height);
                if *view != before {
                    self.schedule_tile(cx);
                }
            }
        }

        let viewer = self.diagram_viewer.as_ref()?;
        let shown = self.diagram_viewer_popup.shown();
        let theme = cx.theme().clone();
        let background = gpui_kit::rgb(viewer.palette.background);
        let bounds = viewer.bounds.clone();
        let probe = canvas(
            move |measured, window, _| {
                if bounds.get() != measured {
                    bounds.set(measured);
                    window.refresh();
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        let mut pictures = Vec::new();
        if let (Some(view), Some(loaded)) = (&viewer.view, &viewer.loaded) {
            let placed = |image: &Arc<RenderImage>, r: Rect| {
                img(ImageSource::Render(image.clone()))
                    .absolute()
                    .left(px(view.x + r.x * view.scale))
                    .top(px(view.y + r.y * view.scale))
                    .w(px(r.width * view.scale))
                    .h(px(r.height * view.scale))
                    .object_fit(ObjectFit::Fill)
            };
            let whole = Rect {
                x: 0.,
                y: 0.,
                width: loaded.width,
                height: loaded.height,
            };
            pictures.push(placed(&loaded.image, whole));
            if let Some(tile) = &viewer.tile {
                pictures.push(placed(&tile.image, tile.region));
            }
        }

        let zoom_button = |id: &'static str,
                           icon: IconName,
                           factor: f32,
                           cx: &mut Context<Self>| {
            Button::new(id).ghost().xsmall().icon(icon).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.change_view(|v| v.zoom_at_center(factor), cx)
                }),
            )
        };
        let percent = viewer
            .view
            .as_ref()
            .map(|view| format!("{:.0}%", view.scale * 100.))
            .unwrap_or_default();
        let toolbar = h_flex()
            .id("diagram-viewer-toolbar")
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .absolute()
            .bottom_4()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_full()
            .border_1()
            .border_color(theme.border.opacity(0.5))
            .bg(self.surface(Surface::List, cx))
            .shadow_lg()
            .text_xs()
            .child(
                div()
                    .px_2()
                    .text_color(theme.muted_foreground)
                    .child("Pinch or ⌘-scroll to zoom · drag to pan · esc to close"),
            )
            .child(zoom_button(
                "diagram-zoom-out",
                IconName::Minus,
                1. / BUTTON_ZOOM,
                cx,
            ))
            .child(
                div()
                    .w(px(44.))
                    .flex()
                    .justify_center()
                    .child(SharedString::from(percent)),
            )
            .child(zoom_button(
                "diagram-zoom-in",
                IconName::Plus,
                BUTTON_ZOOM,
                cx,
            ))
            .child(
                Button::new("diagram-fit")
                    .ghost()
                    .xsmall()
                    .label("Fit")
                    .on_click(cx.listener(|this, _, _, cx| this.change_view(ZoomView::fit, cx))),
            )
            .child(
                modal::close_button("diagram-viewer-close")
                    .on_click(cx.listener(|this, _, _, cx| this.close_diagram_viewer(cx))),
            );

        let surface = div()
            .id("diagram-viewer")
            .occlude()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .overflow_hidden()
            .bg(background)
            .text_color(theme.foreground)
            .cursor(if viewer.dragging.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .on_scroll_wheel(cx.listener(|this, event, _, cx| this.on_viewer_scroll(event, cx)))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| {
                let Some(viewer) = &this.diagram_viewer else {
                    return;
                };
                let at = viewer.local(event.position);
                this.change_view(|v| v.zoom_at(at, 1. + event.delta), cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if let Some(viewer) = &mut this.diagram_viewer {
                        viewer.dragging = Some(event.position);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event, _, cx| this.on_viewer_drag(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(viewer) = &mut this.diagram_viewer {
                        viewer.dragging = None;
                        cx.notify();
                    }
                }),
            )
            .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                if event.click_count() != 2 {
                    return;
                }
                let Some(viewer) = &this.diagram_viewer else {
                    return;
                };
                let at = viewer.local(event.position());
                let fitted = viewer.view.as_ref().is_some_and(ZoomView::is_fitted);
                this.change_view(
                    |v| {
                        if fitted {
                            v.zoom_at(at, DOUBLE_CLICK_ZOOM)
                        } else {
                            v.fit()
                        }
                    },
                    cx,
                );
            }))
            .child(probe)
            .children(pictures)
            .children(viewer.error.clone().map(|error| {
                div()
                    .absolute()
                    .top_1_2()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(error)
            }))
            .child(toolbar);
        Some(modal::backdrop_motion("diagram-viewer-motion", shown, surface).into_any_element())
    }
}
