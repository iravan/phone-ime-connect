//! The primary UI on Windows: a native `native-windows-gui` (Win32)
//! window showing only the controls relevant to the current state:
//! - Waiting / reconnecting: status, QR code, concise hint, "New code"
//! - Connected (idle): compact status bar + concise hint + "New code"
//! - Connected (with messages): status bar + scrollable message history +
//!   "Copy last" / "Clear"
//!
//! Hidden sections collapse completely and the window adapts its height
//! cleanly, keeping the desktop footprint minimal and focused on whatever
//! is active right now.
//!
//! A notification-area (system tray) icon sits alongside the window with a
//! "Show", a checkable "Launch at login", and a "Quit" item. Closing the
//! window hides it to the tray and keeps the pairing server running; "Quit"
//! in the tray menu is what actually exits.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use base64::Engine;
use native_windows_gui as nwg;
use tokio::sync::broadcast;

use crate::server::PairingServer;

/// Prefixed onto the status line as a layout-free stand-in for the colored
/// status dot the Linux window draws as a separate widget (`nwg::Label`
/// has no runtime-settable text color).
const DOT_CONNECTED: &str = "●";
const DOT_WAITING: &str = "○";
const DOT_RECONNECTING: &str = "◐";

const WIN_W: u32 = 360;
const PAD: i32 = 20;
const CW: u32 = WIN_W - (PAD as u32) * 2;
const QR_BOX: u32 = 284;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutMode {
    PairingEmpty,
    ConnectedEmpty,
    ConnectedWithHistory,
    PairingWithHistory,
}

struct App {
    window: nwg::Window,
    // GDI resources: the controls that use these only borrow the handle, so
    // they must outlive the window.
    icon: nwg::Icon,
    status_font: nwg::Font,
    body_font: nwg::Font,
    subtle_font: nwg::Font,
    status_label: nwg::Label,
    regenerate_button: nwg::Button,
    qr_frame: nwg::ImageFrame,
    qr_bitmap: RefCell<Option<nwg::Bitmap>>,
    hint_label: nwg::Label,
    history_header: nwg::Label,
    history_box: nwg::TextBox,
    copy_last_button: nwg::Button,
    clear_history_button: nwg::Button,
    notice: nwg::Notice,
    // Notification-area tray icon + popup menu ("Show", checkable
    // "Launch at login", "Quit"). Closing the window hides it to the tray.
    tray: nwg::TrayNotification,
    tray_menu: nwg::Menu,
    tray_show: nwg::MenuItem,
    tray_sep1: nwg::MenuSeparator,
    tray_autostart: nwg::MenuItem,
    tray_sep2: nwg::MenuSeparator,
    tray_quit: nwg::MenuItem,
    last_mode: Cell<Option<LayoutMode>>,
    server: Arc<PairingServer>,
    // Written from the Tokio runtime's worker threads, read only from the
    // UI thread in response to `notice` firing.
    latest_snapshot: Arc<Mutex<String>>,
}

/// Runs the Win32 message loop on the calling thread until "Quit" is chosen
/// from the tray menu.
pub fn run(runtime: Arc<tokio::runtime::Runtime>, server: Arc<PairingServer>) {
    let s = crate::i18n::strings();

    nwg::init().expect("failed to initialize native-windows-gui");
    let _ = nwg::Font::set_global_family("Segoe UI");

    let mut icon = nwg::Icon::default();
    nwg::Icon::builder()
        .source_bin(Some(include_bytes!("../../assets/icon-256.png")))
        .size(Some((32, 32)))
        .build(&mut icon)
        .expect("failed to build the app icon");

    let mut status_font = nwg::Font::default();
    nwg::Font::builder()
        .family("Segoe UI")
        .size(19)
        .weight(600)
        .build(&mut status_font)
        .expect("failed to build the status font");

    let mut body_font = nwg::Font::default();
    nwg::Font::builder()
        .family("Segoe UI")
        .size(15)
        .build(&mut body_font)
        .expect("failed to build the body font");

    let mut subtle_font = nwg::Font::default();
    nwg::Font::builder()
        .family("Segoe UI")
        .size(13)
        .build(&mut subtle_font)
        .expect("failed to build the subtle font");

    let mut app = App {
        window: Default::default(),
        icon,
        status_font,
        body_font,
        subtle_font,
        status_label: Default::default(),
        regenerate_button: Default::default(),
        qr_frame: Default::default(),
        qr_bitmap: RefCell::new(None),
        hint_label: Default::default(),
        history_header: Default::default(),
        history_box: Default::default(),
        copy_last_button: Default::default(),
        clear_history_button: Default::default(),
        notice: Default::default(),
        tray: Default::default(),
        tray_menu: Default::default(),
        tray_show: Default::default(),
        tray_sep1: Default::default(),
        tray_autostart: Default::default(),
        tray_sep2: Default::default(),
        tray_quit: Default::default(),
        last_mode: Cell::new(None),
        server: server.clone(),
        latest_snapshot: Arc::new(Mutex::new(String::new())),
    };

    nwg::Window::builder()
        .flags(nwg::WindowFlags::WINDOW | nwg::WindowFlags::MINIMIZE_BOX | nwg::WindowFlags::VISIBLE)
        .size((WIN_W as i32, 412))
        .center(true)
        .icon(Some(&app.icon))
        .title("PhoneInputConnect")
        .build(&mut app.window)
        .expect("failed to build the main window");

    nwg::Label::builder()
        .text(s.connecting)
        .font(Some(&app.status_font))
        .parent(&app.window)
        .build(&mut app.status_label)
        .expect("failed to build the status label");

    nwg::Button::builder()
        .text(s.button_new_code)
        .font(Some(&app.subtle_font))
        .parent(&app.window)
        .build(&mut app.regenerate_button)
        .expect("failed to build the regenerate button");

    nwg::ImageFrame::builder()
        // White card surface behind the QR bitmap (which renders ~246-270px
        // natively via `SS_CENTERIMAGE` without scaling) so it reads cleanly
        // against the Win32 window background and never clips.
        .size((QR_BOX as i32, QR_BOX as i32))
        .background_color(Some([255, 255, 255]))
        .parent(&app.window)
        .build(&mut app.qr_frame)
        .expect("failed to build the QR image frame");

    nwg::Label::builder()
        .text(s.hint_scan)
        .font(Some(&app.subtle_font))
        .h_align(nwg::HTextAlign::Center)
        .parent(&app.window)
        .build(&mut app.hint_label)
        .expect("failed to build the hint label");

    nwg::Label::builder()
        .text(s.history_header)
        .font(Some(&app.subtle_font))
        .flags(nwg::LabelFlags::NONE)
        .parent(&app.window)
        .build(&mut app.history_header)
        .expect("failed to build the history header");

    nwg::TextBox::builder()
        .readonly(true)
        .flags(nwg::TextBoxFlags::VSCROLL | nwg::TextBoxFlags::AUTOVSCROLL)
        .font(Some(&app.body_font))
        .parent(&app.window)
        .build(&mut app.history_box)
        .expect("failed to build the history text box");

    nwg::Button::builder()
        .text(s.button_copy_last_message)
        .font(Some(&app.body_font))
        .flags(nwg::ButtonFlags::NONE)
        .parent(&app.window)
        .build(&mut app.copy_last_button)
        .expect("failed to build the copy-last-message button");

    nwg::Button::builder()
        .text(s.button_clear_history)
        .font(Some(&app.body_font))
        .flags(nwg::ButtonFlags::NONE)
        .parent(&app.window)
        .build(&mut app.clear_history_button)
        .expect("failed to build the clear-history button");

    nwg::Notice::builder()
        .parent(&app.window)
        .build(&mut app.notice)
        .expect("failed to build the update notice");

    // Tray icon plus its popup menu.
    nwg::TrayNotification::builder()
        .parent(&app.window)
        .icon(Some(&app.icon))
        .tip(Some("PhoneInputConnect"))
        .build(&mut app.tray)
        .expect("failed to build the tray icon");

    nwg::Menu::builder()
        .popup(true)
        .parent(&app.window)
        .build(&mut app.tray_menu)
        .expect("failed to build the tray menu");

    nwg::MenuItem::builder()
        .text(s.menu_show)
        .parent(&app.tray_menu)
        .build(&mut app.tray_show)
        .expect("failed to build the tray show item");

    nwg::MenuSeparator::builder()
        .parent(&app.tray_menu)
        .build(&mut app.tray_sep1)
        .expect("failed to build a tray menu separator");

    nwg::MenuItem::builder()
        .text(s.menu_launch_at_login)
        .check(crate::autostart::is_enabled())
        .parent(&app.tray_menu)
        .build(&mut app.tray_autostart)
        .expect("failed to build the tray launch-at-login item");

    nwg::MenuSeparator::builder()
        .parent(&app.tray_menu)
        .build(&mut app.tray_sep2)
        .expect("failed to build a tray menu separator");

    nwg::MenuItem::builder()
        .text(s.menu_quit)
        .parent(&app.tray_menu)
        .build(&mut app.tray_quit)
        .expect("failed to build the tray quit item");

    let app = Rc::new(app);

    {
        let latest = app.latest_snapshot.clone();
        *latest.lock().unwrap() = server.dashboard_snapshot();
        let mut updates = server.subscribe_dashboard();
        let notice_sender = app.notice.sender();
        runtime.spawn(async move {
            loop {
                match updates.recv().await {
                    Ok(json) => {
                        *latest.lock().unwrap() = json;
                        notice_sender.notice();
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    // Paint the initial snapshot directly (before the event handler is bound).
    render_snapshot(&app);

    let weak_app = Rc::downgrade(&app);
    let handler =
        nwg::full_bind_event_handler(&app.window.handle, move |evt, evt_data, handle| {
            let Some(app) = weak_app.upgrade() else {
                return;
            };
            match evt {
                // Closing the window hides it to the tray rather than
                // quitting; "Quit" in the tray menu is what actually exits.
                nwg::Event::OnWindowClose if handle == app.window => {
                    if let nwg::EventData::OnWindowClose(data) = evt_data {
                        data.close(false);
                    }
                    app.window.set_visible(false);
                }
                nwg::Event::OnContextMenu if handle == app.tray => {
                    let (x, y) = nwg::GlobalCursor::position();
                    app.tray_menu.popup(x, y);
                }
                nwg::Event::OnMousePress(nwg::MousePressEvent::MousePressLeftUp)
                    if handle == app.tray =>
                {
                    show_window(&app);
                }
                nwg::Event::OnMenuItemSelected => {
                    if handle == app.tray_show {
                        show_window(&app);
                    } else if handle == app.tray_autostart {
                        let took = crate::autostart::set_enabled(!app.tray_autostart.checked());
                        app.tray_autostart.set_checked(took);
                    } else if handle == app.tray_quit {
                        nwg::stop_thread_dispatch();
                    }
                }
                nwg::Event::OnButtonClick => {
                    if handle == app.regenerate_button {
                        app.server.regenerate_token();
                    } else if handle == app.copy_last_button {
                        copy_last_message(&app);
                    } else if handle == app.clear_history_button {
                        app.server.clear_history();
                    }
                }
                nwg::Event::OnNotice if handle == app.notice => {
                    render_snapshot(&app);
                }
                _ => {}
            }
        });

    nwg::dispatch_thread_events();
    nwg::unbind_event_handler(&handler);
}

/// Un-hides and re-focuses the window (from the tray icon or its "Show" item).
fn show_window(app: &App) {
    app.window.set_visible(true);
    app.window.restore();
    app.window.set_focus();
}

fn render_snapshot(app: &App) {
    let s = crate::i18n::strings();
    let json = app.latest_snapshot.lock().unwrap().clone();
    let snapshot: serde_json::Value = match serde_json::from_str(&json) {
        Ok(v) => v,
        Err(_) => return,
    };

    let connected = snapshot
        .get("connected")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let reconnecting = snapshot
        .get("reconnecting")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    if connected {
        app.status_label
            .set_text(&format!("{DOT_CONNECTED}  {}", s.status_connected));
        app.hint_label.set_text(s.hint_connected);
    } else {
        if reconnecting {
            app.status_label
                .set_text(&format!("{DOT_RECONNECTING}  {}", s.status_reconnecting));
            app.hint_label.set_text(s.hint_reconnecting);
        } else {
            app.status_label
                .set_text(&format!("{DOT_WAITING}  {}", s.status_waiting));
            app.hint_label.set_text(s.hint_scan);
        }
        set_qr_image(app, &snapshot);
    }

    let mut history_text = String::new();
    let mut has_history = false;
    if let Some(items) = snapshot.get("history").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                if has_history {
                    history_text.push_str("\r\n\r\n");
                }
                history_text.push_str(text);
                has_history = true;
            }
        }
    }
    app.history_box.set_text(&history_text);
    if has_history {
        app.history_box.scroll_lastline();
    }

    let mode = match (connected, has_history) {
        (false, false) => LayoutMode::PairingEmpty,
        (true, false) => LayoutMode::ConnectedEmpty,
        (true, true) => LayoutMode::ConnectedWithHistory,
        (false, true) => LayoutMode::PairingWithHistory,
    };
    apply_layout(app, mode);
}

/// Positions only the active controls for `mode`, hides everything unrelated,
/// and adapts the window height when `mode` changes so hidden sections leave
/// zero empty space behind.
fn apply_layout(app: &App, mode: LayoutMode) {
    let show_qr = matches!(mode, LayoutMode::PairingEmpty | LayoutMode::PairingWithHistory);
    let show_hint = !matches!(mode, LayoutMode::ConnectedWithHistory);
    let show_history = matches!(
        mode,
        LayoutMode::ConnectedWithHistory | LayoutMode::PairingWithHistory
    );

    // Top bar: status on the left, compact "New code" on the right.
    let btn_w: u32 = 96;
    let btn_h: u32 = 28;
    let status_w: u32 = CW - btn_w - 8;
    app.status_label.set_position(PAD, 18);
    app.status_label.set_size(status_w, 28);
    app.regenerate_button
        .set_position(PAD + (CW - btn_w) as i32, 18);
    app.regenerate_button.set_size(btn_w, btn_h);

    let mut y: i32 = 60;

    if show_qr {
        let qr_x = ((WIN_W - QR_BOX) / 2) as i32;
        app.qr_frame.set_position(qr_x, y);
        app.qr_frame.set_size(QR_BOX, QR_BOX);
        y += QR_BOX as i32 + 12;
    }

    if show_hint {
        let hint_h: u32 = if show_qr { 34 } else { 26 };
        app.hint_label.set_position(PAD, y);
        app.hint_label.set_size(CW, hint_h);
        y += hint_h as i32 + 14;
    }

    if show_history {
        if show_qr {
            y += 4;
        }
        app.history_header.set_position(PAD, y);
        app.history_header.set_size(CW, 20);
        y += 24;

        let box_h: u32 = if show_qr { 116 } else { 248 };
        app.history_box.set_position(PAD, y);
        app.history_box.set_size(CW, box_h);
        y += box_h as i32 + 12;

        let gap: u32 = 10;
        let half_w: u32 = (CW - gap) / 2;
        let action_h: u32 = 32;
        app.copy_last_button.set_position(PAD, y);
        app.copy_last_button.set_size(half_w, action_h);
        app.clear_history_button
            .set_position(PAD + (half_w + gap) as i32, y);
        app.clear_history_button.set_size(CW - half_w - gap, action_h);
        y += action_h as i32 + 18;
    } else {
        y += 8;
    }

    app.qr_frame.set_visible(show_qr);
    app.hint_label.set_visible(show_hint);
    app.history_header.set_visible(show_history);
    app.history_box.set_visible(show_history);
    app.copy_last_button.set_visible(show_history);
    app.clear_history_button.set_visible(show_history);

    if app.last_mode.get() != Some(mode) {
        app.last_mode.set(Some(mode));
        app.window.set_size(WIN_W, y as u32);
    }
    app.window.invalidate();
}

fn set_qr_image(app: &App, snapshot: &serde_json::Value) {
    let Some(data_uri) = snapshot.get("qr_data_uri").and_then(|v| v.as_str()) else {
        return;
    };
    let Some(b64) = data_uri.strip_prefix("data:image/png;base64,") else {
        return;
    };
    let Ok(png_bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return;
    };

    let mut bitmap = nwg::Bitmap::default();
    let built = nwg::Bitmap::builder()
        .source_bin(Some(&png_bytes))
        .build(&mut bitmap);
    match built {
        Ok(()) => {
            app.qr_frame.set_bitmap(Some(&bitmap));
            *app.qr_bitmap.borrow_mut() = Some(bitmap);
        }
        Err(err) => log::warn!("Failed to decode the QR code image: {err}"),
    }
}

fn copy_last_message(app: &App) {
    let json = app.latest_snapshot.lock().unwrap().clone();
    let snapshot: serde_json::Value = match serde_json::from_str(&json) {
        Ok(v) => v,
        Err(_) => return,
    };
    let Some(text) = snapshot
        .get("history")
        .and_then(|v| v.as_array())
        .and_then(|items| items.last())
        .and_then(|item| item.get("text"))
        .and_then(|v| v.as_str())
    else {
        return;
    };
    match arboard::Clipboard::new() {
        Ok(mut clipboard) => {
            if let Err(err) = clipboard.set_text(text.to_string()) {
                log::warn!("Failed to copy the message to the clipboard: {err}");
            }
        }
        Err(err) => log::warn!("Failed to access the clipboard: {err}"),
    }
}
