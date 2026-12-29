use crate::config::{AppConfig, RuntimeState, TaskbarStyle};
use crate::context::{window_covers_monitor_fullscreen, WindowInfo};
use crate::monitors::{monitor_for_hmonitor, monitor_for_rect, MonitorInfo, RectI};
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder};
use crate::watchdog::WatchdogController;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, IsWindow,
    IsWindowVisible, SetLayeredWindowAttributes, SetWindowLongW, GWL_EXSTYLE, LWA_ALPHA,
    WS_EX_LAYERED,
};

#[derive(Debug, Clone)]
pub struct TaskbarInstance {
    pub hwnd: isize,
    pub rect: RectI,
    pub monitor_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct TaskbarProtector {
    taskbars: Vec<TaskbarInstance>,
    last_enum_ms: u64,
    /// taskbar hwnd -> last hover timestamp (ms)
    last_hover_ms: HashMap<isize, u64>,
    /// taskbar hwnds currently modified with WS_EX_LAYERED for `transparent` style
    transparent_hwnds: HashSet<isize>,
    /// Saved user auto-hide state before a preset forced auto-hide
    saved_auto_hide_before_preset: Option<bool>,
    last_applied_auto_hide: Option<bool>,
}

impl TaskbarProtector {
    const HOVER_LEAVE_HOLD_MS: u64 = 350;
    const TASKBAR_ENUM_INTERVAL_MS: u64 = 1500;

    pub fn refresh_taskbars(&mut self, monitors: &[MonitorInfo]) {
        self.taskbars = enumerate_taskbars(monitors);
        self.last_enum_ms = 0;
    }

    pub fn sync_auto_hide(&mut self, cfg: &AppConfig, preset_force_auto_hide: bool) {
        let desired = if preset_force_auto_hide {
            if self.saved_auto_hide_before_preset.is_none() {
                self.saved_auto_hide_before_preset = Some(get_windows_taskbar_autohide());
            }
            true
        } else if let Some(prev) = self.saved_auto_hide_before_preset.take() {
            prev
        } else {
            cfg.taskbar.auto_hide
        };

        if self.last_applied_auto_hide != Some(desired) {
            set_windows_taskbar_autohide(desired);
            self.last_applied_auto_hide = Some(desired);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &mut self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        windows: &[WindowInfo],
        cursor_pos: (i32, i32),
        paused: bool,
        session_locked: bool,
        now_ms: u64,
        state: &mut RuntimeState,
        watchdog: &mut WatchdogController,
    ) -> Vec<OverlaySpec> {
        let any_invalid = self.taskbars.iter().any(|tb| unsafe {
            let hwnd = HWND(tb.hwnd as *mut c_void);
            !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool()
        });

        if should_refresh_taskbars(self.taskbars.is_empty(), any_invalid, self.last_enum_ms, now_ms) {
            self.taskbars = enumerate_taskbars(monitors);
            self.last_enum_ms = now_ms;
            let active_hwnds: HashSet<isize> = self.taskbars.iter().map(|tb| tb.hwnd).collect();
            self.last_hover_ms.retain(|h, _| active_hwnds.contains(h));
            let stale_transparent: Vec<isize> = self
                .transparent_hwnds
                .iter()
                .copied()
                .filter(|h| !active_hwnds.contains(h))
                .collect();
            for hwnd_raw in stale_transparent {
                self.transparent_hwnds.remove(&hwnd_raw);
                restore_taskbar_hwnd_alpha(hwnd_raw);
                state.dirty_taskbar_hwnds.retain(|&h| h != hwnd_raw);
            }
        } else {
            // Refresh live rects (needed for auto-hide slide tracking)
            for tb in &mut self.taskbars {
                let hwnd = HWND(tb.hwnd as *mut c_void);
                unsafe {
                    let mut r = RECT::default();
                    if GetWindowRect(hwnd, &mut r).is_ok() {
                        tb.rect = RectI::from(r);
                    }
                }
                tb.monitor_id = monitor_id_for_taskbar_hwnd(hwnd, &tb.rect, monitors);
            }
        }

        if !cfg.taskbar.dim_enabled || paused || session_locked {
            self.restore_transparent_taskbars(state);
            return Vec::new();
        }

        let shell_flyout_open = is_shell_flyout_foreground();
        let mut specs = Vec::new();

        for tb in self.taskbars.clone() {
            let Some(ref mon_id) = tb.monitor_id else {
                continue;
            };
            if !protected_set.contains(mon_id) {
                self.restore_single_transparent(tb.hwnd, state);
                continue;
            }

            let Some(mon) = monitors.iter().find(|m| &m.id == mon_id) else {
                continue;
            };
            let fullscreen_covering = windows
                .iter()
                .any(|w| w.monitor_id.as_deref() == Some(mon_id) && window_covers_monitor_fullscreen(w, mon));
            if fullscreen_covering || shell_flyout_open {
                self.restore_single_transparent(tb.hwnd, state);
                continue;
            }

            let hovered = tb.rect.contains_point(cursor_pos.0, cursor_pos.1);
            if hovered {
                self.last_hover_ms.insert(tb.hwnd, now_ms);
            }
            let hover_undim = cfg.taskbar.undim_on_hover
                && self
                    .last_hover_ms
                    .get(&tb.hwnd)
                    .is_some_and(|&t| now_ms.saturating_sub(t) <= Self::HOVER_LEAVE_HOLD_MS);

            if hover_undim {
                match cfg.taskbar.style {
                    TaskbarStyle::Darken => {
                        specs.push(OverlaySpec {
                            key: OverlayKey::Taskbar(tb.hwnd),
                            rect: tb.rect,
                            target_alpha: 0,
                            fade_ms: 120,
                            visual: OverlayVisual::SolidRect,
                            z_order: OverlayZOrder::TopmostAbove(tb.hwnd),
                        });
                    }
                    TaskbarStyle::Transparent => {
                        self.apply_transparent_alpha(tb.hwnd, 255, state, watchdog);
                    }
                }
                continue;
            }

            match cfg.taskbar.style {
                TaskbarStyle::Darken => {
                    self.restore_single_transparent(tb.hwnd, state);
                    let alpha = ((cfg.taskbar.dim_percent as f32) * 2.55)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    if tb.rect.width() > 0 && tb.rect.height() > 0 {
                        specs.push(OverlaySpec {
                            key: OverlayKey::Taskbar(tb.hwnd),
                            rect: tb.rect,
                            target_alpha: alpha,
                            fade_ms: 450,
                            visual: OverlayVisual::SolidRect,
                            z_order: OverlayZOrder::TopmostAbove(tb.hwnd),
                        });
                    }
                }
                TaskbarStyle::Transparent => {
                    let alpha = (((100 - cfg.taskbar.dim_percent.min(100)) as f32) * 2.55)
                        .round()
                        .clamp(15.0, 255.0) as u8;
                    self.apply_transparent_alpha(tb.hwnd, alpha, state, watchdog);
                }
            }
        }

        specs
    }

    fn apply_transparent_alpha(
        &mut self,
        hwnd_raw: isize,
        alpha: u8,
        state: &mut RuntimeState,
        watchdog: &mut WatchdogController,
    ) {
        if !state.dirty_taskbar_hwnds.contains(&hwnd_raw) {
            state.dirty_taskbar_hwnds.push(hwnd_raw);
            watchdog.ensure_running_and_save_state(state);
        }
        self.transparent_hwnds.insert(hwnd_raw);
        unsafe {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_LAYERED.0) == 0 {
                SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as i32);
            }
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA);
        }
    }

    fn restore_single_transparent(&mut self, hwnd_raw: isize, state: &mut RuntimeState) {
        if self.transparent_hwnds.remove(&hwnd_raw) {
            restore_taskbar_hwnd_alpha(hwnd_raw);
            state.dirty_taskbar_hwnds.retain(|&h| h != hwnd_raw);
        }
    }

    pub fn restore_transparent_taskbars(&mut self, state: &mut RuntimeState) {
        for hwnd_raw in self.transparent_hwnds.drain() {
            restore_taskbar_hwnd_alpha(hwnd_raw);
        }
        state.dirty_taskbar_hwnds.clear();
    }
}

pub fn restore_taskbar_hwnd_alpha(hwnd_raw: isize) {
    unsafe {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if hwnd.is_invalid() || !IsWindow(hwnd).as_bool() {
            return;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_LAYERED.0) != 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
        }
    }
}

fn is_taskbar_class(cls: &str) -> bool {
    matches!(cls, "Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
}

fn resolve_taskbar_monitor_id(
    monitors: &[MonitorInfo],
    hmonitor: isize,
    rect: &RectI,
) -> Option<String> {
    if hmonitor != 0 {
        if let Some(m) = monitor_for_hmonitor(monitors, hmonitor) {
            return Some(m.id.clone());
        }
    }
    monitor_for_rect(monitors, rect).map(|m| m.id.clone())
}

fn should_refresh_taskbars(
    taskbars_empty: bool,
    any_invalid: bool,
    last_enum_ms: u64,
    now_ms: u64,
) -> bool {
    taskbars_empty
        || any_invalid
        || last_enum_ms == 0
        || now_ms.saturating_sub(last_enum_ms) >= TaskbarProtector::TASKBAR_ENUM_INTERVAL_MS
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    unsafe {
        let mut cloaked: u32 = 0;
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
    }
}

fn monitor_id_for_taskbar_hwnd(
    hwnd: HWND,
    rect: &RectI,
    monitors: &[MonitorInfo],
) -> Option<String> {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) }.0 as isize;
    resolve_taskbar_monitor_id(monitors, hmon, rect)
}

fn enumerate_taskbars(monitors: &[MonitorInfo]) -> Vec<TaskbarInstance> {
    let mut raw: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_tb_cb), LPARAM(&mut raw as *mut _ as isize));
    }
    let mut out = Vec::new();
    for hwnd in raw {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || is_window_cloaked(hwnd) {
                continue;
            }
            let mut buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut buf);
            let cls = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
            if is_taskbar_class(&cls) {
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok() {
                    let rect = RectI::from(r);
                    if rect.width() <= 0 || rect.height() <= 0 {
                        continue;
                    }
                    let mon_id = monitor_id_for_taskbar_hwnd(hwnd, &rect, monitors);
                    out.push(TaskbarInstance {
                        hwnd: hwnd.0 as isize,
                        rect,
                        monitor_id: mon_id,
                    });
                }
            }
        }
    }
    out
}

unsafe extern "system" fn enum_tb_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<HWND>);
    list.push(hwnd);
    TRUE
}

fn is_shell_flyout_foreground() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return false;
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut buf);
        let cls = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
        matches!(
            cls.as_str(),
            "Windows.UI.Core.CoreWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "NotifyIconOverflowWindow"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
        )
    }
}

pub fn get_windows_taskbar_autohide() -> bool {
    unsafe {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
        (state & ABS_AUTOHIDE as usize) != 0
    }
}

pub fn set_windows_taskbar_autohide(enable: bool) {
    unsafe {
        let mut abd = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            lParam: LPARAM(if enable { ABS_AUTOHIDE as isize } else { 0 }),
            ..Default::default()
        };
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_monitor(id: &str, hmonitor: isize, rect: RectI, is_primary: bool) -> MonitorInfo {
        MonitorInfo {
            id: id.to_string(),
            device_path: String::new(),
            friendly_name: id.to_string(),
            gdi_name: id.to_string(),
            hmonitor,
            rect,
            work_area: rect,
            dpi_scale: 1.0,
            refresh_hz: 60,
            is_primary,
            hdr_supported: false,
            hdr_enabled: false,
            acm_enabled: false,
            adapter_id_low: 0,
            adapter_id_high: 0,
            source_id: 0,
            target_id: 0,
        }
    }

    #[test]
    fn taskbar_class_matching() {
        assert!(is_taskbar_class("Shell_TrayWnd"));
        assert!(is_taskbar_class("Shell_SecondaryTrayWnd"));
        assert!(!is_taskbar_class("Progman"));
        assert!(!is_taskbar_class(""));
    }

    #[test]
    fn resolve_monitor_prefers_hmonitor_and_handles_edge_offscreen_rects() {
        let monitors = vec![
            test_monitor(
                "primary",
                1001,
                RectI {
                    left: 0,
                    top: 0,
                    right: 2560,
                    bottom: 1440,
                },
                true,
            ),
            test_monitor(
                "secondary",
                2002,
                RectI {
                    left: -1920,
                    top: 0,
                    right: 0,
                    bottom: 1080,
                },
                false,
            ),
        ];

        // Normal secondary taskbar inside secondary monitor bounds
        let normal_rect = RectI {
            left: -1920,
            top: 1032,
            right: 0,
            bottom: 1080,
        };
        assert_eq!(
            resolve_taskbar_monitor_id(&monitors, 2002, &normal_rect).as_deref(),
            Some("secondary")
        );

        // Auto-hide secondary taskbar slid just off the bottom edge still resolves via HMONITOR
        let autohide_offscreen_rect = RectI {
            left: -1920,
            top: 1081,
            right: 0,
            bottom: 1129,
        };
        assert_eq!(
            resolve_taskbar_monitor_id(&monitors, 2002, &autohide_offscreen_rect).as_deref(),
            Some("secondary")
        );

        // Falls back to rect intersection when HMONITOR is unknown (0)
        assert_eq!(
            resolve_taskbar_monitor_id(&monitors, 0, &normal_rect).as_deref(),
            Some("secondary")
        );
    }

    #[test]
    fn periodic_and_invalidation_refresh_triggers() {
        assert!(should_refresh_taskbars(true, false, 10_000, 10_100));
        assert!(should_refresh_taskbars(false, true, 10_000, 10_100));
        assert!(should_refresh_taskbars(false, false, 0, 500));
        assert!(!should_refresh_taskbars(false, false, 10_000, 11_000));
        assert!(should_refresh_taskbars(
            false,
            false,
            10_000,
            10_000 + TaskbarProtector::TASKBAR_ENUM_INTERVAL_MS
        ));
    }
}
