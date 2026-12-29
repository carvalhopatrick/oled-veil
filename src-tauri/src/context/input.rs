use crate::context::gamepad::HidGamepadTracker;
use crate::monitors::MonitorInfo;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MonitorFromWindow, MONITOR_DEFAULTTONEAREST};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_CONTROL, VK_D, VK_F6, VK_K, VK_L,
    VK_MENU, VK_T,
};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRegisteredRawInputDevices, RegisterRawInputDevices, HRAWINPUT, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEHID, RIM_TYPEKEYBOARD,
    RIM_TYPEMOUSE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, RI_KEY_BREAK, RI_MOUSE_BUTTON_4_DOWN,
    RI_MOUSE_BUTTON_5_DOWN, RI_MOUSE_LEFT_BUTTON_DOWN, RI_MOUSE_MIDDLE_BUTTON_DOWN,
    RI_MOUSE_RIGHT_BUTTON_DOWN, RI_MOUSE_WHEEL,
};

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum InputEvent {
    MouseMove {
        x: i32,
        y: i32,
        hmonitor: isize,
        tick_ms: u64,
    },
    MouseClick {
        x: i32,
        y: i32,
        hmonitor: isize,
        tick_ms: u64,
    },
    KeyPress {
        fg_hwnd: isize,
        fg_hmonitor: isize,
        vkey: u16,
        is_address_bar_shortcut: bool,
        tick_ms: u64,
    },
    KeyRelease {
        vkey: u16,
        tick_ms: u64,
    },
    GamepadInput {
        fg_hmonitor: isize,
        tick_ms: u64,
    },
}

pub fn canonicalize_vkey(vkey: u16) -> u16 {
    match vkey {
        0xA0 | 0xA1 => 0x10, // VK_LSHIFT / VK_RSHIFT -> VK_SHIFT
        0xA2 | 0xA3 => 0x11, // VK_LCONTROL / VK_RCONTROL -> VK_CONTROL
        0xA4 | 0xA5 => 0x12, // VK_LMENU / VK_RMENU -> VK_MENU
        _ => vkey,
    }
}

pub fn is_vkey_currently_down(vkey: u16) -> bool {
    unsafe { (GetAsyncKeyState(canonicalize_vkey(vkey) as i32) as u16 & 0x8000) != 0 }
}

pub fn currently_pressed_keyboard_vkeys() -> HashSet<u16> {
    let mut pressed = HashSet::new();
    for vk in 0x08u16..=0xFEu16 {
        if unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 } {
            pressed.insert(canonicalize_vkey(vk));
        }
    }
    pressed
}

pub unsafe fn register_raw_input(hwnd: HWND) {
    let devices = [
        RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop
            usUsage: 0x02,     // Mouse
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop
            usUsage: 0x06,     // Keyboard
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop
            usUsage: 0x04,     // Joystick
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop
            usUsage: 0x05,     // Game Pad
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
        RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop
            usUsage: 0x08,     // Multi-axis Controller
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        },
    ];
    let _ = RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32);
}

/// Ensures our `control_hwnd` still owns `RIDEV_INPUTSINK` registration for mouse, keyboard, and gamepads.
/// Tauri's `tao` event loop calls `RegisterRawInputDevices` on init/window events, which overwrites
/// per-process registrations; calling this re-claims Raw Input cleanly.
pub unsafe fn ensure_raw_input_registered(hwnd: HWND) {
    if hwnd.is_invalid() {
        return;
    }
    let mut count = 0u32;
    let elem_sz = size_of::<RAWINPUTDEVICE>() as u32;
    let _ = GetRegisteredRawInputDevices(None, &mut count, elem_sz);

    let mut mouse_ok = false;
    let mut kbd_ok = false;
    let mut joy_ok = false;
    let mut pad_ok = false;
    let mut multi_ok = false;
    if count > 0 {
        let mut devs = vec![RAWINPUTDEVICE::default(); count as usize];
        let got = GetRegisteredRawInputDevices(Some(devs.as_mut_ptr()), &mut count, elem_sz);
        if got != u32::MAX {
            for d in devs.iter().take(got as usize) {
                if d.usUsagePage == 0x01
                    && d.hwndTarget == hwnd
                    && (d.dwFlags & RIDEV_INPUTSINK) == RIDEV_INPUTSINK
                {
                    match d.usUsage {
                        0x02 => mouse_ok = true,
                        0x06 => kbd_ok = true,
                        0x04 => joy_ok = true,
                        0x05 => pad_ok = true,
                        0x08 => multi_ok = true,
                        _ => {}
                    }
                }
            }
        }
    }

    if !mouse_ok || !kbd_ok || !joy_ok || !pad_ok || !multi_ok {
        register_raw_input(hwnd);
    }
}

pub unsafe fn handle_wm_input(
    lparam: LPARAM,
    hid_gamepad: &mut HidGamepadTracker,
    last_raw_hid_seen_ms: &AtomicU64,
) -> Option<InputEvent> {
    let hraw = HRAWINPUT(lparam.0 as *mut c_void);
    let mut size = 0u32;
    let header_sz = size_of::<RAWINPUTHEADER>() as u32;
    if GetRawInputData(hraw, RID_INPUT, None, &mut size, header_sz) != 0 || size == 0 {
        return None;
    }
    // Use a 256-byte stack buffer for typical packets (zero heap alloc on 250-1000 Hz DualSense hot path).
    let mut stack_buf = [0u64; 32];
    let mut heap_buf;
    let buf: &mut [u64] = if (size as usize) <= size_of::<[u64; 32]>() {
        &mut stack_buf
    } else {
        heap_buf = vec![0u64; (size as usize).div_ceil(size_of::<u64>())];
        &mut heap_buf
    };
    if GetRawInputData(
        hraw,
        RID_INPUT,
        Some(buf.as_mut_ptr() as *mut c_void),
        &mut size,
        header_sz,
    ) == u32::MAX
    {
        return None;
    }

    let raw = &*(buf.as_ptr() as *const RAWINPUT);
    let tick_ms = GetTickCount64();

    if raw.header.dwType == RIM_TYPEHID.0 {
        last_raw_hid_seen_ms.store(tick_ms, Ordering::Release);
        let raw_bytes =
            std::slice::from_raw_parts(buf.as_ptr() as *const u8, size as usize);
        if hid_gamepad.process_raw_hid(raw, raw_bytes, tick_ms) {
            return Some(InputEvent::GamepadInput {
                fg_hmonitor: active_gamepad_hmonitor(),
                tick_ms,
            });
        }
        return None;
    }

    if raw.header.dwType == RIM_TYPEMOUSE.0 {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST).0 as isize;
        let btn_flags = raw.data.mouse.Anonymous.Anonymous.usButtonFlags as u32;
        let is_click_or_wheel = (btn_flags
            & (RI_MOUSE_LEFT_BUTTON_DOWN
                | RI_MOUSE_RIGHT_BUTTON_DOWN
                | RI_MOUSE_MIDDLE_BUTTON_DOWN
                | RI_MOUSE_BUTTON_4_DOWN
                | RI_MOUSE_BUTTON_5_DOWN
                | RI_MOUSE_WHEEL))
            != 0;
        if is_click_or_wheel {
            return Some(InputEvent::MouseClick {
                x: pt.x,
                y: pt.y,
                hmonitor: hmon,
                tick_ms,
            });
        }
        return Some(InputEvent::MouseMove {
            x: pt.x,
            y: pt.y,
            hmonitor: hmon,
            tick_ms,
        });
    }

    if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
        let kb = raw.data.keyboard;
        let vkey = canonicalize_vkey(kb.VKey);
        if (kb.Flags as u32 & RI_KEY_BREAK) != 0 {
            return Some(InputEvent::KeyRelease { vkey, tick_ms });
        }
        let fg = GetForegroundWindow();
        let fg_hmon = if !fg.is_invalid() {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST).0 as isize
        } else {
            0
        };
        let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
        let alt = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
        let is_address_bar_shortcut = (ctrl && (vkey == VK_L.0 || vkey == VK_T.0 || vkey == VK_K.0))
            || (alt && vkey == VK_D.0)
            || vkey == VK_F6.0;

        return Some(InputEvent::KeyPress {
            fg_hwnd: fg.0 as isize,
            fg_hmonitor: fg_hmon,
            vkey,
            is_address_bar_shortcut,
            tick_ms,
        });
    }

    None
}

pub fn get_system_last_input_tick_ms() -> u64 {
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii).as_bool() {
            // GetLastInputInfo dwTime is 32-bit GetTickCount; combine safely with GetTickCount64
            let now64 = GetTickCount64();
            let now32 = now64 as u32;
            let elapsed = now32.wrapping_sub(lii.dwTime) as u64;
            now64.saturating_sub(elapsed)
        } else {
            GetTickCount64()
        }
    }
}

pub fn current_cursor_pos() -> (i32, i32, isize) {
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST).0 as isize;
        (pt.x, pt.y, hmon)
    }
}

pub fn current_foreground_hmonitor() -> isize {
    unsafe {
        let fg = GetForegroundWindow();
        if !fg.is_invalid() {
            MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST).0 as isize
        } else {
            0
        }
    }
}

pub fn active_gamepad_hmonitor() -> isize {
    let fg = current_foreground_hmonitor();
    if fg != 0 {
        fg
    } else {
        current_cursor_pos().2
    }
}

fn find_monitor_id(monitors: &[MonitorInfo], hmonitor: isize, pt: Option<(i32, i32)>) -> Option<String> {
    monitors
        .iter()
        .find(|m| m.hmonitor == hmonitor)
        .or_else(|| {
            pt.and_then(|(x, y)| monitors.iter().find(|m| m.rect.contains_point(x, y)))
        })
        .map(|m| m.id.clone())
}

pub struct ActivityTracker {
    per_monitor_last_active_ms: HashMap<String, u64>,
    global_last_active_ms: u64,
    last_raw_input_seen_ms: u64,
    last_raw_hid_seen_ms: u64,
    dimmed_cursor_anchor: HashMap<String, (i32, i32)>,
    cursor_peek_until_ms: u64,
    last_address_bar_shortcut_ms: u64,
    last_seen_sys_input_ms: u64,
    last_seen_cursor_xy: (i32, i32),
}

impl ActivityTracker {
    pub fn new(now_ms: u64) -> Self {
        Self {
            per_monitor_last_active_ms: HashMap::new(),
            global_last_active_ms: now_ms,
            last_raw_input_seen_ms: 0,
            last_raw_hid_seen_ms: 0,
            dimmed_cursor_anchor: HashMap::new(),
            cursor_peek_until_ms: 0,
            last_address_bar_shortcut_ms: 0,
            last_seen_sys_input_ms: now_ms,
            last_seen_cursor_xy: (i32::MIN, i32::MIN),
        }
    }

    pub fn record_raw_input_seen(&mut self, tick_ms: u64) {
        self.last_raw_input_seen_ms = self.last_raw_input_seen_ms.max(tick_ms);
    }

    pub fn record_raw_hid_seen(&mut self, tick_ms: u64) {
        self.last_raw_hid_seen_ms = self.last_raw_hid_seen_ms.max(tick_ms);
    }

    pub fn ensure_monitor(&mut self, monitor_id: &str, now_ms: u64) {
        self.per_monitor_last_active_ms
            .entry(monitor_id.to_string())
            .or_insert(now_ms);
    }

    pub fn set_monitor_dimmed_anchor(&mut self, monitor_id: &str, dimmed: bool, cursor: (i32, i32)) {
        if dimmed {
            self.dimmed_cursor_anchor
                .entry(monitor_id.to_string())
                .or_insert(cursor);
        } else {
            self.dimmed_cursor_anchor.remove(monitor_id);
        }
    }

    pub fn update_monitor_dimmed_anchor(&mut self, monitor_id: &str, cursor: (i32, i32)) {
        self.dimmed_cursor_anchor
            .insert(monitor_id.to_string(), cursor);
    }

    pub fn on_input(
        &mut self,
        ev: &InputEvent,
        monitors: &[MonitorInfo],
        protected_ids: &[String],
        wake_all_together: bool,
        click_only_wake: bool,
    ) -> InputOutcome {
        let mut outcome = InputOutcome::default();
        if let Some(ev_tick_ms) = match ev {
            InputEvent::MouseMove { tick_ms, .. }
            | InputEvent::MouseClick { tick_ms, .. }
            | InputEvent::KeyPress { tick_ms, .. }
            | InputEvent::KeyRelease { tick_ms, .. } => Some(*tick_ms),
            InputEvent::GamepadInput { .. } => None,
        } {
            self.record_raw_input_seen(ev_tick_ms);
        }

        match ev {
            InputEvent::MouseMove {
                x,
                y,
                hmonitor,
                tick_ms,
            } => {
                self.last_seen_cursor_xy = (*x, *y);
                let target_mon = find_monitor_id(monitors, *hmonitor, Some((*x, *y)));
                outcome.target_monitor_id = target_mon.clone();

                if let Some(ref mon_id) = target_mon {
                    // Check >= 4px jitter filter if monitor is currently dimmed
                    let mut real_move = true;
                    if let Some(&(ax, ay)) = self.dimmed_cursor_anchor.get(mon_id) {
                        let dx = (x - ax).abs();
                        let dy = (y - ay).abs();
                        if dx < 4 && dy < 4 {
                            real_move = false;
                        }
                    }

                    if real_move {
                        self.global_last_active_ms = *tick_ms;
                        outcome.real_mouse_moved = true;

                        let is_dimmed = self.dimmed_cursor_anchor.contains_key(mon_id);
                        if is_dimmed && click_only_wake {
                            // Reveal cursor for 2s without waking monitor
                            self.cursor_peek_until_ms = tick_ms + 2000;
                            outcome.cursor_temp_reveal = true;
                        } else {
                            self.wake_monitor(mon_id, *tick_ms, protected_ids, wake_all_together);
                        }
                    }
                }
            }
            InputEvent::MouseClick {
                x,
                y,
                hmonitor,
                tick_ms,
            } => {
                self.last_seen_cursor_xy = (*x, *y);
                self.global_last_active_ms = *tick_ms;
                outcome.real_mouse_moved = true;
                outcome.clicked_or_keyed = true;
                if let Some(mon_id) = find_monitor_id(monitors, *hmonitor, Some((*x, *y))) {
                    outcome.target_monitor_id = Some(mon_id.clone());
                    self.wake_monitor(&mon_id, *tick_ms, protected_ids, wake_all_together);
                }
            }
            InputEvent::KeyPress {
                fg_hmonitor,
                is_address_bar_shortcut,
                tick_ms,
                ..
            } => {
                self.global_last_active_ms = *tick_ms;
                outcome.clicked_or_keyed = true;
                if *is_address_bar_shortcut {
                    self.last_address_bar_shortcut_ms = *tick_ms;
                    outcome.address_bar_shortcut = true;
                }
                if let Some(mon_id) = find_monitor_id(monitors, *fg_hmonitor, None) {
                    outcome.target_monitor_id = Some(mon_id.clone());
                    self.wake_monitor(&mon_id, *tick_ms, protected_ids, wake_all_together);
                } else if wake_all_together {
                    for pid in protected_ids {
                        self.per_monitor_last_active_ms.insert(pid.clone(), *tick_ms);
                    }
                }
            }
            InputEvent::KeyRelease { .. } => {}
            InputEvent::GamepadInput {
                fg_hmonitor,
                tick_ms,
            } => {
                self.global_last_active_ms = self.global_last_active_ms.max(*tick_ms);
                outcome.clicked_or_keyed = true;
                outcome.is_gamepad = true;
                if let Some(mon_id) = find_monitor_id(monitors, *fg_hmonitor, None) {
                    outcome.target_monitor_id = Some(mon_id.clone());
                    self.wake_monitor(&mon_id, *tick_ms, protected_ids, wake_all_together);
                } else if wake_all_together {
                    for pid in protected_ids {
                        self.per_monitor_last_active_ms
                            .insert(pid.clone(), *tick_ms);
                        self.dimmed_cursor_anchor.remove(pid);
                    }
                }
            }
        }
        outcome
    }

    /// Fallback activity sync using `GetLastInputInfo` in case Raw Input was intercepted or delayed.
    pub fn sync_from_system_fallback(
        &mut self,
        monitors: &[MonitorInfo],
        protected_ids: &[String],
        wake_all_together: bool,
        click_only_wake: bool,
        cursor_xy_hmon: (i32, i32, isize),
    ) -> InputOutcome {
        let sys_last_ms = get_system_last_input_tick_ms();
        let fg_hmon = current_foreground_hmonitor();
        self.apply_system_input_tick(
            sys_last_ms,
            fg_hmon,
            monitors,
            protected_ids,
            wake_all_together,
            click_only_wake,
            cursor_xy_hmon,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn apply_system_input_tick(
        &mut self,
        sys_last_ms: u64,
        fg_hmonitor: isize,
        monitors: &[MonitorInfo],
        protected_ids: &[String],
        wake_all_together: bool,
        click_only_wake: bool,
        cursor_xy_hmon: (i32, i32, isize),
    ) -> InputOutcome {
        let (cx, cy, chmon) = cursor_xy_hmon;
        let mut outcome = InputOutcome::default();

        if sys_last_ms <= self.last_seen_sys_input_ms {
            self.last_seen_cursor_xy = (cx, cy);
            return outcome;
        }
        self.last_seen_sys_input_ms = sys_last_ms;

        // If Raw Input (including idle streaming HID gamepads) already processed this recent input, skip duplicate work
        if self
            .last_raw_input_seen_ms
            .max(self.last_raw_hid_seen_ms)
            .max(self.global_last_active_ms)
            >= sys_last_ms.saturating_sub(250)
        {
            self.last_seen_cursor_xy = (cx, cy);
            return outcome;
        }

        let cursor_moved = (cx, cy) != self.last_seen_cursor_xy
            && self.last_seen_cursor_xy.0 != i32::MIN;
        self.last_seen_cursor_xy = (cx, cy);

        if cursor_moved {
            let ev = InputEvent::MouseMove {
                x: cx,
                y: cy,
                hmonitor: chmon,
                tick_ms: sys_last_ms,
            };
            let prev_raw = self.last_raw_input_seen_ms;
            outcome = self.on_input(
                &ev,
                monitors,
                protected_ids,
                wake_all_together,
                click_only_wake,
            );
            self.last_raw_input_seen_ms = prev_raw;
        } else {
            // Keyboard press or mouse click without cursor movement
            let target_hmon = if fg_hmonitor != 0 { fg_hmonitor } else { chmon };
            let mon_id = find_monitor_id(monitors, target_hmon, Some((cx, cy)));
            self.global_last_active_ms = sys_last_ms;
            outcome.clicked_or_keyed = true;
            outcome.target_monitor_id = mon_id.clone();
            if let Some(id) = mon_id {
                self.wake_monitor(&id, sys_last_ms, protected_ids, wake_all_together);
            } else if wake_all_together {
                for pid in protected_ids {
                    self.per_monitor_last_active_ms.insert(pid.clone(), sys_last_ms);
                    self.dimmed_cursor_anchor.remove(pid);
                }
            }
        }

        outcome
    }

    pub fn wake_monitor(
        &mut self,
        monitor_id: &str,
        tick_ms: u64,
        protected_ids: &[String],
        wake_all_together: bool,
    ) {
        if wake_all_together {
            for pid in protected_ids {
                self.per_monitor_last_active_ms.insert(pid.clone(), tick_ms);
                self.dimmed_cursor_anchor.remove(pid);
            }
        } else {
            self.per_monitor_last_active_ms
                .insert(monitor_id.to_string(), tick_ms);
            self.dimmed_cursor_anchor.remove(monitor_id);
        }
    }

    pub fn idle_sec_for(&self, monitor_id: &str, now_ms: u64) -> u64 {
        let last = self
            .per_monitor_last_active_ms
            .get(monitor_id)
            .copied()
            .unwrap_or(now_ms);
        now_ms.saturating_sub(last) / 1000
    }

    pub fn global_idle_sec(&self, now_ms: u64) -> u64 {
        let sys_last = get_system_last_input_tick_ms();
        self.global_idle_sec_with_sys(now_ms, sys_last)
    }

    pub fn global_idle_sec_with_sys(&self, now_ms: u64, sys_last: u64) -> u64 {
        let hid_streaming = self.last_raw_hid_seen_ms >= sys_last.saturating_sub(1000);
        let best = if hid_streaming {
            self.global_last_active_ms
        } else {
            self.global_last_active_ms.max(sys_last)
        };
        now_ms.saturating_sub(best) / 1000
    }

    pub fn is_cursor_peek_active(&self, now_ms: u64) -> bool {
        now_ms < self.cursor_peek_until_ms
    }

    pub fn address_bar_recently_focused(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.last_address_bar_shortcut_ms) < 5000
    }
}

#[derive(Debug, Default)]
pub struct InputOutcome {
    pub real_mouse_moved: bool,
    pub clicked_or_keyed: bool,
    pub is_gamepad: bool,
    pub cursor_temp_reveal: bool,
    pub address_bar_shortcut: bool,
    pub target_monitor_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitors::RectI;

    fn test_monitors() -> Vec<MonitorInfo> {
        vec![
            MonitorInfo {
                id: "MON_1".to_string(),
                device_path: "DEV1".to_string(),
                friendly_name: "OLED 1".to_string(),
                gdi_name: "\\\\.\\DISPLAY1".to_string(),
                hmonitor: 101,
                rect: RectI { left: 0, top: 0, right: 2560, bottom: 1440 },
                work_area: RectI { left: 0, top: 0, right: 2560, bottom: 1400 },
                dpi_scale: 1.0,
                refresh_hz: 240,
                is_primary: true,
                hdr_supported: true,
                hdr_enabled: false,
                acm_enabled: false,
                adapter_id_low: 0,
                adapter_id_high: 0,
                source_id: 0,
                target_id: 1,
            },
            MonitorInfo {
                id: "MON_2".to_string(),
                device_path: "DEV2".to_string(),
                friendly_name: "LCD 2".to_string(),
                gdi_name: "\\\\.\\DISPLAY2".to_string(),
                hmonitor: 202,
                rect: RectI { left: 2560, top: 0, right: 4480, bottom: 1080 },
                work_area: RectI { left: 2560, top: 0, right: 4480, bottom: 1040 },
                dpi_scale: 1.0,
                refresh_hz: 60,
                is_primary: false,
                hdr_supported: false,
                hdr_enabled: false,
                acm_enabled: false,
                adapter_id_low: 0,
                adapter_id_high: 0,
                source_id: 0,
                target_id: 2,
            },
        ]
    }

    #[test]
    fn mouse_move_jitter_filter_and_wake() {
        let mons = test_monitors();
        let prot = vec!["MON_1".to_string()];
        let mut tracker = ActivityTracker::new(1000);
        tracker.ensure_monitor("MON_1", 1000);

        // Anchor at (500, 500) while dimmed
        tracker.set_monitor_dimmed_anchor("MON_1", true, (500, 500));

        // 2px jitter should NOT wake
        let out_jitter = tracker.on_input(
            &InputEvent::MouseMove { x: 502, y: 501, hmonitor: 101, tick_ms: 5000 },
            &mons,
            &prot,
            false,
            false,
        );
        assert!(!out_jitter.real_mouse_moved);
        assert_eq!(tracker.idle_sec_for("MON_1", 5000), 4);

        // >= 4px real move DOES wake
        let out_real = tracker.on_input(
            &InputEvent::MouseMove { x: 505, y: 500, hmonitor: 101, tick_ms: 6000 },
            &mons,
            &prot,
            false,
            false,
        );
        assert!(out_real.real_mouse_moved);
        assert_eq!(tracker.idle_sec_for("MON_1", 6000), 0);
    }

    #[test]
    fn click_only_wake_peeks_cursor_on_move_and_wakes_on_key() {
        let mons = test_monitors();
        let prot = vec!["MON_1".to_string()];
        let mut tracker = ActivityTracker::new(1000);
        tracker.ensure_monitor("MON_1", 1000);
        tracker.set_monitor_dimmed_anchor("MON_1", true, (500, 500));

        // Move reveals cursor temporarily without waking MON_1
        let out_move = tracker.on_input(
            &InputEvent::MouseMove { x: 600, y: 500, hmonitor: 101, tick_ms: 5000 },
            &mons,
            &prot,
            false,
            true,
        );
        assert!(out_move.cursor_temp_reveal);
        assert!(tracker.is_cursor_peek_active(6000));
        assert_eq!(tracker.idle_sec_for("MON_1", 6000), 5);

        // Keypress wakes MON_1
        let out_key = tracker.on_input(
            &InputEvent::KeyPress {
                fg_hwnd: 1,
                fg_hmonitor: 101,
                vkey: 0x41,
                is_address_bar_shortcut: false,
                tick_ms: 7000,
            },
            &mons,
            &prot,
            false,
            true,
        );
        assert!(out_key.clicked_or_keyed);
        assert_eq!(tracker.idle_sec_for("MON_1", 7000), 0);
    }

    #[test]
    fn system_fallback_resets_idle_on_keyboard_and_mouse() {
        let mons = test_monitors();
        let prot = vec!["MON_1".to_string()];
        let mut tracker = ActivityTracker::new(1000);
        tracker.ensure_monitor("MON_1", 1000);

        // Initialize cursor position at 1000ms
        tracker.apply_system_input_tick(1000, 101, &mons, &prot, false, false, (400, 400, 101));

        // Keyboard activity at 50_000ms (cursor didn't move)
        let out_kb = tracker.apply_system_input_tick(50_000, 101, &mons, &prot, false, false, (400, 400, 101));
        assert!(out_kb.clicked_or_keyed);
        assert_eq!(tracker.idle_sec_for("MON_1", 50_000), 0);

        // Mouse move at 60_000ms
        let out_mouse = tracker.apply_system_input_tick(60_000, 101, &mons, &prot, false, false, (450, 400, 101));
        assert!(out_mouse.real_mouse_moved);
        assert_eq!(tracker.idle_sec_for("MON_1", 60_000), 0);
    }

    #[test]
    fn canonicalize_vkey_maps_sided_modifiers() {
        assert_eq!(canonicalize_vkey(0xA0), 0x10);
        assert_eq!(canonicalize_vkey(0xA1), 0x10);
        assert_eq!(canonicalize_vkey(0xA2), 0x11);
        assert_eq!(canonicalize_vkey(0xA3), 0x11);
        assert_eq!(canonicalize_vkey(0xA4), 0x12);
        assert_eq!(canonicalize_vkey(0xA5), 0x12);
        assert_eq!(canonicalize_vkey(b'P' as u16), b'P' as u16);
    }

    #[test]
    fn key_release_does_not_wake_or_trigger_system_fallback() {
        let mons = test_monitors();
        let prot = vec!["MON_1".to_string()];
        let mut tracker = ActivityTracker::new(1000);
        tracker.ensure_monitor("MON_1", 1000);
        tracker.apply_system_input_tick(1000, 101, &mons, &prot, false, false, (400, 400, 101));

        // KeyRelease > 250ms later should not wake monitor or mark clicked_or_keyed
        let out_rel = tracker.on_input(
            &InputEvent::KeyRelease {
                vkey: 0x11,
                tick_ms: 5000,
            },
            &mons,
            &prot,
            false,
            false,
        );
        assert!(!out_rel.clicked_or_keyed);
        assert!(!out_rel.real_mouse_moved);
        assert_eq!(tracker.idle_sec_for("MON_1", 5000), 4);

        // Subsequent GetLastInputInfo tick at 5000ms must be recognized as already seen by Raw Input
        let out_sys = tracker.apply_system_input_tick(
            5000,
            101,
            &mons,
            &prot,
            false,
            false,
            (400, 400, 101),
        );
        assert!(!out_sys.clicked_or_keyed);
        assert!(!out_sys.real_mouse_moved);
        assert_eq!(tracker.idle_sec_for("MON_1", 5000), 4);
    }

    #[test]
    fn gamepad_input_resets_idle_and_wakes_click_only_monitor() {
        let mons = test_monitors();
        let prot = vec!["MON_1".to_string()];
        let mut tracker = ActivityTracker::new(1000);
        tracker.ensure_monitor("MON_1", 1000);
        tracker.set_monitor_dimmed_anchor("MON_1", true, (500, 500));

        let out_gp = tracker.on_input(
            &InputEvent::GamepadInput {
                fg_hmonitor: 101,
                tick_ms: 8000,
            },
            &mons,
            &prot,
            false,
            true,
        );
        assert!(out_gp.clicked_or_keyed);
        assert!(out_gp.is_gamepad);
        assert_eq!(out_gp.target_monitor_id.as_deref(), Some("MON_1"));
        assert_eq!(tracker.idle_sec_for("MON_1", 8000), 0);
    }

    #[test]
    fn streaming_idle_hid_suppresses_false_system_fallback_and_global_idle() {
        let mons = test_monitors();
        let prot = vec!["MON_1".to_string()];
        let mut tracker = ActivityTracker::new(1000);
        tracker.ensure_monitor("MON_1", 1000);
        tracker.apply_system_input_tick(1000, 101, &mons, &prot, false, false, (400, 400, 101));

        // Untouched streaming DualSense updates last_raw_hid_seen_ms and bumps GetLastInputInfo()
        tracker.record_raw_hid_seen(10_000);
        let out_sys = tracker.apply_system_input_tick(
            10_000,
            101,
            &mons,
            &prot,
            false,
            false,
            (400, 400, 101),
        );
        assert!(!out_sys.clicked_or_keyed);
        assert!(!out_sys.real_mouse_moved);
        assert_eq!(tracker.idle_sec_for("MON_1", 10_000), 9);
        assert_eq!(tracker.global_idle_sec_with_sys(10_000, 10_000), 9);

        // Real GamepadInput at 12_000ms resets both monitor and global idle
        let out_gp = tracker.on_input(
            &InputEvent::GamepadInput {
                fg_hmonitor: 101,
                tick_ms: 12_000,
            },
            &mons,
            &prot,
            false,
            false,
        );
        assert!(out_gp.clicked_or_keyed);
        assert_eq!(tracker.idle_sec_for("MON_1", 12_000), 0);
        assert_eq!(tracker.global_idle_sec_with_sys(12_000, 12_000), 0);
    }
}
