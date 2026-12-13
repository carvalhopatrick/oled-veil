use crate::config::{AppConfig, RuntimeState, TaskbarStyle};
use crate::context::{window_covers_monitor_fullscreen, WindowInfo};
use crate::monitors::{monitor_for_rect, MonitorInfo, RectI};
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder};
use crate::watchdog::WatchdogController;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, RECT, TRUE};
use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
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

    pub fn refresh_taskbars(&mut self, monitors: &[MonitorInfo]) {
        self.taskbars = enumerate_taskbars(monitors);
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
        if self.taskbars.is_empty() {
            self.refresh_taskbars(monitors);
        } else {
            // Refresh live rects (needed for auto-hide slide tracking)
            for tb in &mut self.taskbars {
                unsafe {
                    let mut r = RECT::default();
                    if GetWindowRect(HWND(tb.hwnd as *mut c_void), &mut r).is_ok() {
                        tb.rect = RectI::from(r);
                    }
                }
                tb.monitor_id = monitor_for_rect(monitors, &tb.rect).map(|m| m.id.clone());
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
                            z_order: OverlayZOrder::Topmost,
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
                            z_order: OverlayZOrder::Topmost,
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
        if hwnd.is_invalid() {
            return;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_LAYERED.0) != 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
        }
    }
}

fn enumerate_taskbars(monitors: &[MonitorInfo]) -> Vec<TaskbarInstance> {
    let mut raw: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_tb_cb), LPARAM(&mut raw as *mut _ as isize));
    }
    let mut out = Vec::new();
    for hwnd in raw {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mut buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut buf);
            let cls = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
            if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" {
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r).is_ok() {
                    let rect = RectI::from(r);
                    let mon_id = monitor_for_rect(monitors, &rect).map(|m| m.id.clone());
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
