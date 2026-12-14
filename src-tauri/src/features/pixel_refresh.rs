use crate::config::{AppConfig, RuntimeState};
use serde::{Deserialize, Serialize};
use windows::core::{w, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::{
    RegCreateKeyExW, RegSetValueExW, HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

pub(crate) const AUMID: &str = "OledVeil.App";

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
            send_silent_toast(&label);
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

    pub fn trigger_test(&self, state: &RuntimeState) {
        let label = Self::format_elapsed(state);
        send_silent_toast(&label);
    }
}

pub(crate) fn ensure_aumid_registered() {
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
