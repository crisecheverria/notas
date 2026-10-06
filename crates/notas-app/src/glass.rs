//! Liquid Glass backdrop for the window (macOS 26+).
//!
//! GPUI paints everything into one Metal layer, so AppKit's automatic Liquid
//! Glass adoption never reaches our views. Instead we put an `NSGlassEffectView`
//! behind that layer and let the sidebar and note list draw transparently over
//! it. On older systems the class does not exist and the window stays opaque.

use gpui_kit::*;

/// Installs the glass backdrop and makes the window transparent. Returns
/// whether glass is active, so the UI knows to draw translucent panels.
#[cfg(target_os = "macos")]
pub fn install(window: &mut Window) -> bool {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyClass;
    use objc2_app_kit::{NSAutoresizingMaskOptions, NSGlassEffectView, NSView, NSWindowOrderingMode};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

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

    let glass: Retained<NSGlassEffectView> = NSGlassEffectView::new(mtm);
    glass.setFrame(parent.bounds());
    glass.setAutoresizingMask(
        NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable,
    );
    parent.addSubview_positioned_relativeTo(&glass, NSWindowOrderingMode::Below, Some(view));

    window.set_background_appearance(WindowBackgroundAppearance::Transparent);
    true
}

#[cfg(not(target_os = "macos"))]
pub fn install(_window: &mut Window) -> bool {
    false
}
