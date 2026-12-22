pub mod gamepad;
pub mod input;
pub mod media;
pub mod power;

use crate::config::RulesConfig;
use crate::context::media::{MediaSessionState, MediaSnapshot, SustainedBrowserAudio};
use crate::monitors::{monitor_for_rect, MonitorInfo, RectI};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::core::PWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    IsZoomed, GWL_EXSTYLE, WS_EX_TOOLWINDOW,
};

pub const BUILTIN_BROWSER_EXES: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "firefox.exe",
    "vivaldi.exe",
    "zen.exe",
    "opera.exe",
    "opera_gx.exe",
    "arc.exe",
    "librewolf.exe",
    "waterfox.exe",
    "floorp.exe",
    "thorium.exe",
    "chromium.exe",
    "mullvad.exe",
    "duckduckgo.exe",
    "browser.exe",
];

const KNOWN_MEDIA_PLAYER_EXES: &[&str] = &[
    "vlc.exe",
    "mpv.exe",
    "mpc-hc64.exe",
    "mpc-hc.exe",
    "mpc-be64.exe",
    "potplayermini64.exe",
    "potplayermini.exe",
    "kodi.exe",
    "plex.exe",
    "jellyfinmediaplayer.exe",
    "video.ui.exe",
    "wmplayer.exe",
];

const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Windows.UI.Core.CoreWindow",
    "ApplicationFrameWindow",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorContext {
    CompGame,
    NormalGame,
    MoviePlaying,
    MoviePaused,
    Desktop,
}

impl MonitorContext {
    #[allow(dead_code)]
    pub fn label(&self) -> &'static str {
        match self {
            MonitorContext::CompGame => "Competitive Game",
            MonitorContext::NormalGame => "Normal Game",
            MonitorContext::MoviePlaying => "Video Playing",
            MonitorContext::MoviePaused => "Video Paused",
            MonitorContext::Desktop => "Desktop",
        }
    }
}

#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    pub exe: String,
    pub class_name: String,
    pub title: String,
    pub rect: RectI,
    pub is_maximized: bool,
    pub is_foreground: bool,
    pub monitor_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunningAppInfo {
    pub exe: String,
    pub title: String,
    pub pid: u32,
}

pub fn is_browser_exe(exe_lower: &str, extra: &[String]) -> bool {
    BUILTIN_BROWSER_EXES.contains(&exe_lower) || extra.iter().any(|e| e == exe_lower)
}

pub fn is_known_media_player(exe_lower: &str) -> bool {
    KNOWN_MEDIA_PLAYER_EXES.contains(&exe_lower)
}

pub fn is_browser_window_class(class_name: &str) -> bool {
    class_name.starts_with("Chrome_") || class_name == "MozillaWindowClass"
}

pub fn enumerate_visible_windows(monitors: &[MonitorInfo]) -> Vec<WindowInfo> {
    let mut temp_cache = HashMap::new();
    enumerate_visible_windows_cached(monitors, &mut temp_cache)
}

pub fn enumerate_visible_windows_cached(
    monitors: &[MonitorInfo],
    pid_exe_cache: &mut HashMap<u32, String>,
) -> Vec<WindowInfo> {
    let fg = unsafe { GetForegroundWindow().0 as isize };
    let own_pid = std::process::id();
    let mut raw_hwnds: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_wnd_cb),
            LPARAM(&mut raw_hwnds as *mut _ as isize),
        );
    }

    let mut seen_pids: HashSet<u32> = HashSet::new();
    let mut out = Vec::with_capacity(raw_hwnds.len());

    for hwnd in raw_hwnds {
        unsafe {
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                continue;
            }
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex & WS_EX_TOOLWINDOW.0) != 0 {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == own_pid {
                continue;
            }

            let mut cloaked: u32 = 0;
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                &mut cloaked as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
                && cloaked != 0
            {
                continue;
            }

            let mut rect = RECT::default();
            if DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut rect as *mut RECT as *mut c_void,
                std::mem::size_of::<RECT>() as u32,
            )
            .is_err()
            {
                if GetWindowRect(hwnd, &mut rect).is_err() {
                    continue;
                }
            }
            let r = RectI::from(rect);
            if r.width() <= 1 || r.height() <= 1 {
                continue;
            }

            seen_pids.insert(pid);
            let exe = pid_exe_cache
                .entry(pid)
                .or_insert_with(|| query_exe_name(pid))
                .clone();
            if exe.is_empty() {
                continue;
            }

            let mut class_buf = [0u16; 128];
            let clen = GetClassNameW(hwnd, &mut class_buf);
            let class_name = String::from_utf16_lossy(&class_buf[..clen.max(0) as usize]);

            let title_len = GetWindowTextLengthW(hwnd);
            let title = if title_len > 0 {
                let mut tbuf = vec![0u16; (title_len + 1) as usize];
                let got = GetWindowTextW(hwnd, &mut tbuf);
                String::from_utf16_lossy(&tbuf[..got.max(0) as usize])
            } else {
                String::new()
            };

            let monitor_id = monitor_for_rect(monitors, &r).map(|m| m.id.clone());

            out.push(WindowInfo {
                hwnd: hwnd.0 as isize,
                pid,
                exe,
                class_name,
                title,
                rect: r,
                is_maximized: IsZoomed(hwnd).as_bool(),
                is_foreground: hwnd.0 as isize == fg,
                monitor_id,
            });
        }
    }

    pid_exe_cache.retain(|pid, _| seen_pids.contains(pid));
    out
}

unsafe extern "system" fn enum_wnd_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<HWND>);
    list.push(hwnd);
    TRUE
}

pub fn query_exe_name(pid: u32) -> String {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if !ok || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/'])
            .next()
            .unwrap_or(&full)
            .to_ascii_lowercase()
    }
}

pub fn list_running_apps(monitors: &[MonitorInfo]) -> Vec<RunningAppInfo> {
    let wins = enumerate_visible_windows(monitors);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for w in wins {
        if SHELL_CLASSES.contains(&w.class_name.as_str()) {
            continue;
        }
        if seen.insert(w.exe.clone()) {
            out.push(RunningAppInfo {
                exe: w.exe,
                title: w.title,
                pid: w.pid,
            });
        }
    }
    out.sort_by(|a, b| a.exe.cmp(&b.exe));
    out
}

pub fn window_covers_monitor_fullscreen(win: &WindowInfo, mon: &MonitorInfo) -> bool {
    let mon_area = mon.rect.width() as i64 * mon.rect.height() as i64;
    if mon_area <= 0 {
        return false;
    }
    let inter = win.rect.intersection_area(&mon.rect);
    (inter as f64 / mon_area as f64) >= 0.98
}

#[derive(Debug, Default)]
pub struct ContextClassifier {
    /// MonitorId -> last time (ms) a video was actively playing on that monitor
    last_video_playing_ms: HashMap<String, u64>,
    pub sustained_browser_audio: SustainedBrowserAudio,
}

impl ContextClassifier {
    const MOVIE_PAUSED_HISTORY_MS: u64 = 30 * 60 * 1000; // 30 minutes

    pub fn classify_all(
        &mut self,
        monitors: &[MonitorInfo],
        windows: &[WindowInfo],
        rules: &RulesConfig,
        media: &MediaSnapshot,
        display_requested_by_app: bool,
        now_ms: u64,
    ) -> HashMap<String, MonitorContext> {
        let mut active_pids = HashSet::new();
        for w in windows {
            active_pids.insert(w.pid);
        }
        self.sustained_browser_audio.prune_except(&active_pids);

        // Update sustained browser audio per browser PID
        let mut browser_sustained_pids = HashSet::new();
        for w in windows {
            if is_browser_exe(&w.exe, &rules.extra_browser_exes) {
                let audible = media.active_audio_pids.contains(&w.pid);
                if self
                    .sustained_browser_audio
                    .update(w.pid, audible, now_ms)
                {
                    browser_sustained_pids.insert(w.pid);
                }
            }
        }

        let mut out = HashMap::new();
        for mon in monitors {
            let mon_wins: Vec<&WindowInfo> = windows
                .iter()
                .filter(|w| w.monitor_id.as_deref() == Some(&mon.id))
                .collect();

            let ctx = self.classify_monitor(
                mon,
                &mon_wins,
                rules,
                media,
                &browser_sustained_pids,
                display_requested_by_app,
                now_ms,
            );
            out.insert(mon.id.clone(), ctx);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn classify_monitor(
        &mut self,
        mon: &MonitorInfo,
        wins: &[&WindowInfo],
        rules: &RulesConfig,
        media: &MediaSnapshot,
        browser_sustained_pids: &HashSet<u32>,
        display_requested_by_app: bool,
        now_ms: u64,
    ) -> MonitorContext {
        // 1. Competitive game
        for w in wins {
            if rules.comp_game_exes.contains(&w.exe)
                && (w.is_foreground || window_covers_monitor_fullscreen(w, mon))
            {
                return MonitorContext::CompGame;
            }
        }

        // 2. Normal game (explicit list or auto-detected >=98% fullscreen non-browser/non-shell/non-media)
        for w in wins {
            if rules.normal_game_exes.contains(&w.exe)
                && (w.is_foreground || window_covers_monitor_fullscreen(w, mon))
            {
                return MonitorContext::NormalGame;
            }
            if window_covers_monitor_fullscreen(w, mon)
                && !SHELL_CLASSES.contains(&w.class_name.as_str())
                && !is_browser_exe(&w.exe, &rules.extra_browser_exes)
                && !is_known_media_player(&w.exe)
            {
                return MonitorContext::NormalGame;
            }
        }

        // 3. Movie Playing (GSMTC Playing, or WASAPI sustained browser audio / media player audio, or ES_DISPLAY_REQUIRED with fullscreen media)
        let mut has_paused_media_window = false;
        let mut has_media_or_browser = false;

        for w in wins {
            let is_browser = is_browser_exe(&w.exe, &rules.extra_browser_exes);
            let is_player = is_known_media_player(&w.exe);
            if !is_browser && !is_player {
                continue;
            }
            has_media_or_browser = true;

            if let Some(st) = media.gsmtc_by_exe.get(&w.exe) {
                match st {
                    MediaSessionState::Playing => {
                        self.last_video_playing_ms.insert(mon.id.clone(), now_ms);
                        return MonitorContext::MoviePlaying;
                    }
                    MediaSessionState::Paused => {
                        has_paused_media_window = true;
                    }
                }
            }

            if is_browser && browser_sustained_pids.contains(&w.pid) {
                self.last_video_playing_ms.insert(mon.id.clone(), now_ms);
                return MonitorContext::MoviePlaying;
            }

            if is_player && media.active_audio_pids.contains(&w.pid) {
                self.last_video_playing_ms.insert(mon.id.clone(), now_ms);
                return MonitorContext::MoviePlaying;
            }

            if display_requested_by_app && window_covers_monitor_fullscreen(w, mon) {
                self.last_video_playing_ms.insert(mon.id.clone(), now_ms);
                return MonitorContext::MoviePlaying;
            }
        }

        // 4. Movie Paused (explicit GSMTC Paused or stopped within 30 minutes while media/browser window remains open)
        if has_paused_media_window {
            return MonitorContext::MoviePaused;
        }
        if has_media_or_browser {
            if let Some(&last_ms) = self.last_video_playing_ms.get(&mon.id) {
                if now_ms.saturating_sub(last_ms) <= Self::MOVIE_PAUSED_HISTORY_MS {
                    return MonitorContext::MoviePaused;
                }
            }
        }

        MonitorContext::Desktop
    }
}
