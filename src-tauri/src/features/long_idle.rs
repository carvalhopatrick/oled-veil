use crate::config::{AppConfig, LongIdleMethod};
use crate::context::MonitorContext;
use crate::monitors::MonitorInfo;
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, SetVCPFeature, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, HWND_BROADCAST, SC_MONITORPOWER, WM_SYSCOMMAND};

const VCP_POWER_MODE: u8 = 0xD6;
const VCP_POWER_ON: u32 = 1;
const VCP_POWER_OFF: u32 = 4;

#[derive(Debug, Default)]
pub struct LongIdleController {
    pub displays_powered_off: bool,
    windows_sleep_active: bool,
    /// Monitor ID -> MonitorInfo for monitors currently powered off via DDC/CI
    ddc_off_monitors: HashMap<String, MonitorInfo>,
    /// Monitor IDs covered by 100% pure-black overlay (Blackout method or DDC/CI fallback)
    fallback_blackout_ids: Arc<Mutex<HashSet<String>>>,
    test_triggered: bool,
    /// Monitors currently held in a Test preview until woken by input
    test_active_ids: HashSet<String>,
    /// Grace timestamp (ms) after triggering a Test so the button click release doesn't cancel it
    grace_until_ms: u64,
}

impl LongIdleController {
    const TEST_GRACE_MS: u64 = 400;

    pub fn trigger_test(&mut self, now_ms: u64) {
        self.test_triggered = true;
        self.grace_until_ms = now_ms.saturating_add(Self::TEST_GRACE_MS);
    }

    pub fn is_in_grace(&self, now_ms: u64) -> bool {
        now_ms < self.grace_until_ms
    }

    pub fn blacked_out_monitor_ids(&self) -> HashSet<String> {
        self.fallback_blackout_ids.lock().clone()
    }

    pub fn is_monitor_off_or_blacked_out(&self, mon_id: &str) -> bool {
        self.windows_sleep_active
            || self.ddc_off_monitors.contains_key(mon_id)
            || self.fallback_blackout_ids.lock().contains(mon_id)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        contexts: &HashMap<String, MonitorContext>,
        per_monitor_idle_sec: &HashMap<String, u64>,
        global_idle_sec: u64,
        paused: bool,
        session_locked: bool,
        never_dim_global: bool,
        never_dim_monitors: &HashSet<String>,
    ) -> Vec<OverlaySpec> {
        let test_now = std::mem::take(&mut self.test_triggered);
        if test_now {
            self.test_active_ids.clear();
            for mon in monitors {
                if protected_set.contains(&mon.id) {
                    self.test_active_ids.insert(mon.id.clone());
                }
            }
        }

        if session_locked {
            if self.displays_powered_off || !self.test_active_ids.is_empty() {
                self.wake_all();
            }
            return Vec::new();
        }

        let threshold_sec = (cfg.oled_care.long_idle_off_min as u64) * 60;

        match cfg.oled_care.long_idle_off_method {
            LongIdleMethod::WindowsSleep => {
                // Clean up any per-monitor blackout/DDC state if user switched methods
                self.fallback_blackout_ids.lock().clear();
                self.wake_all_ddc();

                let testing = !self.test_active_ids.is_empty();
                let blocked = !testing
                    && (!cfg.oled_care.long_idle_off_enabled
                        || paused
                        || never_dim_global
                        || !never_dim_monitors.is_empty()
                        || contexts.values().any(|&c| {
                            c == MonitorContext::CompGame || c == MonitorContext::MoviePlaying
                        }));

                if blocked || (!testing && global_idle_sec < threshold_sec) {
                    self.windows_sleep_active = false;
                    self.test_active_ids.clear();
                    self.sync_powered_off_flag();
                    return Vec::new();
                }

                if !self.windows_sleep_active {
                    self.windows_sleep_active = true;
                    unsafe {
                        let _ = PostMessageW(
                            HWND_BROADCAST,
                            WM_SYSCOMMAND,
                            WPARAM(SC_MONITORPOWER as usize),
                            LPARAM(2),
                        );
                    }
                }
            }
            LongIdleMethod::Blackout => {
                self.windows_sleep_active = false;
                self.wake_all_ddc();

                let mut desired_blackout = HashSet::new();
                for mon in monitors {
                    if !protected_set.contains(&mon.id) {
                        continue;
                    }
                    let testing = self.test_active_ids.contains(&mon.id);
                    let ctx = contexts.get(&mon.id).copied().unwrap_or(MonitorContext::Desktop);
                    let blocked = !testing
                        && (!cfg.oled_care.long_idle_off_enabled
                            || paused
                            || never_dim_global
                            || never_dim_monitors.contains(&mon.id)
                            || matches!(ctx, MonitorContext::CompGame | MonitorContext::MoviePlaying));
                    let idle_sec = per_monitor_idle_sec.get(&mon.id).copied().unwrap_or(0);
                    if !blocked && (testing || idle_sec >= threshold_sec) {
                        desired_blackout.insert(mon.id.clone());
                    } else {
                        self.test_active_ids.remove(&mon.id);
                    }
                }
                self.test_active_ids
                    .retain(|id| desired_blackout.contains(id));
                *self.fallback_blackout_ids.lock() = desired_blackout;
            }
            LongIdleMethod::DdcCi => {
                self.windows_sleep_active = false;

                let mut desired_ids = HashSet::new();
                let mut newly_off = Vec::new();
                for mon in monitors {
                    if !protected_set.contains(&mon.id) {
                        continue;
                    }
                    let testing = self.test_active_ids.contains(&mon.id);
                    let ctx = contexts.get(&mon.id).copied().unwrap_or(MonitorContext::Desktop);
                    let blocked = !testing
                        && (!cfg.oled_care.long_idle_off_enabled
                            || paused
                            || never_dim_global
                            || never_dim_monitors.contains(&mon.id)
                            || matches!(ctx, MonitorContext::CompGame | MonitorContext::MoviePlaying));
                    let idle_sec = per_monitor_idle_sec.get(&mon.id).copied().unwrap_or(0);
                    if !blocked && (testing || idle_sec >= threshold_sec) {
                        desired_ids.insert(mon.id.clone());
                        let already_off = self.ddc_off_monitors.contains_key(&mon.id)
                            || self.fallback_blackout_ids.lock().contains(&mon.id);
                        if !already_off {
                            self.ddc_off_monitors.insert(mon.id.clone(), mon.clone());
                            newly_off.push(mon.clone());
                        }
                    } else {
                        self.test_active_ids.remove(&mon.id);
                    }
                }

                // Wake any DDC-off or fallback-blackout monitors that are no longer desired
                let mut to_wake_ddc = Vec::new();
                self.ddc_off_monitors.retain(|id, mon| {
                    if desired_ids.contains(id) {
                        true
                    } else {
                        to_wake_ddc.push(mon.clone());
                        false
                    }
                });
                self.fallback_blackout_ids
                    .lock()
                    .retain(|id| desired_ids.contains(id));
                self.test_active_ids.retain(|id| desired_ids.contains(id));

                if !to_wake_ddc.is_empty() {
                    spawn_ddc_power(to_wake_ddc, VCP_POWER_ON, None);
                }
                if !newly_off.is_empty() {
                    spawn_ddc_power(
                        newly_off,
                        VCP_POWER_OFF,
                        Some(self.fallback_blackout_ids.clone()),
                    );
                }
            }
        }

        self.sync_powered_off_flag();

        // Emit 100% pure-black overlays for Blackout mode or any monitor that rejected DDC/CI
        let fb = self.fallback_blackout_ids.lock();
        monitors
            .iter()
            .filter(|m| fb.contains(&m.id))
            .map(|m| OverlaySpec {
                key: OverlayKey::LongIdleFallback(m.id.clone()),
                rect: m.rect,
                target_alpha: 255,
                fade_ms: 150,
                visual: OverlayVisual::SolidRect,
                z_order: OverlayZOrder::Topmost,
            })
            .collect()
    }

    /// Wakes blacked-out / powered-off monitors on user input.
    /// Returns the IDs of monitors woken (so their idle timers can also be reset).
    pub fn on_user_activity(
        &mut self,
        target_mon_id: Option<&str>,
        wake_all: bool,
        now_ms: u64,
    ) -> Vec<String> {
        if now_ms < self.grace_until_ms {
            return Vec::new();
        }

        if self.windows_sleep_active {
            let mut woken: Vec<String> = self.test_active_ids.drain().collect();
            self.windows_sleep_active = false;
            if let Some(id) = target_mon_id {
                if !woken.iter().any(|w| w == id) {
                    woken.push(id.to_string());
                }
            }
            self.sync_powered_off_flag();
            return woken;
        }

        if wake_all {
            let mut woken = HashSet::new();
            woken.extend(self.test_active_ids.drain());
            woken.extend(self.ddc_off_monitors.keys().cloned());
            woken.extend(self.fallback_blackout_ids.lock().iter().cloned());
            self.wake_all();
            return woken.into_iter().collect();
        }

        let Some(mon_id) = target_mon_id else {
            return Vec::new();
        };

        let mut woke = false;
        if self.test_active_ids.remove(mon_id) {
            woke = true;
        }
        if self.fallback_blackout_ids.lock().remove(mon_id) {
            woke = true;
        }
        if let Some(mon) = self.ddc_off_monitors.remove(mon_id) {
            woke = true;
            spawn_ddc_power(vec![mon], VCP_POWER_ON, None);
        }
        self.sync_powered_off_flag();

        if woke {
            vec![mon_id.to_string()]
        } else {
            Vec::new()
        }
    }

    fn wake_all(&mut self) {
        self.windows_sleep_active = false;
        self.test_active_ids.clear();
        self.fallback_blackout_ids.lock().clear();
        self.wake_all_ddc();
        self.sync_powered_off_flag();
    }

    fn wake_all_ddc(&mut self) {
        let targets: Vec<MonitorInfo> = self.ddc_off_monitors.drain().map(|(_, m)| m).collect();
        if !targets.is_empty() {
            spawn_ddc_power(targets, VCP_POWER_ON, None);
        }
    }

    fn sync_powered_off_flag(&mut self) {
        self.displays_powered_off = self.windows_sleep_active
            || !self.ddc_off_monitors.is_empty()
            || !self.fallback_blackout_ids.lock().is_empty();
    }
}

fn spawn_ddc_power(
    targets: Vec<MonitorInfo>,
    value: u32,
    fallback_on_fail: Option<Arc<Mutex<HashSet<String>>>>,
) {
    std::thread::spawn(move || {
        for mon in targets {
            let ok = set_monitor_ddc_power(mon.hmonitor, value);
            if !ok {
                if let Some(ref fb) = fallback_on_fail {
                    fb.lock().insert(mon.id);
                }
            }
        }
    });
}

fn set_monitor_ddc_power(hmonitor_raw: isize, value: u32) -> bool {
    let hmon = HMONITOR(hmonitor_raw as *mut c_void);
    unsafe {
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hmon, &mut count).is_err() || count == 0 {
            return false;
        }
        let mut phys = vec![PHYSICAL_MONITOR::default(); count as usize];
        if GetPhysicalMonitorsFromHMONITOR(hmon, &mut phys).is_err() {
            return false;
        }
        let mut any_ok = false;
        for pm in &phys {
            if SetVCPFeature(pm.hPhysicalMonitor, VCP_POWER_MODE, value) != 0 {
                any_ok = true;
            }
        }
        let _ = DestroyPhysicalMonitors(&phys);
        any_ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitors::RectI;

    fn make_mon(id: &str, left: i32) -> MonitorInfo {
        MonitorInfo {
            id: id.to_string(),
            device_path: format!("DEV_{id}"),
            friendly_name: id.to_string(),
            gdi_name: format!("\\\\.\\DISPLAY_{id}"),
            hmonitor: left as isize + 1,
            rect: RectI {
                left,
                top: 0,
                right: left + 1920,
                bottom: 1080,
            },
            work_area: RectI {
                left,
                top: 0,
                right: left + 1920,
                bottom: 1040,
            },
            dpi_scale: 1.0,
            refresh_hz: 120,
            is_primary: left == 0,
            hdr_supported: false,
            hdr_enabled: false,
            acm_enabled: false,
            adapter_id_low: 0,
            adapter_id_high: 0,
            source_id: 0,
            target_id: 1,
        }
    }

    #[test]
    fn blackout_tracks_per_monitor_idle_and_wakes_only_active_monitor() {
        let mut ctrl = LongIdleController::default();
        let mut cfg = AppConfig::default();
        cfg.oled_care.long_idle_off_enabled = true;
        cfg.oled_care.long_idle_off_min = 5; // 300s
        cfg.oled_care.long_idle_off_method = LongIdleMethod::Blackout;

        let mons = vec![make_mon("OLED_1", 0), make_mon("LCD_2", 1920)];
        let protected: HashSet<String> = ["OLED_1".to_string()].into_iter().collect();
        let contexts: HashMap<String, MonitorContext> = [
            ("OLED_1".to_string(), MonitorContext::Desktop),
            ("LCD_2".to_string(), MonitorContext::Desktop),
        ]
        .into_iter()
        .collect();
        let never_dim = HashSet::new();

        // OLED_1 idle for 300s while LCD_2 is actively used (0s idle)
        let mut idle = HashMap::from([("OLED_1".to_string(), 300), ("LCD_2".to_string(), 0)]);
        let specs = ctrl.update(
            &cfg,
            &mons,
            &protected,
            &contexts,
            &idle,
            0,
            false,
            false,
            false,
            &never_dim,
        );
        assert_eq!(specs.len(), 1);
        assert!(ctrl.blacked_out_monitor_ids().contains("OLED_1"));

        // Activity on LCD_2 does NOT wake OLED_1
        let woken_lcd = ctrl.on_user_activity(Some("LCD_2"), false, 10_000);
        assert!(woken_lcd.is_empty());
        assert!(ctrl.blacked_out_monitor_ids().contains("OLED_1"));

        // Activity on OLED_1 wakes OLED_1
        let woken_oled = ctrl.on_user_activity(Some("OLED_1"), false, 10_500);
        assert_eq!(woken_oled, vec!["OLED_1".to_string()]);
        assert!(ctrl.blacked_out_monitor_ids().is_empty());

        // Test trigger respects grace period, then wakes on input in OLED_1
        ctrl.trigger_test(20_000);
        idle.insert("OLED_1".to_string(), 0);
        let test_specs = ctrl.update(
            &cfg,
            &mons,
            &protected,
            &contexts,
            &idle,
            0,
            false,
            false,
            false,
            &never_dim,
        );
        assert_eq!(test_specs.len(), 1);
        assert!(ctrl.on_user_activity(Some("OLED_1"), false, 20_100).is_empty());
        assert_eq!(
            ctrl.on_user_activity(Some("OLED_1"), false, 20_500),
            vec!["OLED_1".to_string()]
        );
        let after = ctrl.update(
            &cfg,
            &mons,
            &protected,
            &contexts,
            &idle,
            0,
            false,
            false,
            false,
            &never_dim,
        );
        assert!(after.is_empty());
    }
}
