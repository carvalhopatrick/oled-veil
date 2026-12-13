use crate::config::{AppConfig, RuntimeState};
use crate::watchdog::WatchdogController;
use std::ffi::c_void;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, POINT, TRUE};
use windows::Win32::UI::Controls::LVM_GETEDITCONTROL;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetForegroundWindow,
    GetWindowLongW, IsHungAppWindow, IsWindowVisible, SendMessageTimeoutW,
    SetLayeredWindowAttributes, SetWindowLongW, WindowFromPoint, GWL_EXSTYLE, LWA_ALPHA,
    SMTO_ABORTIFHUNG, WS_EX_LAYERED,
};

#[derive(Debug, Default)]
pub struct DesktopIconsController {
    currently_hidden: bool,
    current_alpha: u8,
    context_menu_first_seen_ms: Option<u64>,
    cached_listview: Option<isize>,
}

impl DesktopIconsController {
    const STALE_MENU_TIMEOUT_MS: u64 = 30_000;

    pub fn invalidate_cache(&mut self) {
        self.cached_listview = None;
    }

    pub fn update(
        &mut self,
        cfg: &AppConfig,
        preset_icon_delay_sec: u32,
        global_idle_sec: u64,
        cursor_pos: (i32, i32),
        paused: bool,
        session_locked: bool,
        now_ms: u64,
        state: &mut RuntimeState,
        watchdog: &mut WatchdogController,
    ) {
        let delay = if preset_icon_delay_sec > 0 {
            preset_icon_delay_sec
        } else {
            cfg.oled_care.desktop_cursor_idle_sec
        };

        if !cfg.oled_care.hide_desktop_icons || delay == 0 || paused || session_locked {
            self.restore_if_needed(state);
            return;
        }

        let Some(lv_raw) = self.find_desktop_listview() else {
            return;
        };
        let lv = HWND(lv_raw as *mut c_void);

        unsafe {
            if IsHungAppWindow(lv).as_bool() {
                return;
            }
        }

        // Wake if desktop is hovered or foreground, or renaming an icon, or context menu open
        let fg = unsafe { GetForegroundWindow().0 as isize };
        let desktop_focused = fg == lv_raw || is_desktop_shell_hwnd(fg);
        let under_cursor = unsafe {
            let w = WindowFromPoint(POINT {
                x: cursor_pos.0,
                y: cursor_pos.1,
            });
            w.0 as isize == lv_raw
        };
        let renaming = is_renaming_desktop_icon(lv);
        let menu_open = self.is_context_menu_open(now_ms);

        let should_wake =
            global_idle_sec < delay as u64 || desktop_focused || under_cursor || renaming || menu_open;

        if should_wake {
            if self.currently_hidden || self.current_alpha < 255 {
                self.set_alpha(lv, 255, state, watchdog);
                self.currently_hidden = false;
                state.dirty_desktop_icons_hidden = false;
            }
        } else {
            // Smoothly step down alpha toward 0
            let next = if self.current_alpha > 20 {
                self.current_alpha.saturating_sub(35)
            } else {
                0
            };
            if !self.currently_hidden || self.current_alpha != next {
                self.set_alpha(lv, next, state, watchdog);
                self.currently_hidden = true;
            }
        }
    }

    pub fn reassert_if_hidden(&self) {
        if self.currently_hidden {
            if let Some(lv_raw) = self.cached_listview {
                let lv = HWND(lv_raw as *mut c_void);
                unsafe {
                    if !IsHungAppWindow(lv).as_bool() {
                        let _ = SetLayeredWindowAttributes(lv, COLORREF(0), self.current_alpha, LWA_ALPHA);
                    }
                }
            }
        }
    }

    pub fn restore_if_needed(&mut self, state: &mut RuntimeState) {
        if self.currently_hidden || state.dirty_desktop_icons_hidden {
            restore_desktop_icons();
            self.currently_hidden = false;
            self.current_alpha = 255;
            state.dirty_desktop_icons_hidden = false;
        }
    }

    fn set_alpha(
        &mut self,
        lv: HWND,
        alpha: u8,
        state: &mut RuntimeState,
        watchdog: &mut WatchdogController,
    ) {
        if alpha < 255 && !state.dirty_desktop_icons_hidden {
            state.dirty_desktop_icons_hidden = true;
            watchdog.ensure_running_and_save_state(state);
        }
        unsafe {
            let ex = GetWindowLongW(lv, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_LAYERED.0) == 0 {
                SetWindowLongW(lv, GWL_EXSTYLE, (ex | WS_EX_LAYERED.0) as i32);
            }
            let _ = SetLayeredWindowAttributes(lv, COLORREF(0), alpha, LWA_ALPHA);
        }
        self.current_alpha = alpha;
    }

    fn find_desktop_listview(&mut self) -> Option<isize> {
        if let Some(cached) = self.cached_listview {
            let hwnd = HWND(cached as *mut c_void);
            if unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(hwnd).as_bool() } {
                return Some(cached);
            }
        }
        let found = locate_desktop_syslistview32();
        self.cached_listview = found;
        found
    }

    fn is_context_menu_open(&mut self, now_ms: u64) -> bool {
        let found = has_visible_menu_popup();
        if found {
            let first = *self.context_menu_first_seen_ms.get_or_insert(now_ms);
            now_ms.saturating_sub(first) < Self::STALE_MENU_TIMEOUT_MS
        } else {
            self.context_menu_first_seen_ms = None;
            false
        }
    }
}

pub fn locate_desktop_syslistview32() -> Option<isize> {
    unsafe {
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if !progman.is_invalid() {
                if let Ok(def_view) = FindWindowExW(progman, None, w!("SHELLDLL_DefView"), None) {
                    if !def_view.is_invalid() {
                        if let Ok(lv) = FindWindowExW(def_view, None, w!("SysListView32"), None) {
                            if !lv.is_invalid() {
                                return Some(lv.0 as isize);
                            }
                        }
                    }
                }
            }
        }
        // Fallback: WorkerW
        let mut found: isize = 0;
        let _ = EnumWindows(
            Some(find_workerw_listview_cb),
            LPARAM(&mut found as *mut isize as isize),
        );
        if found != 0 {
            Some(found)
        } else {
            None
        }
    }
}

unsafe extern "system" fn find_workerw_listview_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut buf = [0u16; 32];
    let len = GetClassNameW(hwnd, &mut buf);
    let cls = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    if cls == "WorkerW" {
        if let Ok(def_view) = FindWindowExW(hwnd, None, w!("SHELLDLL_DefView"), None) {
            if !def_view.is_invalid() {
                if let Ok(lv) = FindWindowExW(def_view, None, w!("SysListView32"), None) {
                    if !lv.is_invalid() {
                        *(lparam.0 as *mut isize) = lv.0 as isize;
                        return BOOL(0);
                    }
                }
            }
        }
    }
    TRUE
}

pub fn restore_desktop_icons() {
    if let Some(lv_raw) = locate_desktop_syslistview32() {
        let lv = HWND(lv_raw as *mut c_void);
        unsafe {
            if IsHungAppWindow(lv).as_bool() {
                return;
            }
            let ex = GetWindowLongW(lv, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_LAYERED.0) != 0 {
                let _ = SetLayeredWindowAttributes(lv, COLORREF(0), 255, LWA_ALPHA);
                SetWindowLongW(lv, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as i32);
            }
        }
    }
}

fn is_desktop_shell_hwnd(hwnd_raw: isize) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    unsafe {
        let mut buf = [0u16; 32];
        let len = GetClassNameW(HWND(hwnd_raw as *mut c_void), &mut buf);
        let cls = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
        cls == "Progman" || cls == "WorkerW"
    }
}

fn is_renaming_desktop_icon(lv: HWND) -> bool {
    unsafe {
        let mut res: usize = 0;
        let ok = SendMessageTimeoutW(
            lv,
            LVM_GETEDITCONTROL,
            windows::Win32::Foundation::WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            100,
            Some(&mut res),
        );
        ok.0 != 0 && res != 0
    }
}

fn has_visible_menu_popup() -> bool {
    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(enum_menu_cb), LPARAM(&mut found as *mut bool as isize));
    }
    found
}

unsafe extern "system" fn enum_menu_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return TRUE;
    }
    let mut buf = [0u16; 32];
    let len = GetClassNameW(hwnd, &mut buf);
    let cls = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    if cls == "#32768" {
        *(lparam.0 as *mut bool) = true;
        return BOOL(0);
    }
    TRUE
}
