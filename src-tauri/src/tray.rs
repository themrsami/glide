//! Glide's own menu for its icon beside the clock.

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

const WIDE: f64 = 200.0;
const TALL: f64 = 160.0;

/// Above the pointer, inside the part of the screen the taskbar leaves free.
pub fn show(app: &AppHandle) {
    let Ok(p) = app.cursor_position() else { return };
    let Some(m) = app.monitor_from_point(p.x, p.y).ok().flatten() else { return };
    let (k, r) = (m.scale_factor(), m.work_area());
    let (wide, tall) = ((WIDE * k) as i32, (TALL * k) as i32);
    let (left, top) = (r.position.x + 8, r.position.y + 8);
    let (right, bottom) = (left + r.size.width as i32 - 16, top + r.size.height as i32 - 16);
    let at = PhysicalPosition::new((p.x as i32).min(right - wide).max(left), (p.y as i32 - tall).min(bottom - tall).max(top));
    let app = app.clone();
    watch(app.clone());
    std::thread::spawn(move || {
        if let Some(w) = app.get_webview_window("tray") {
            let _ = w.set_position(at);
            let _ = app.emit_to("tray", "tray", ());
            let _ = w.show();
            let _ = w.set_focus();
            return;
        }
        // It shows itself once it is drawn.
        if let Ok(w) = WebviewWindowBuilder::new(&app, "tray", WebviewUrl::App("tray.html".into())).title("Glide menu").inner_size(WIDE, TALL).resizable(false).decorations(false).shadow(true).always_on_top(true).skip_taskbar(true).visible(false).build() {
            let _ = w.set_position(at);
        }
    });
}

/// Closes the menu on a click anywhere else, also when Windows did not give it the focus.
fn watch(app: AppHandle) {
    use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    std::thread::spawn(move || {
        let mut seen = false;
        for n in 0.. {
            std::thread::sleep(std::time::Duration::from_millis(50));
            let w = app.get_webview_window("tray").filter(|w| w.is_visible().unwrap_or(false));
            let Some(w) = w else {
                if seen || n > 100 {
                    return;
                }
                continue;
            };
            seen = true;
            let pressed = unsafe { GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 };
            let (Ok(p), Ok(at), Ok(s)) = (app.cursor_position(), w.outer_position(), w.outer_size()) else { return };
            let inside = p.x >= at.x as f64 && p.y >= at.y as f64 && p.x < at.x as f64 + s.width as f64 && p.y < at.y as f64 + s.height as f64;
            if pressed && !inside {
                let _ = w.hide();
                return;
            }
        }
    });
}

#[tauri::command(async)]
pub fn tray_pick(app: AppHandle, what: String) {
    if let Some(w) = app.get_webview_window("tray") {
        let _ = w.hide();
    }
    match what.as_str() {
        "open" => crate::files::open_window(&app, None),
        "copier" => crate::show(&app, false),
        "clips" => crate::clip::show(&app),
        "quit" => crate::quit(&app),
        _ => {}
    }
}