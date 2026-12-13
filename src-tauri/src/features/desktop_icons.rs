use crate::config::{AppConfig, RuntimeState};
use crate::watchdog::WatchdogController;
use std::ffi::c_void;
use windows::core::w;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    RedrawWindow, RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW,
};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Controls::LVM_GETEDITCONTROL;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetForegroundWindow,
    GetParent, GetWindowLongPtrW, IsHungAppWindow, IsWindow, IsWindowVisible, SendMessageTimeoutW,
    SetWindowLongPtrW, ShowWindow, WindowFromPoint, GA_ROOT, GWL_EXSTYLE, SMTO_ABORTIFHUNG,
    SW_HIDE, SW_SHOWNA, WS_EX_LAYERED,
};

#[derive(Debug, Default)]
pub struct DesktopIconsController {
    currently_hidden: bool,
    last_desktop_active_ms: u64,
    was_desktop_focused: bool,
    rename_first_seen_ms: Option<u64>,
    menu_first_seen_ms: Option<u64>,
    last_enforce_ms: u64,
    cached_listview: Option<isize>,
}

impl DesktopIconsController {
    const RENAME_MAX_HOLD_MS: u64 = 30_000;
    const RENAME_STALE_IDLE_MS: u64 = 5_000;
    const MENU_MAX_HOLD_MS: u64 = 8_000;
    const MENU_STALE_IDLE_MS: u64 = 3_000;
    const ENFORCE_INTERVAL_MS: u64 = 500;

    pub fn invalidate_cache(&mut self) {
        self.cached_listview = None;
    }

    /// Called immediately on user input (mouse click/key or mouse move) to wake desktop icons
    /// when interacting with the desktop shell.
    pub fn on_user_input(
        &mut self,
        cursor_pos: (i32, i32),
        clicked_or_keyed: bool,
        moved: bool,
        now_ms: u64,
        state: &mut RuntimeState,
    ) {
        let focused = is_desktop_focused();
        let wake_triggered = (clicked_or_keyed && (focused || is_point_in_desktop_shell(cursor_pos)))
            || (moved && focused);
        if !wake_triggered {
            return;
        }

        self.last_desktop_active_ms = now_ms;
        if self.currently_hidden {
            if let Some(lv_raw) = self.find_desktop_listview() {
                let lv = HWND(lv_raw as *mut c_void);
                apply_desktop_listview_visibility(lv, true);
            }
            self.currently_hidden = false;
            state.dirty_desktop_icons_hidden = false;
        }
    }

    /// Called when Explorer re-shows `SysListView32` (`EVENT_OBJECT_SHOW`).
    pub fn on_listview_shown(&mut self, hwnd_raw: isize) {
        if !self.currently_hidden || hwnd_raw == 0 {
            return;
        }
        let matches = self.cached_listview == Some(hwnd_raw)
            || is_desktop_listview_hwnd(HWND(hwnd_raw as *mut c_void));
        if matches {
            self.cached_listview = Some(hwnd_raw);
            apply_desktop_listview_visibility(HWND(hwnd_raw as *mut c_void), false);
        }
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
        if self.last_desktop_active_ms == 0 {
            self.last_desktop_active_ms = now_ms;
        }

        let delay_sec = if preset_icon_delay_sec > 0 {
            preset_icon_delay_sec
        } else {
            cfg.oled_care.desktop_cursor_idle_sec
        };

        if !cfg.oled_care.hide_desktop_icons || delay_sec == 0 || paused || session_locked {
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

        let desktop_focused = is_desktop_focused();
        if desktop_focused && !self.was_desktop_focused {
            self.last_desktop_active_ms = now_ms;
        }
        self.was_desktop_focused = desktop_focused;

        let global_idle_ms = global_idle_sec.saturating_mul(1000);
        let drag_selecting = is_drag_selecting_desktop(cursor_pos);
        let renaming = eval_stale_hold(
            &mut self.rename_first_seen_ms,
            desktop_focused && is_editing_desktop_filename(lv),
            now_ms,
            global_idle_ms,
            Self::RENAME_MAX_HOLD_MS,
            Self::RENAME_STALE_IDLE_MS,
        );
        let menu_open = eval_stale_hold(
            &mut self.menu_first_seen_ms,
            desktop_focused && is_shell_context_menu_open(),
            now_ms,
            global_idle_ms,
            Self::MENU_MAX_HOLD_MS,
            Self::MENU_STALE_IDLE_MS,
        );

        let active_ms_ago = now_ms.saturating_sub(self.last_desktop_active_ms);
        let delay_ms = (delay_sec as u64).saturating_mul(1000);
        let should_show = should_hold_open(active_ms_ago, delay_ms, drag_selecting, renaming || menu_open);

        if should_show {
            if self.currently_hidden {
                apply_desktop_listview_visibility(lv, true);
                self.currently_hidden = false;
                state.dirty_desktop_icons_hidden = false;
            }
        } else if !self.currently_hidden {
            if !state.dirty_desktop_icons_hidden {
                state.dirty_desktop_icons_hidden = true;
                watchdog.ensure_running_and_save_state(state);
            }
            apply_desktop_listview_visibility(lv, false);
            self.currently_hidden = true;
            self.last_enforce_ms = now_ms;
        } else if now_ms.saturating_sub(self.last_enforce_ms) >= Self::ENFORCE_INTERVAL_MS {
            apply_desktop_listview_visibility(lv, false);
            self.last_enforce_ms = now_ms;
        }
    }

    #[allow(dead_code)]
    pub fn reassert_if_hidden(&mut self) {
        if self.currently_hidden {
            if let Some(lv_raw) = self.find_desktop_listview() {
                apply_desktop_listview_visibility(HWND(lv_raw as *mut c_void), false);
            }
        }
    }

    pub fn restore_if_needed(&mut self, state: &mut RuntimeState) {
        if self.currently_hidden || state.dirty_desktop_icons_hidden {
            restore_desktop_icons();
            self.currently_hidden = false;
            state.dirty_desktop_icons_hidden = false;
        }
    }

    fn find_desktop_listview(&mut self) -> Option<isize> {
        if let Some(cached) = self.cached_listview {
            let hwnd = HWND(cached as *mut c_void);
            if unsafe { IsWindow(hwnd).as_bool() } {
                return Some(cached);
            }
        }
        let found = locate_desktop_syslistview32();
        self.cached_listview = found;
        found
    }
}

fn eval_stale_hold(
    first_seen: &mut Option<u64>,
    detected: bool,
    now_ms: u64,
    global_idle_ms: u64,
    max_hold_ms: u64,
    stale_idle_ms: u64,
) -> bool {
    if !detected {
        *first_seen = None;
        return false;
    }
    let started = *first_seen.get_or_insert(now_ms);
    let held_ms = now_ms.saturating_sub(started);
    !(held_ms > max_hold_ms && global_idle_ms > stale_idle_ms)
}

fn should_hold_open(
    active_ms_ago: u64,
    delay_ms: u64,
    drag_selecting: bool,
    hold_active: bool,
) -> bool {
    active_ms_ago < delay_ms || drag_selecting || hold_active
}

/// Checks `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\HideIcons`
/// so we never show icons if the user disabled Windows' native "Show desktop icons" setting.
pub fn are_windows_desktop_icons_enabled() -> bool {
    let mut val: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced"),
            w!("HideIcons"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut c_void),
            Some(&mut size),
        )
    };
    if status.is_ok() {
        return val == 0;
    }
    true
}

/// Shows or hides the desktop `SysListView32` instantaneously via `ShowWindow` (`SW_SHOWNA` / `SW_HIDE`),
/// stripping any leftover `WS_EX_LAYERED` style so DWM wallpaper composition is never disrupted.
pub fn apply_desktop_listview_visibility(lv: HWND, show: bool) {
    unsafe {
        if IsHungAppWindow(lv).as_bool() {
            return;
        }
        let ex = GetWindowLongPtrW(lv, GWL_EXSTYLE) as usize;
        if (ex & WS_EX_LAYERED.0 as usize) != 0 {
            SetWindowLongPtrW(lv, GWL_EXSTYLE, (ex & !(WS_EX_LAYERED.0 as usize)) as isize);
            let _ = RedrawWindow(
                lv,
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW | RDW_FRAME,
            );
        }
        if show && !are_windows_desktop_icons_enabled() {
            return;
        }
        let currently_visible = IsWindowVisible(lv).as_bool();
        if show && !currently_visible {
            let _ = ShowWindow(lv, SW_SHOWNA);
        } else if !show && currently_visible {
            let _ = ShowWindow(lv, SW_HIDE);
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
        // Fallback: iterate top-level WorkerW windows until one owns SHELLDLL_DefView -> SysListView32
        let mut prev_worker = HWND::default();
        loop {
            let Ok(worker) = FindWindowExW(None, prev_worker, w!("WorkerW"), None) else {
                break;
            };
            if worker.is_invalid() {
                break;
            }
            if let Ok(def_view) = FindWindowExW(worker, None, w!("SHELLDLL_DefView"), None) {
                if !def_view.is_invalid() {
                    if let Ok(lv) = FindWindowExW(def_view, None, w!("SysListView32"), None) {
                        if !lv.is_invalid() {
                            return Some(lv.0 as isize);
                        }
                    }
                }
            }
            prev_worker = worker;
        }
        None
    }
}

pub fn restore_desktop_icons() {
    if let Some(lv_raw) = locate_desktop_syslistview32() {
        apply_desktop_listview_visibility(HWND(lv_raw as *mut c_void), true);
    }
}

pub fn is_desktop_listview_hwnd(hwnd: HWND) -> bool {
    if hwnd.is_invalid() {
        return false;
    }
    if window_class_name(hwnd) != "SysListView32" {
        return false;
    }
    let parent = unsafe { GetParent(hwnd).unwrap_or_default() };
    !parent.is_invalid() && window_class_name(parent) == "SHELLDLL_DefView"
}

fn window_class_name(hwnd: HWND) -> String {
    if hwnd.is_invalid() {
        return String::new();
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}

fn is_desktop_focused() -> bool {
    let fg = unsafe { GetForegroundWindow() };
    if fg.is_invalid() {
        return false;
    }
    let cls = window_class_name(fg);
    cls == "Progman" || cls == "WorkerW"
}

fn is_point_in_desktop_shell(pos: (i32, i32)) -> bool {
    let hwnd = unsafe {
        WindowFromPoint(POINT {
            x: pos.0,
            y: pos.1,
        })
    };
    if hwnd.is_invalid() {
        return false;
    }
    let cls = window_class_name(hwnd);
    if cls == "Progman" || cls == "WorkerW" || cls == "SHELLDLL_DefView" {
        return true;
    }
    if is_desktop_listview_hwnd(hwnd) {
        return true;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let root_cls = window_class_name(root);
    root_cls == "Progman" || root_cls == "WorkerW"
}

fn is_drag_selecting_desktop(pos: (i32, i32)) -> bool {
    let lbtn_down = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
    lbtn_down && is_point_in_desktop_shell(pos)
}

fn is_editing_desktop_filename(lv: HWND) -> bool {
    unsafe {
        let mut res: usize = 0;
        let ok = SendMessageTimeoutW(
            lv,
            LVM_GETEDITCONTROL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            150,
            Some(&mut res),
        );
        ok.0 != 0 && res != 0
    }
}

fn is_shell_context_menu_open() -> bool {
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
    let cls = window_class_name(hwnd);
    if cls == "#32768" {
        *(lparam.0 as *mut bool) = true;
        return BOOL(0);
    }
    if cls == "XamlExplorerHostPopupWindow" {
        let mut cloaked: u32 = 0;
        let ok = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if ok.is_ok() && cloaked == 0 {
            *(lparam.0 as *mut bool) = true;
            return BOOL(0);
        }
    }
    TRUE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_hold_expires_after_timeout_and_idle() {
        let mut first = None;
        // Detected at t = 1000ms, global idle 1000ms -> held
        assert!(eval_stale_hold(&mut first, true, 1_000, 1_000, 8_000, 3_000));
        assert_eq!(first, Some(1_000));
        // Held for 9000ms (> 8000ms) with global idle 4000ms (> 3000ms) -> stale, stop holding
        assert!(!eval_stale_hold(&mut first, true, 10_000, 4_000, 8_000, 3_000));
        // Cleared when no longer detected
        assert!(!eval_stale_hold(&mut first, false, 11_000, 0, 8_000, 3_000));
        assert_eq!(first, None);
    }

    #[test]
    fn should_hold_open_respects_delay_drag_and_holds() {
        assert!(should_hold_open(4_000, 10_000, false, false));
        assert!(!should_hold_open(10_000, 10_000, false, false));
        assert!(should_hold_open(15_000, 10_000, true, false));
        assert!(should_hold_open(15_000, 10_000, false, true));
    }
}
