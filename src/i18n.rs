//! Minimal translation support for the native windows (Linux/Windows/
//! macOS): English and Traditional Chinese, picked once at startup from
//! the OS's own UI language. Only these two are supported so far -- an
//! unrecognized locale falls back to English rather than guessing.
//!
//! The phone-facing web page (`webapp/chat.html`) does its own,
//! independent translation from the *phone's* browser language
//! (`navigator.language`) instead of anything in this module: the phone
//! and desktop are different devices, so there's no reason their UI
//! languages should be tied together.

use std::sync::OnceLock;

// Every field here is read by *some* platform's window module, but no
// single platform build uses all of them (e.g. `history_empty` and
// `copy_to_clipboard_tooltip` are only read by the Linux GTK window's
// per-row history list). That makes an any-platform build legitimately
// warn about the fields the *other* platforms use -- not actual dead
// code, just cross-platform sharing of one struct.
#[allow(dead_code)]
pub struct Strings {
    pub connecting: &'static str,
    pub hint_scan: &'static str,
    pub button_new_code: &'static str,
    pub button_clear_history: &'static str,
    pub button_copy_last_message: &'static str,
    pub accessibility_needed: &'static str,
    pub button_open_accessibility: &'static str,
    pub status_connected: &'static str,
    pub hint_connected: &'static str,
    pub status_reconnecting: &'static str,
    pub hint_reconnecting: &'static str,
    pub status_waiting: &'static str,
    pub history_header: &'static str,
    pub history_empty: &'static str,
    pub copy_to_clipboard_tooltip: &'static str,
    pub menu_show: &'static str,
    pub menu_launch_at_login: &'static str,
    pub menu_quit: &'static str,
}

const EN: Strings = Strings {
    connecting: "Connecting…",
    hint_scan: "Use your phone on the same Wi-Fi.",
    button_new_code: "New code",
    button_clear_history: "Clear",
    button_copy_last_message: "Copy last",
    accessibility_needed: "Typing is off — grant Accessibility to type into other apps.",
    button_open_accessibility: "Open Accessibility settings",
    status_connected: "Connected",
    hint_connected: "Type or dictate on your phone.",
    status_reconnecting: "Reconnecting…",
    hint_reconnecting: "Waiting for your phone, or scan again.",
    status_waiting: "Scan to connect",
    history_header: "Recent messages",
    history_empty: "No messages yet",
    copy_to_clipboard_tooltip: "Copy to clipboard",
    menu_show: "Show PhoneInputConnect",
    menu_launch_at_login: "Launch at login",
    menu_quit: "Quit",
};

const ZH_HANT: Strings = Strings {
    connecting: "連線中…",
    hint_scan: "請使用同一 Wi-Fi 下的手機掃描。",
    button_new_code: "新代碼",
    button_clear_history: "清除",
    button_copy_last_message: "複製最新",
    accessibility_needed: "尚未開啟輸入 — 請授予「輔助使用」權限以輸入到其他 App。",
    button_open_accessibility: "開啟輔助使用設定",
    status_connected: "已連線",
    hint_connected: "在手機上輸入或口述文字。",
    status_reconnecting: "重新連線中…",
    hint_reconnecting: "正在等待手機自動重連，或重新掃描。",
    status_waiting: "掃描以連線",
    history_header: "最近訊息",
    history_empty: "尚無訊息",
    copy_to_clipboard_tooltip: "複製到剪貼簿",
    menu_show: "顯示 PhoneInputConnect",
    menu_launch_at_login: "開機時啟動",
    menu_quit: "結束",
};

/// The OS UI language can't change over the life of the process, and
/// every window-construction site needs this, so it's detected once and
/// cached rather than re-resolved per call.
pub fn strings() -> &'static Strings {
    static CACHE: OnceLock<&'static Strings> = OnceLock::new();
    CACHE.get_or_init(|| if is_traditional_chinese() { &ZH_HANT } else { &EN })
}

/// Traditional Chinese locales: Taiwan, Hong Kong, Macau, or an explicit
/// "Hant" script subtag. Simplified Chinese (`zh-CN`/`zh-Hans`/etc.) and
/// everything else falls back to English -- only these two languages are
/// supported so far.
fn is_traditional_chinese() -> bool {
    let Some(locale) = sys_locale::get_locale() else {
        return false;
    };
    let locale = locale.to_ascii_lowercase();
    locale.starts_with("zh-tw")
        || locale.starts_with("zh_tw")
        || locale.starts_with("zh-hk")
        || locale.starts_with("zh_hk")
        || locale.starts_with("zh-mo")
        || locale.starts_with("zh_mo")
        || locale.contains("hant")
}
