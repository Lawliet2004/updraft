//! The bar and the overlays as parts of the desktop, like its own panels. An
//! ordinary Wayland window cannot choose its place or stay on top, but a panel
//! can: it is above everything, takes the keyboard only when told to, and is in
//! no list of windows.

use gtk::{
    cairo::{RectangleInt, Region},
    gdk,
    glib::object::ObjectType,
    prelude::{GtkWindowExt, MonitorExt, WidgetExt},
};
use tauri::WebviewWindow;
use updraft_core::Rect;

/// The backend knows our panels by names like this one.
pub const BAR: &str = "updraft-bar";

// The numbers of gtk-layer-shell.h.
const LAYER_OVERLAY: i32 = 3;
const LEFT: i32 = 0;
const RIGHT: i32 = 1;
const TOP: i32 = 2;
const BOTTOM: i32 = 3;
const NO_KEYBOARD: i32 = 0;
const KEYBOARD_ON_DEMAND: i32 = 2;

/// The library has a Rust version, but for an older GTK binding than Tauri's.
mod c {
    use std::ffi::c_char;

    use gtk::{ffi::GtkWindow, gdk::ffi::GdkMonitor};

    #[link(name = "gtk-layer-shell")]
    unsafe extern "C" {
        pub fn gtk_layer_is_supported() -> i32;
        pub fn gtk_layer_is_layer_window(window: *mut GtkWindow) -> i32;
        pub fn gtk_layer_init_for_window(window: *mut GtkWindow);
        pub fn gtk_layer_set_namespace(window: *mut GtkWindow, name: *const c_char);
        pub fn gtk_layer_set_layer(window: *mut GtkWindow, layer: i32);
        pub fn gtk_layer_set_monitor(window: *mut GtkWindow, monitor: *mut GdkMonitor);
        pub fn gtk_layer_set_anchor(window: *mut GtkWindow, edge: i32, on: i32);
        pub fn gtk_layer_set_margin(window: *mut GtkWindow, edge: i32, size: i32);
        pub fn gtk_layer_set_exclusive_zone(window: *mut GtkWindow, zone: i32);
        pub fn gtk_layer_set_keyboard_mode(window: *mut GtkWindow, mode: i32);
    }
}

/// Runs `change` with the GTK window, on the thread that owns all windows.
fn with(window: &WebviewWindow, change: impl FnOnce(&gtk::ApplicationWindow) + Send + 'static) {
    let w = window.clone();
    let done = window.run_on_main_thread(move || match w.gtk_window() {
        Ok(gtk) => change(&gtk),
        Err(e) => tracing::warn!("a window is gone: {e}"),
    });
    if let Err(e) = done {
        tracing::warn!("a window could not be changed: {e}");
    }
}

/// Turns a window that was never shown into a panel.
fn attach(window: &gtk::ApplicationWindow, name: &std::ffi::CStr) {
    let raw = window.as_ptr().cast();
    // SAFETY: the window is alive, and this is the thread that owns it.
    if unsafe { c::gtk_layer_is_supported() == 0 || c::gtk_layer_is_layer_window(raw) != 0 } {
        return;
    }
    // The window library puts an invisible title bar there. With one, GTK
    // catches all clicks on the window, whatever we tell it.
    window.set_titlebar(None::<&gtk::Widget>);
    // SAFETY: as above.
    unsafe {
        c::gtk_layer_init_for_window(raw);
        c::gtk_layer_set_namespace(raw, name.as_ptr());
        c::gtk_layer_set_layer(raw, LAYER_OVERLAY);
        // Measured from the real edge, whatever other panels there are.
        c::gtk_layer_set_exclusive_zone(raw, -1);
        c::gtk_layer_set_keyboard_mode(raw, NO_KEYBOARD);
    }
}

fn put_on(window: &gtk::ApplicationWindow, monitor: Rect) {
    let Some(display) = gdk::Display::default() else { return };
    let mut all = (0..display.n_monitors()).filter_map(|i| display.monitor(i));
    let found = all.find(|m| (m.geometry().x(), m.geometry().y()) == (monitor.x, monitor.y));
    if let Some(m) = found {
        // SAFETY: both objects are alive, and this is the thread that owns them.
        unsafe { c::gtk_layer_set_monitor(window.as_ptr().cast(), m.as_ptr()) };
    }
}

/// The window is as small as it can be, and its content needs this much. GTK
/// never paints a panel whose own size already is the one that it asks for.
fn set_size(window: &gtk::ApplicationWindow, width: i32, height: i32) {
    window.set_size_request(width, height);
    window.set_default_size(1, 1);
    window.resize(1, 1);
}

pub fn make_bar(window: &WebviewWindow, width: i32, height: i32) {
    with(window, move |w| {
        attach(w, c"updraft-bar");
        let raw = w.as_ptr().cast();
        // SAFETY: as above.
        unsafe {
            c::gtk_layer_set_anchor(raw, TOP, 1);
            c::gtk_layer_set_anchor(raw, LEFT, 1);
        }
        set_size(w, width, height);
    });
}

/// Lets every click through to what is below, or catches them.
fn set_clicks(window: &gtk::ApplicationWindow, catch: bool) {
    let Some(surface) = window.window() else { return };
    let all = RectangleInt::new(0, 0, surface.width(), surface.height());
    let region = if catch { Region::create_rectangle(&all) } else { Region::create() };
    surface.input_shape_combine_region(&region, 0, 0);
    // The change is sent with the next picture.
    window.queue_draw();
}

pub fn catch_clicks(window: &WebviewWindow, catch: bool) {
    with(window, move |w| set_clicks(w, catch));
}

/// Covers the whole monitor. Clicks go through it from the very first moment.
pub fn cover(window: &WebviewWindow, monitor: Rect) {
    with(window, move |w| {
        if !w.is_visible() {
            // Runs before the surface is shown, and again if it is made anew.
            w.connect_realize(|w| set_clicks(w, false));
            w.connect_map(|w| set_clicks(w, false));
        }
        attach(w, c"updraft-overlay");
        put_on(w, monitor);
        for edge in [LEFT, RIGHT, TOP, BOTTOM] {
            // SAFETY: as above.
            unsafe { c::gtk_layer_set_anchor(w.as_ptr().cast(), edge, 1) };
        }
    });
}

/// `x` and `y` count from the corner of the monitor.
pub fn place(window: &WebviewWindow, monitor: Rect, x: i32, y: i32) {
    with(window, move |w| {
        put_on(w, monitor);
        let raw = w.as_ptr().cast();
        // SAFETY: as above.
        unsafe {
            c::gtk_layer_set_margin(raw, LEFT, x);
            c::gtk_layer_set_margin(raw, TOP, y);
        }
    });
}

pub fn resize(window: &WebviewWindow, width: i32, height: i32) {
    with(window, move |w| {
        set_size(w, width, height);
    });
}

pub fn keyboard(window: &WebviewWindow, on: bool) {
    let mode = if on { KEYBOARD_ON_DEMAND } else { NO_KEYBOARD };
    with(window, move |w| {
        // SAFETY: as above.
        unsafe { c::gtk_layer_set_keyboard_mode(w.as_ptr().cast(), mode) };
        if on && w.focused_widget().is_none() {
            // The page is the only widget that takes keys.
            w.child_focus(gtk::DirectionType::TabForward);
        }
    });
}
