//! The app in the background while the library's Organizer works (Anton
//! 08.12). Closing the main window then, when the user said so once on the
//! page: the window is hidden, the music stops and the device is let go, the
//! other windows close, and the process goes on with only the Organizer and a
//! tray icon that says how far it is. The tray (or starting the app again:
//! single_instance brings the hidden window forward) shows the window again;
//! once the Organizer has finished with no window shown, the process ends.

use std::time::Duration;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::Manager;

const TRAY: &str = "organizer";

/// How often the tray's words follow the work, and the window is looked at.
const EVERY: Duration = Duration::from_secs(3);

fn organizer() -> &'static std::sync::Arc<aura_core::library::organizer::Organizer> {
    &crate::library_commands::lib().organizer
}

/// "Organizer: 1 250 of 9 800 files · 310 sorted".
fn progress() -> String {
    let s = organizer().status();
    let n = |k: &str| s[k].as_u64().unwrap_or(0);
    let mut t = format!("Aura Engine · Organizer: {} of {} files", n("looked"), n("files"));
    if n("moved") > 0 {
        t.push_str(&format!(" · {} sorted", n("moved")));
    }
    t
}

fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    let _ = app.remove_tray_by_id(TRAY);
}

/// The console the program opened for itself (not a terminal the user had):
/// hidden with the window, it would stay in the taskbar on its own.
#[cfg(windows)]
fn hide_own_console() {
    use winapi::um::wincon::{GetConsoleProcessList, GetConsoleWindow};
    use winapi::um::winuser::{GetWindow, ShowWindow, GW_OWNER, SW_HIDE};
    unsafe {
        let hwnd = GetConsoleWindow();
        if hwnd.is_null() {
            return;
        }
        let mut pids = [0u32; 4];
        if GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) != 1 {
            return;
        }
        if GetWindow(hwnd, GW_OWNER).is_null() {
            ShowWindow(hwnd, SW_HIDE);
        }
    }
}

#[cfg(not(windows))]
fn hide_own_console() {}

/// To the background (the page asked: the Organizer works). Not working: quit.
#[tauri::command]
pub fn app_background(app: tauri::AppHandle) {
    if !organizer().running() {
        return crate::app_quit(app);
    }
    if let Some(w) = app.get_webview_window("main") {
        crate::window_state::closing(&w.as_ref().window());
        let _ = w.hide();
    }
    for (label, w) in app.webview_windows() {
        if label != "main" {
            let _ = w.close();
        }
    }
    aura_core::player::controller::get().stop_and_wait(crate::QUIT_STOP_WAIT);
    aura_core::player::input::shutdown();
    aura_core::player::output::restore_devices();
    aura_core::player::output::release_parked();
    hide_own_console();
    crate::aelog!("[APP] to the background: the Organizer goes on");
    if let Err(e) = tray(&app) {
        crate::aelog!("[APP] no tray icon ({e}); starting the app again shows the window");
    }
    let app2 = app.clone();
    let _ = std::thread::Builder::new().name("background".into()).spawn(move || loop {
        std::thread::sleep(EVERY);
        let shown = app2.get_webview_window("main").is_some_and(|w| w.is_visible().unwrap_or(true));
        if shown {
            let _ = app2.remove_tray_by_id(TRAY);
            return;
        }
        if !organizer().running() {
            crate::aelog!("[APP] the Organizer is done; quitting from the background");
            app2.exit(0);
            return;
        }
        if let Some(t) = app2.tray_by_id(TRAY) {
            let _ = t.set_tooltip(Some(progress()));
        }
    });
}

fn tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "org-open", "Open Aura Engine", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "org-quit", "Quit (the Organizer goes on at the next start)", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let mut b = TrayIconBuilder::with_id(TRAY).tooltip(progress()).menu(&menu).show_menu_on_left_click(false);
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone());
    }
    b.on_menu_event(|app, ev| match ev.id().as_ref() {
        "org-open" => show_main(app),
        "org-quit" => {
            // Paused, not stopped: the next start takes it up again.
            organizer().pause();
            crate::aelog!("[APP] quit from the tray");
            app.exit(0);
        }
        _ => {}
    })
    .on_tray_icon_event(|tray, ev| {
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
            show_main(tray.app_handle());
        }
    })
    .build(app)?;
    Ok(())
}
