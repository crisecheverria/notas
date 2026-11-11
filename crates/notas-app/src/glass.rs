//! Liquid Glass sidebar panel (macOS 26+).
//!
//! GPUI paints everything into one Metal layer, so AppKit's automatic Liquid
//! Glass adoption never reaches our views. Instead we put an `NSGlassEffectView`
//! behind that layer, sized to the sidebar, and let the sidebar draw
//! transparently over it. A solid view sits under the glass so the corner
//! wedges outside its rounded shape don't show the desktop. On older systems
//! the class does not exist and the window stays opaque.

use gpui_kit::*;

/// Corner radius of the floating sidebar panel, in points. The sidebar content
/// is clipped to the same radius.
pub const PANEL_RADIUS: f32 = 18.0;

/// Installs the glass panel and makes the window transparent. Returns whether
/// glass is active, so the UI knows to draw the floating sidebar.
pub fn install(window: &mut Window) -> bool {
    imp::install(window)
}

/// Places the glass panel over `bounds` (window coordinates, top-left origin).
/// `chrome` is the solid color (0xRRGGBB) shown in the corner wedges.
pub fn set_panel(bounds: Bounds<Pixels>, chrome: u32) {
    imp::set_panel(bounds, chrome)
}

/// Hides the glass panel, e.g. when the sidebar is collapsed.
pub fn hide_panel() {
    imp::hide_panel()
}

/// The system "Reduce motion" accessibility setting. GPUI does not read it
/// itself, so `main` copies it into `App::set_reduce_motion` at launch.
pub fn system_reduce_motion() -> bool {
    imp::system_reduce_motion()
}

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::RefCell;

    use gpui_kit::*;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyClass;
    use objc2_app_kit::{
        NSBox, NSBoxType, NSColor, NSGlassEffectView, NSTitlePosition, NSView, NSWindowOrderingMode,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::PANEL_RADIUS;

    struct Panel {
        backing: Retained<NSBox>,
        glass: Retained<NSGlassEffectView>,
        parent: Retained<NSView>,
    }

    thread_local! {
        static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
    }

    pub fn install(window: &mut Window) -> bool {
        if AnyClass::get(c"NSGlassEffectView").is_none() {
            eprintln!("glass: NSGlassEffectView class not found");
            return false;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            eprintln!("glass: not on main thread");
            return false;
        };
        let Ok(handle) = window.window_handle() else {
            eprintln!("glass: no window handle");
            return false;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            eprintln!("glass: not an AppKit handle");
            return false;
        };
        // SAFETY: the pointer is the window's live NSView, and we are on the main thread.
        let view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        // SAFETY: plain property read on a live view, main thread.
        let superview = unsafe { view.superview() };
        let Some(parent) = superview.or_else(|| view.window().and_then(|w| w.contentView())) else {
            eprintln!("glass: no parent view");
            return false;
        };

        let backing = NSBox::new(mtm);
        backing.setBoxType(NSBoxType::Custom);
        backing.setTitlePosition(NSTitlePosition::NoTitle);
        backing.setBorderWidth(0.0);
        backing.setCornerRadius(0.0);
        backing.setHidden(true);

        let glass = NSGlassEffectView::new(mtm);
        glass.setCornerRadius(PANEL_RADIUS as f64);
        glass.setHidden(true);

        // Backing first, glass above it, both below the GPUI view.
        parent.addSubview_positioned_relativeTo(&backing, NSWindowOrderingMode::Below, Some(view));
        parent.addSubview_positioned_relativeTo(
            &glass,
            NSWindowOrderingMode::Above,
            Some(&backing),
        );

        PANEL.with(|p| {
            *p.borrow_mut() = Some(Panel {
                backing,
                glass,
                parent,
            })
        });
        window.set_background_appearance(WindowBackgroundAppearance::Transparent);
        true
    }

    pub fn set_panel(bounds: Bounds<Pixels>, chrome: u32) {
        PANEL.with(|p| {
            let p = p.borrow();
            let Some(panel) = p.as_ref() else { return };
            let parent_height = panel.parent.bounds().size.height;
            // AppKit's origin is bottom-left, GPUI's is top-left.
            let frame = NSRect::new(
                NSPoint::new(
                    f32::from(bounds.origin.x) as f64,
                    parent_height
                        - (f32::from(bounds.origin.y) + f32::from(bounds.size.height)) as f64,
                ),
                NSSize::new(
                    f32::from(bounds.size.width) as f64,
                    f32::from(bounds.size.height) as f64,
                ),
            );
            let (r, g, b) = (
                ((chrome >> 16) & 0xff) as f64 / 255.0,
                ((chrome >> 8) & 0xff) as f64 / 255.0,
                (chrome & 0xff) as f64 / 255.0,
            );
            panel
                .backing
                .setFillColor(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0));
            panel.backing.setFrame(frame);
            panel.glass.setFrame(frame);
            panel.backing.setHidden(false);
            panel.glass.setHidden(false);
        });
    }

    pub fn system_reduce_motion() -> bool {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }

    pub fn hide_panel() {
        PANEL.with(|p| {
            if let Some(panel) = p.borrow().as_ref() {
                panel.backing.setHidden(true);
                panel.glass.setHidden(true);
            }
        });
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use gpui_kit::*;

    pub fn install(_window: &mut Window) -> bool {
        false
    }
    pub fn set_panel(_bounds: Bounds<Pixels>, _chrome: u32) {}
    pub fn hide_panel() {}
    pub fn system_reduce_motion() -> bool {
        false
    }
}
