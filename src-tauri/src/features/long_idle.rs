use crate::config::AppConfig;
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
    /// Monitor IDs powered off via DDC/CI (to wake on input)
    ddc_off_monitors: Vec<MonitorInfo>,
    /// Monitor IDs that rejected DDC/CI and fell back to 100% pure-black overlay
    fallback_blackout_ids: Arc<Mutex<HashSet<String>>>,
    test_triggered: bool,
}

impl LongIdleController {
    pub fn trigger_test(&mut self) {
        self.test_triggered = true;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        contexts: &HashMap<String, MonitorContext>,
        global_idle_sec: u64,
        paused: bool,
        session_locked: bool,
        never_dim_active: bool,
    ) -> Vec<OverlaySpec> {
        let test_now = std::mem::take(&mut self.test_triggered);

        let blocked = !test_now
            && (!cfg.oled_care.long_idle_off_enabled
                || paused
                || session_locked
                || never_dim_active
                || contexts
                    .values()
                    .any(|&c| c == MonitorContext::CompGame || c == MonitorContext::MoviePlaying));

        if blocked {
            if self.displays_powered_off {
                self.wake_subset();
            }
            return Vec::new();
        }

        let threshold_sec = (cfg.oled_care.long_idle_off_min as u64) * 60;
        if !test_now && global_idle_sec < threshold_sec {
            if self.displays_powered_off {
                self.wake_subset();
            }
            return Vec::new();
        }

        if !self.displays_powered_off {
            self.displays_powered_off = true;
            let all_connected_protected = !monitors.is_empty()
                && monitors.iter().all(|m| protected_set.contains(&m.id));

            if all_connected_protected {
                unsafe {
                    let _ = PostMessageW(
                        HWND_BROADCAST,
                        WM_SYSCOMMAND,
                        WPARAM(SC_MONITORPOWER as usize),
                        LPARAM(2),
                    );
                }
            } else {
                let targets: Vec<MonitorInfo> = monitors
                    .iter()
                    .filter(|m| protected_set.contains(&m.id))
                    .cloned()
                    .collect();
                self.ddc_off_monitors = targets.clone();
                let fallback = self.fallback_blackout_ids.clone();
                std::thread::spawn(move || {
                    for mon in targets {
                        if !set_monitor_ddc_power(mon.hmonitor, VCP_POWER_OFF) {
                            fallback.lock().insert(mon.id);
                        }
                    }
                });
            }
        }

        // Emit 100% pure-black fallback overlays for any subset monitor that rejected DDC/CI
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

    pub fn on_user_activity(&mut self) {
        if self.displays_powered_off {
            self.wake_subset();
        }
    }

    fn wake_subset(&mut self) {
        self.displays_powered_off = false;
        self.fallback_blackout_ids.lock().clear();
        let targets = std::mem::take(&mut self.ddc_off_monitors);
        if !targets.is_empty() {
            std::thread::spawn(move || {
                for mon in targets {
                    let _ = set_monitor_ddc_power(mon.hmonitor, VCP_POWER_ON);
                }
            });
        }
    }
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
