use crate::config::HotkeysConfig;
use std::collections::HashSet;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum HotkeyAction {
    OpenSettings = 1,
    ToggleManualDim = 2,
    ToggleManualBlackout = 3,
    TogglePause = 4,
    PeekUndim = 5,
    ToggleHdr = 6,
    ToggleBrowserDim = 7,
    ToggleTaskbarDim = 8,
    EmergencyRestoreCursor = 9,
    ToggleMonitorHdr = 10,
}

impl HotkeyAction {
    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            1 => Some(Self::OpenSettings),
            2 => Some(Self::ToggleManualDim),
            3 => Some(Self::ToggleManualBlackout),
            4 => Some(Self::TogglePause),
            5 => Some(Self::PeekUndim),
            6 => Some(Self::ToggleHdr),
            7 => Some(Self::ToggleBrowserDim),
            8 => Some(Self::ToggleTaskbarDim),
            9 => Some(Self::EmergencyRestoreCursor),
            10 => Some(Self::ToggleMonitorHdr),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct HotkeyBindings {
    pub pairs: Vec<(HotkeyAction, String)>,
    registered_ids: HashSet<i32>,
}

impl HotkeyBindings {
    pub fn from_config(cfg: &HotkeysConfig) -> Self {
        Self {
            pairs: vec![
                (HotkeyAction::OpenSettings, cfg.open_settings.clone()),
                (HotkeyAction::ToggleManualDim, cfg.toggle_manual_dim.clone()),
                (
                    HotkeyAction::ToggleManualBlackout,
                    cfg.toggle_manual_blackout.clone(),
                ),
                (HotkeyAction::TogglePause, cfg.toggle_pause.clone()),
                (HotkeyAction::PeekUndim, cfg.peek_undim.clone()),
                (HotkeyAction::ToggleHdr, cfg.toggle_hdr.clone()),
                (HotkeyAction::ToggleBrowserDim, cfg.toggle_browser_dim.clone()),
                (HotkeyAction::ToggleTaskbarDim, cfg.toggle_taskbar_dim.clone()),
                (
                    HotkeyAction::EmergencyRestoreCursor,
                    cfg.emergency_restore_cursor.clone(),
                ),
                (
                    HotkeyAction::ToggleMonitorHdr,
                    cfg.toggle_monitor_hdr.clone(),
                ),
            ],
            registered_ids: HashSet::new(),
        }
    }

    pub unsafe fn apply(&mut self, hwnd: HWND, new_bindings: HotkeyBindings) {
        self.unregister_all(hwnd);
        self.pairs = new_bindings.pairs;
        for (action, chord) in &self.pairs {
            let trimmed = chord.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((mods, vk)) = parse_hotkey_chord(trimmed) {
                let id = *action as i32;
                if RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, vk).is_ok() {
                    self.registered_ids.insert(id);
                } else {
                    tracing::warn!("Failed to register hotkey '{}' (id={})", trimmed, id);
                }
            }
        }
    }

    pub unsafe fn unregister_all(&mut self, hwnd: HWND) {
        for id in self.registered_ids.drain() {
            let _ = UnregisterHotKey(hwnd, id);
        }
    }
}

pub fn parse_hotkey_chord(chord: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let trimmed = chord.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut vk: Option<u32> = None;

    for part in trimmed.split('+') {
        let p = part.trim().to_ascii_lowercase();
        match p.as_str() {
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "alt" => mods |= MOD_ALT,
            "shift" => mods |= MOD_SHIFT,
            "win" | "super" | "meta" => mods |= MOD_WIN,
            other => {
                vk = parse_vk(other);
            }
        }
    }

    vk.map(|k| (mods, k))
}

fn parse_vk(key: &str) -> Option<u32> {
    if key.len() == 1 {
        let ch = key.bytes().next().unwrap();
        if ch.is_ascii_lowercase() {
            return Some((ch - b'a' + b'A') as u32);
        }
        if ch.is_ascii_digit() {
            return Some(ch as u32);
        }
        return match ch {
            b'-' | b'_' => Some(0xBD),
            b'=' | b'+' => Some(0xBB),
            b'[' => Some(0xDB),
            b']' => Some(0xDD),
            b';' => Some(0xBA),
            b'\'' => Some(0xDE),
            b',' => Some(0xBC),
            b'.' => Some(0xBE),
            b'/' => Some(0xBF),
            b'\\' => Some(0xDC),
            b'`' => Some(0xC0),
            _ => None,
        };
    }

    if let Some(rest) = key.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + (n - 1));
            }
        }
    }

    match key {
        "space" => Some(0x20),
        "tab" => Some(0x09),
        "enter" | "return" => Some(0x0D),
        "esc" | "escape" => Some(0x1B),
        "backspace" => Some(0x08),
        "delete" | "del" => Some(0x2E),
        "insert" | "ins" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" | "pgup" => Some(0x21),
        "pagedown" | "pgdn" => Some(0x22),
        "up" | "arrowup" => Some(0x26),
        "down" | "arrowdown" => Some(0x28),
        "left" | "arrowleft" => Some(0x25),
        "right" | "arrowright" => Some(0x27),
        "pause" => Some(0x13),
        "printscreen" | "prtsc" => Some(0x2C),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_chord_parsing_and_empty_unbind() {
        assert!(parse_hotkey_chord("").is_none());
        assert!(parse_hotkey_chord("   ").is_none());
        let (m, k) = parse_hotkey_chord("Ctrl+Alt+S").unwrap();
        assert_eq!(m, MOD_CONTROL | MOD_ALT);
        assert_eq!(k, b'S' as u32);

        let (m2, k2) = parse_hotkey_chord("Ctrl+Shift+F12").unwrap();
        assert_eq!(m2, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(k2, 0x70 + 11);
    }
}
