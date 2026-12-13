use crate::config::{AppConfig, RuntimeState};
use crate::context::MonitorContext;
use crate::monitors::MonitorInfo;
use crate::watchdog::WatchdogController;
use std::collections::{HashMap, HashSet};
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateCursor, SetSystemCursor, SystemParametersInfoW, OCR_APPSTARTING, OCR_CROSS, OCR_HAND,
    OCR_IBEAM, OCR_NO, OCR_NORMAL, OCR_SIZEALL, OCR_SIZENESW, OCR_SIZENS, OCR_SIZENWSE,
    OCR_SIZEWE, OCR_UP, OCR_WAIT, SPIF_SENDCHANGE, SPI_SETCURSORS, SYSTEM_CURSOR_ID,
};

const SYSTEM_CURSOR_IDS: &[SYSTEM_CURSOR_ID] = &[
    OCR_NORMAL,
    OCR_IBEAM,
    OCR_WAIT,
    OCR_CROSS,
    OCR_UP,
    OCR_SIZENWSE,
    OCR_SIZENESW,
    OCR_SIZEWE,
    OCR_SIZENS,
    OCR_SIZEALL,
    OCR_NO,
    OCR_HAND,
    OCR_APPSTARTING,
];

#[derive(Debug, Default)]
pub struct CursorHider {
    pub cursors_hidden: bool,
}

impl CursorHider {
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        blacked_out_ids: &HashSet<String>,
        contexts: &HashMap<String, MonitorContext>,
        cursor_hmonitor: isize,
        global_idle_sec: u64,
        cursor_peek_active: bool,
        paused: bool,
        session_locked: bool,
        state: &mut RuntimeState,
        watchdog: &mut WatchdogController,
    ) {
        let cursor_mon_id = monitors
            .iter()
            .find(|m| m.hmonitor == cursor_hmonitor)
            .map(|m| m.id.as_str());

        let cursor_on_blacked_out = cursor_mon_id.is_some_and(|id| blacked_out_ids.contains(id));

        // Always hide cursor while it sits on a blacked-out monitor (unless session locked)
        if cursor_on_blacked_out && !session_locked {
            if !self.cursors_hidden {
                state.dirty_cursors_hidden = true;
                watchdog.ensure_running_and_save_state(state);
                blank_system_cursors();
                self.cursors_hidden = true;
            }
            return;
        }

        let comp_game_active = contexts
            .values()
            .any(|&c| c == MonitorContext::CompGame);

        if !cfg.oled_care.hide_cursor
            || cfg.oled_care.desktop_cursor_idle_sec == 0
            || paused
            || session_locked
            || comp_game_active
            || cursor_peek_active
        {
            self.restore_if_needed(state);
            return;
        }

        let cursor_on_protected = cursor_mon_id.is_some_and(|id| protected_set.contains(id));

        if !cursor_on_protected || global_idle_sec < cfg.oled_care.desktop_cursor_idle_sec as u64 {
            self.restore_if_needed(state);
            return;
        }

        if !self.cursors_hidden {
            state.dirty_cursors_hidden = true;
            watchdog.ensure_running_and_save_state(state);
            blank_system_cursors();
            self.cursors_hidden = true;
        }
    }

    pub fn restore_if_needed(&mut self, state: &mut RuntimeState) {
        if self.cursors_hidden || state.dirty_cursors_hidden {
            restore_system_cursors();
            self.cursors_hidden = false;
            state.dirty_cursors_hidden = false;
        }
    }
}

pub fn blank_system_cursors() {
    // 1x1 transparent cursor (AND mask = 0xFF, XOR mask = 0x00)
    let and_mask: [u8; 4] = [0xFF, 0x00, 0x00, 0x00];
    let xor_mask: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    unsafe {
        for &id in SYSTEM_CURSOR_IDS {
            if let Ok(hcur) = CreateCursor(
                HINSTANCE::default(),
                0,
                0,
                1,
                1,
                and_mask.as_ptr() as *const _,
                xor_mask.as_ptr() as *const _,
            ) {
                // SetSystemCursor destroys the passed HCURSOR when done
                let _ = SetSystemCursor(hcur, id);
            }
        }
    }
}

pub fn restore_system_cursors() {
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETCURSORS, 0, None, SPIF_SENDCHANGE);
    }
}
