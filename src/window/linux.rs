//! The primary UI on Linux: a native GTK4 window showing only the controls
//! relevant to the current state:
//! - Waiting / reconnecting: status header, QR code card, concise hint
//! - Connected (idle): status header + centered quiet prompt
//! - Connected (with messages): status header + message list with hover-copy
//!   and inline "Clear" action
//!
//! Closing this window quits the whole application, including the
//! pairing server.

use std::sync::Arc;

use base64::Engine;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Application, ApplicationWindow, Box as GtkBox, Button, CssProvider, Label, Orientation,
    Picture, ScrolledWindow, Separator,
};
use tokio::sync::broadcast;

use crate::server::PairingServer;

const APP_ID: &str = "org.phoneinputconnect.PhoneInputConnect";

/// Custom styling layered on top of whatever GTK theme is active. Kept to
/// properties supported since GTK 4.6 (this project's floor) and to
/// theme-provided named colors (`@theme_*`, `@borders`) so it looks native
/// across light and dark GTK themes. The QR card stays white regardless of
/// theme for reliable scanning.
const STYLE: &str = "
    .status-dot {
        min-width: 9px; min-height: 9px; border-radius: 50%;
        background-color: @theme_fg_color; opacity: 0.35;
    }
    .status-dot.connected { background-color: #2fa84f; opacity: 1; }
    .status-dot.waiting { background-color: @theme_fg_color; opacity: 0.35; }
    .status-dot.reconnecting { background-color: #d99a2b; opacity: 1; }
    .status-text { font-weight: 600; font-size: 1.04em; }
    .qr-card {
        background-color: #ffffff; border-radius: 14px; padding: 14px;
        box-shadow: 0 2px 10px rgba(0, 0, 0, 0.10);
    }
    .section-header { font-weight: 600; font-size: 0.88em; opacity: 0.65; }
    .quiet-action { font-size: 0.88em; opacity: 0.78; }
    .msg-bubble {
        background-color: @theme_base_color; border: 1px solid @borders;
        border-radius: 10px; padding: 8px 11px;
    }
";

/// Runs the GTK main loop on the calling thread until the window is closed.
pub fn run(runtime: Arc<tokio::runtime::Runtime>, server: Arc<PairingServer>) {
    let app = Application::builder().application_id(APP_ID).build();

    app.connect_activate(move |app| {
        build_window(app, &runtime, &server);
    });

    app.run();
}

struct Widgets {
    status_dot: GtkBox,
    status_label: Label,
    regenerate_button: Button,
    pairing_section: GtkBox,
    qr_card: GtkBox,
    qr_picture: Picture,
    hint_label: Label,
    separator: Separator,
    history_section: GtkBox,
    history_box: GtkBox,
}

fn build_window(app: &Application, runtime: &tokio::runtime::Runtime, server: &Arc<PairingServer>) {
    let s = crate::i18n::strings();

    let provider = CssProvider::new();
    provider.load_from_data(STYLE);
    gtk4::style_context_add_provider_for_display(
        &gtk4::gdk::Display::default().expect("no GDK display available"),
        &provider,
        gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    // --- Header bar: status indicator + quiet "New code" action ---------
    let status_dot = GtkBox::new(Orientation::Horizontal, 0);
    status_dot.add_css_class("status-dot");
    status_dot.add_css_class("waiting");
    status_dot.set_size_request(9, 9);
    status_dot.set_valign(gtk4::Align::Center);
    status_dot.set_halign(gtk4::Align::Center);

    let status_label = Label::new(Some(s.connecting));
    status_label.set_wrap(true);
    status_label.set_xalign(0.0);
    status_label.set_hexpand(true);
    status_label.add_css_class("status-text");

    let regenerate_button = Button::with_label(s.button_new_code);
    regenerate_button.add_css_class("quiet-action");
    regenerate_button.set_valign(gtk4::Align::Center);
    {
        let server = server.clone();
        regenerate_button.connect_clicked(move |_| {
            server.regenerate_token();
        });
    }

    let header_row = GtkBox::new(Orientation::Horizontal, 8);
    header_row.set_valign(gtk4::Align::Center);
    header_row.append(&status_dot);
    header_row.append(&status_label);
    header_row.append(&regenerate_button);

    // --- Pairing / ready section (QR hidden when connected; hint hidden
    //     once messages are visible) -------------------------------------
    let qr_picture = Picture::new();
    qr_picture.set_can_shrink(true);
    // Stay on GTK 4.6-compatible API (`set_content_fit` requires GTK 4.8).
    #[allow(deprecated)]
    qr_picture.set_keep_aspect_ratio(true);
    qr_picture.set_size_request(220, 220);

    let qr_card = GtkBox::new(Orientation::Vertical, 0);
    qr_card.set_halign(gtk4::Align::Center);
    qr_card.add_css_class("qr-card");
    qr_card.append(&qr_picture);

    let hint_label = Label::new(Some(s.hint_scan));
    hint_label.set_wrap(true);
    hint_label.set_justify(gtk4::Justification::Center);
    hint_label.add_css_class("dim-label");

    let pairing_section = GtkBox::new(Orientation::Vertical, 12);
    pairing_section.append(&qr_card);
    pairing_section.append(&hint_label);

    // Only shown when both QR and retained history are visible together.
    let separator = Separator::new(Orientation::Horizontal);
    separator.set_visible(false);

    // --- History section (hidden completely until messages arrive) ------
    let history_header = Label::new(Some(s.history_header));
    history_header.set_xalign(0.0);
    history_header.set_hexpand(true);
    history_header.set_valign(gtk4::Align::Center);
    history_header.add_css_class("section-header");

    let clear_history_button = Button::with_label(s.button_clear_history);
    clear_history_button.add_css_class("flat");
    clear_history_button.add_css_class("quiet-action");
    clear_history_button.set_valign(gtk4::Align::Center);
    {
        let server = server.clone();
        clear_history_button.connect_clicked(move |_| {
            server.clear_history();
        });
    }

    let history_header_row = GtkBox::new(Orientation::Horizontal, 8);
    history_header_row.append(&history_header);
    history_header_row.append(&clear_history_button);

    let history_box = GtkBox::new(Orientation::Vertical, 6);
    let history_scroller = ScrolledWindow::builder()
        .child(&history_box)
        .vexpand(true)
        // Ensures a usable log height and lets GTK grow the window once
        // the message log appears.
        .min_content_height(140)
        .build();

    let history_section = GtkBox::new(Orientation::Vertical, 8);
    history_section.set_vexpand(true);
    history_section.set_visible(false);
    history_section.append(&history_header_row);
    history_section.append(&history_scroller);

    let root = GtkBox::new(Orientation::Vertical, 14);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);
    root.append(&header_row);
    root.append(&pairing_section);
    root.append(&separator);
    root.append(&history_section);

    let window = ApplicationWindow::builder()
        .application(app)
        .title("PhoneInputConnect")
        .default_width(360)
        .default_height(430)
        .child(&root)
        .build();

    {
        let app = app.clone();
        window.connect_close_request(move |_| {
            app.quit();
            glib::Propagation::Proceed
        });
    }

    window.present();

    let widgets = Widgets {
        status_dot,
        status_label,
        regenerate_button,
        pairing_section,
        qr_card,
        qr_picture,
        hint_label,
        separator,
        history_section,
        history_box,
    };

    let (tx, rx) = async_channel::unbounded::<String>();
    {
        let updates = server.subscribe_dashboard();
        let initial = server.dashboard_snapshot();
        runtime.spawn(forward_updates(initial, updates, tx));
    }
    glib::spawn_future_local(async move {
        while let Ok(json) = rx.recv().await {
            apply_snapshot(&widgets, &json);
        }
    });
}

async fn forward_updates(
    initial: String,
    mut updates: broadcast::Receiver<String>,
    tx: async_channel::Sender<String>,
) {
    if tx.send(initial).await.is_err() {
        return;
    }
    loop {
        match updates.recv().await {
            Ok(json) => {
                if tx.send(json).await.is_err() {
                    break;
                }
            }
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        }
    }
}

fn set_status_dot_state(dot: &GtkBox, state: &str) {
    for other in ["connected", "waiting", "reconnecting"] {
        if other == state {
            dot.add_css_class(other);
        } else {
            dot.remove_css_class(other);
        }
    }
}

fn apply_snapshot(w: &Widgets, json: &str) {
    let s = crate::i18n::strings();
    let snapshot: serde_json::Value = match serde_json::from_str(json) {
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

    while let Some(child) = w.history_box.first_child() {
        w.history_box.remove(&child);
    }
    let mut has_history = false;
    if let Some(items) = snapshot.get("history").and_then(|v| v.as_array()) {
        for item in items {
            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                w.history_box.append(&build_history_row(text));
                has_history = true;
            }
        }
    }

    if connected {
        set_status_dot_state(&w.status_dot, "connected");
        w.status_label.set_label(s.status_connected);
        w.hint_label.set_label(s.hint_connected);
        w.regenerate_button.add_css_class("flat");
        w.qr_card.set_visible(false);
    } else {
        w.qr_card.set_visible(true);
        w.regenerate_button.remove_css_class("flat");
        if reconnecting {
            set_status_dot_state(&w.status_dot, "reconnecting");
            w.status_label.set_label(s.status_reconnecting);
            w.hint_label.set_label(s.hint_reconnecting);
        } else {
            set_status_dot_state(&w.status_dot, "waiting");
            w.status_label.set_label(s.status_waiting);
            w.hint_label.set_label(s.hint_scan);
        }
        set_qr_image(&w.qr_picture, &snapshot);
    }

    // Hide the connected hint once messages are already on screen, and hide
    // the entire pairing wrapper when neither QR nor hint is shown.
    let show_hint = !(connected && has_history);
    let show_pairing = !connected || show_hint;
    w.hint_label.set_visible(show_hint);
    w.pairing_section.set_visible(show_pairing);

    // Center the calm waiting/connected stage when history isn't occupying
    // the lower half of the window.
    w.pairing_section.set_vexpand(!has_history);
    w.pairing_section.set_valign(if has_history {
        gtk4::Align::Fill
    } else {
        gtk4::Align::Center
    });

    w.separator.set_visible(!connected && has_history);
    w.history_section.set_visible(has_history);
}

/// One history entry, styled like a quiet card, plus a copy-to-clipboard
/// button that only appears on hover.
fn build_history_row(text: &str) -> GtkBox {
    let row = GtkBox::new(Orientation::Horizontal, 6);
    row.add_css_class("msg-bubble");

    let label = Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_wrap(true);
    label.set_hexpand(true);

    let copy_button = Button::from_icon_name("edit-copy-symbolic");
    copy_button.set_tooltip_text(Some(crate::i18n::strings().copy_to_clipboard_tooltip));
    copy_button.add_css_class("flat");
    copy_button.set_visible(false);
    {
        let text = text.to_string();
        copy_button.connect_clicked(move |button| {
            button.clipboard().set_text(&text);
        });
    }

    row.append(&label);
    row.append(&copy_button);

    let hover = gtk4::EventControllerMotion::new();
    {
        let copy_button = copy_button.clone();
        hover.connect_enter(move |_, _, _| copy_button.set_visible(true));
    }
    {
        let copy_button = copy_button.clone();
        hover.connect_leave(move |_| copy_button.set_visible(false));
    }
    row.add_controller(hover);

    row
}

fn set_qr_image(qr_picture: &Picture, snapshot: &serde_json::Value) {
    let Some(data_uri) = snapshot.get("qr_data_uri").and_then(|v| v.as_str()) else {
        return;
    };
    let Some(b64) = data_uri.strip_prefix("data:image/png;base64,") else {
        return;
    };
    let Ok(png_bytes) = base64::engine::general_purpose::STANDARD.decode(b64) else {
        return;
    };
    let bytes = glib::Bytes::from_owned(png_bytes);
    match gtk4::gdk::Texture::from_bytes(&bytes) {
        Ok(texture) => qr_picture.set_paintable(Some(&texture)),
        Err(err) => log::warn!("Failed to decode the QR code image: {err}"),
    }
}
