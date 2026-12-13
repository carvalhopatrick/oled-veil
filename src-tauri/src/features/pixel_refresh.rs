use crate::config::{AlertStyle, AppConfig, RuntimeState};
use crate::overlay::{Win32Cmd, Win32Event, Win32Handle};
use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::CreateSolidBrush;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, RegisterClassExW,
    SetWindowLongPtrW, ShowWindow, BS_PUSHBUTTON, GWLP_USERDATA, HMENU, SW_SHOWNORMAL, WM_COMMAND,
    WM_DESTROY, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_EX_TOPMOST, WS_POPUP, WS_SYSMENU,
    WS_VISIBLE,
};

const AUMID: &str = "OledVeil.App";
const POPUP_CLASS: PCWSTR = w!("OledVeilPixelRefreshPopup");
const BTN_MARK_ID: usize = 1001;
const BTN_DISMISS_ID: usize = 1002;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PixelRefreshStatus {
    Normal,
    Warning,
    Overdue,
}

#[derive(Debug, Default)]
pub struct PixelRefreshTracker {
    reminded_this_cycle: bool,
    last_flush_ms: u64,
}

impl PixelRefreshTracker {
    pub fn threshold_ms(cfg: &AppConfig) -> u64 {
        let secs = (cfg.oled_care.pixel_refresh_days as u64) * 86_400
            + (cfg.oled_care.pixel_refresh_hours as u64) * 3_600
            + (cfg.oled_care.pixel_refresh_minutes as u64) * 60;
        secs.max(60) * 1000
    }

    pub fn status(&self, cfg: &AppConfig, state: &RuntimeState) -> (PixelRefreshStatus, f32) {
        let thresh = Self::threshold_ms(cfg) as f32;
        let pct = (state.active_ms_since_pixel_refresh as f32 / thresh) * 100.0;
        let status = if pct >= 100.0 {
            PixelRefreshStatus::Overdue
        } else if pct >= 85.0 {
            PixelRefreshStatus::Warning
        } else {
            PixelRefreshStatus::Normal
        };
        (status, pct.min(999.0))
    }

    pub fn format_elapsed(state: &RuntimeState) -> String {
        let total_sec = state.active_ms_since_pixel_refresh / 1000;
        let days = total_sec / 86_400;
        let hours = (total_sec % 86_400) / 3600;
        let mins = (total_sec % 3600) / 60;
        if days > 0 {
            format!("{}d {}h {}m", days, hours, mins)
        } else {
            format!("{}h {}m", hours, mins)
        }
    }

    /// Increments active screen-on time ONLY when session unlocked, display power ON,
    /// and at least one protected monitor is awake and not fully dimmed/blacked-out.
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        delta_ms: u64,
        cfg: &AppConfig,
        state: &mut RuntimeState,
        session_locked: bool,
        display_power_on: bool,
        any_protected_awake_and_unblacked: bool,
        now_ms: u64,
        win32: &Win32Handle,
    ) -> bool {
        if !cfg.oled_care.pixel_refresh_enabled {
            return false;
        }

        if !session_locked && display_power_on && any_protected_awake_and_unblacked {
            state.active_ms_since_pixel_refresh =
                state.active_ms_since_pixel_refresh.saturating_add(delta_ms);
        }

        let (status, _) = self.status(cfg, state);
        if status == PixelRefreshStatus::Overdue && !self.reminded_this_cycle {
            self.reminded_this_cycle = true;
            let label = Self::format_elapsed(state);
            match cfg.oled_care.pixel_refresh_alert_style {
                AlertStyle::Toast => {
                    send_silent_toast(&label);
                }
                AlertStyle::Popup => {
                    win32.send(Win32Cmd::ShowPixelRefreshPopup {
                        elapsed_label: label,
                    });
                }
            }
        }

        if now_ms.saturating_sub(self.last_flush_ms) >= 60_000 {
            self.last_flush_ms = now_ms;
            return true; // signal caller to flush state.toml
        }
        false
    }

    pub fn on_session_unlock(&mut self) {
        self.reminded_this_cycle = false;
    }

    pub fn mark_refreshed(&mut self, state: &mut RuntimeState) {
        state.active_ms_since_pixel_refresh = 0;
        state.last_pixel_refresh_utc = chrono::Utc::now().to_rfc3339();
        self.reminded_this_cycle = false;
    }

    pub fn trigger_test(&self, cfg: &AppConfig, state: &RuntimeState, win32: &Win32Handle) {
        let label = Self::format_elapsed(state);
        match cfg.oled_care.pixel_refresh_alert_style {
            AlertStyle::Toast => {
                send_silent_toast(&label);
            }
            AlertStyle::Popup => {
                win32.send(Win32Cmd::ShowPixelRefreshPopup {
                    elapsed_label: label,
                });
            }
        }
    }
}

fn ensure_aumid_registered() {
    unsafe {
        let subkey = w!("Software\\Classes\\AppUserModelId\\OledVeil.App");
        let mut hkey = windows::Win32::System::Registry::HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_ok()
        {
            let name = "OLED Veil";
            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes =
                std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let _ = RegSetValueExW(hkey, w!("DisplayName"), 0, REG_SZ, Some(bytes));
            let _ = windows::Win32::System::Registry::RegCloseKey(hkey);
        }
    }
}

fn send_silent_toast(elapsed_label: &str) {
    ensure_aumid_registered();
    let xml_str = format!(
        r#"<toast>
  <visual>
    <binding template="ToastGeneric">
      <text>OLED Pixel Refresh Recommended</text>
      <text>Active protected screen time: {elapsed_label}. Run your display's pixel refresh cycle when convenient.</text>
    </binding>
  </visual>
  <audio silent="true"/>
</toast>"#
    );
    let Ok(doc) = XmlDocument::new() else {
        return;
    };
    if doc.LoadXml(&HSTRING::from(xml_str)).is_err() {
        return;
    }
    let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
        return;
    };
    if let Ok(notifier) = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)) {
        let _ = notifier.Show(&toast);
    }
}

pub unsafe fn show_native_popup(elapsed_label: &str, evt_tx: Sender<Win32Event>) {
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(popup_wnd_proc),
        hInstance: hinst.into(),
        hbrBackground: CreateSolidBrush(COLORREF(0x0020_1815)),
        lpszClassName: POPUP_CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);

    let tx_box = Box::new(evt_tx);
    let tx_ptr = Box::into_raw(tx_box);

    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST,
        POPUP_CLASS,
        w!("OLED Veil — Pixel Refresh Due"),
        WS_POPUP | WS_CAPTION | WS_SYSMENU,
        100,
        100,
        420,
        150,
        None,
        None,
        hinst,
        Some(tx_ptr as *const c_void),
    );
    let Ok(hwnd) = hwnd else {
        drop(Box::from_raw(tx_ptr));
        return;
    };

    SetWindowLongPtrW(hwnd, GWLP_USERDATA, tx_ptr as isize);

    let msg_wide: Vec<u16> = format!(
        "Active OLED screen time: {elapsed_label}.\nPlease run a pixel refresh cycle."
    )
    .encode_utf16()
    .chain(std::iter::once(0))
    .collect();

    let _ = CreateWindowExW(
        Default::default(),
        w!("STATIC"),
        PCWSTR(msg_wide.as_ptr()),
        WS_CHILD | WS_VISIBLE,
        16,
        16,
        380,
        44,
        hwnd,
        None,
        hinst,
        None,
    );

    let _ = CreateWindowExW(
        Default::default(),
        w!("BUTTON"),
        w!("Mark Pixel Refreshed"),
        WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
        16,
        74,
        175,
        32,
        hwnd,
        HMENU(BTN_MARK_ID as *mut c_void),
        hinst,
        None,
    );

    let _ = CreateWindowExW(
        Default::default(),
        w!("BUTTON"),
        w!("Dismiss"),
        WS_CHILD | WS_VISIBLE | windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(BS_PUSHBUTTON as u32),
        205,
        74,
        110,
        32,
        hwnd,
        HMENU(BTN_DISMISS_ID as *mut c_void),
        hinst,
        None,
    );

    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
}

unsafe extern "system" fn popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => {
            let id = wparam.0 & 0xFFFF;
            if id == BTN_MARK_ID {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Sender<Win32Event>;
                if !ptr.is_null() {
                    let _ = (*ptr).send(Win32Event::PixelRefreshPopupMarkRefreshed);
                }
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            } else if id == BTN_DISMISS_ID {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            }
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Sender<Win32Event>;
            if !ptr.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_refresh_thresholds_and_reset() {
        let mut cfg = AppConfig::default();
        cfg.oled_care.pixel_refresh_enabled = true;
        cfg.oled_care.pixel_refresh_days = 0;
        cfg.oled_care.pixel_refresh_hours = 1;
        cfg.oled_care.pixel_refresh_minutes = 0; // 3,600,000 ms

        let mut state = RuntimeState::default();
        let mut tracker = PixelRefreshTracker::default();
        assert_eq!(tracker.status(&cfg, &state).0, PixelRefreshStatus::Normal);

        state.active_ms_since_pixel_refresh = 3_100_000; // ~86%
        assert_eq!(tracker.status(&cfg, &state).0, PixelRefreshStatus::Warning);

        state.active_ms_since_pixel_refresh = 3_600_000; // 100%
        assert_eq!(tracker.status(&cfg, &state).0, PixelRefreshStatus::Overdue);

        tracker.mark_refreshed(&mut state);
        assert_eq!(state.active_ms_since_pixel_refresh, 0);
        assert!(!state.last_pixel_refresh_utc.is_empty());
        assert_eq!(tracker.status(&cfg, &state).0, PixelRefreshStatus::Normal);
    }
}
