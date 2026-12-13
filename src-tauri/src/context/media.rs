use std::collections::{HashMap, HashSet};
use windows::core::Interface;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
    MMDeviceEnumerator,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

const AUDIO_ONLY_EXES: &[&str] = &[
    "spotify.exe",
    "foobar2000.exe",
    "musicbee.exe",
    "itunes.exe",
    "aimp.exe",
    "winamp.exe",
    "tidal.exe",
    "applemusic.exe",
    "clementine.exe",
    "mediamonkey.exe",
    "qobuz.exe",
    "amazonmusic.exe",
];

pub fn is_audio_only_player(exe_lower: &str) -> bool {
    AUDIO_ONLY_EXES.contains(&exe_lower)
}

/// Filters short (< 2 s) browser notification chimes so only >= 3,000 ms of
/// continuous audible output counts as active browser video/media playback.
#[derive(Debug, Default)]
pub struct SustainedBrowserAudio {
    streaks: HashMap<u32, AudioStreak>,
}

#[derive(Debug, Clone, Copy)]
struct AudioStreak {
    first_audible_ms: u64,
    last_audible_ms: u64,
    confirmed: bool,
}

impl SustainedBrowserAudio {
    pub const REQUIRED_CONTINUOUS_MS: u64 = 3000;
    pub const MAX_SILENCE_GAP_MS: u64 = 2000;

    /// Updates the streak for `pid` at `now_ms`. Returns `true` iff >= 3000 ms of
    /// continuous audible output has been observed without a > 2000 ms silence gap.
    pub fn update(&mut self, pid: u32, is_audible: bool, now_ms: u64) -> bool {
        if is_audible {
            match self.streaks.get_mut(&pid) {
                Some(s) => {
                    if now_ms.saturating_sub(s.last_audible_ms) > Self::MAX_SILENCE_GAP_MS {
                        s.first_audible_ms = now_ms;
                        s.last_audible_ms = now_ms;
                        s.confirmed = false;
                    } else {
                        s.last_audible_ms = now_ms;
                        if now_ms.saturating_sub(s.first_audible_ms) >= Self::REQUIRED_CONTINUOUS_MS
                        {
                            s.confirmed = true;
                        }
                    }
                    s.confirmed
                }
                None => {
                    self.streaks.insert(
                        pid,
                        AudioStreak {
                            first_audible_ms: now_ms,
                            last_audible_ms: now_ms,
                            confirmed: false,
                        },
                    );
                    false
                }
            }
        } else {
            if let Some(s) = self.streaks.get(&pid) {
                if !s.confirmed
                    || now_ms.saturating_sub(s.last_audible_ms) > Self::MAX_SILENCE_GAP_MS
                {
                    self.streaks.remove(&pid);
                    return false;
                }
                return true;
            }
            false
        }
    }

    pub fn prune_except(&mut self, active_pids: &HashSet<u32>) {
        self.streaks.retain(|pid, _| active_pids.contains(pid));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaSessionState {
    Playing,
    Paused,
}

#[derive(Debug, Clone, Default)]
pub struct MediaSnapshot {
    /// Lowercase exe -> GSMTC state (for non-audio-only apps)
    pub gsmtc_by_exe: HashMap<String, MediaSessionState>,
    /// PIDs with active WASAPI peak > 0.0001
    pub active_audio_pids: HashSet<u32>,
}

/// Queries WinRT GSMTC and WASAPI audio peak meters (call on MTA COM thread/worker).
pub fn query_media_snapshot(poll_wasapi: bool) -> MediaSnapshot {
    let mut snap = MediaSnapshot::default();

    // 1. WinRT GSMTC
    if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
        if let Ok(mgr) = op.get() {
            if let Ok(sessions) = mgr.GetSessions() {
                for session in sessions {
                    let Ok(aumid) = session.SourceAppUserModelId() else {
                        continue;
                    };
                    let exe = extract_exe_from_aumid(&aumid.to_string());
                    if exe.is_empty() || is_audio_only_player(&exe) {
                        continue;
                    }
                    let Ok(pb) = session.GetPlaybackInfo() else {
                        continue;
                    };
                    let Ok(status) = pb.PlaybackStatus() else {
                        continue;
                    };
                    let state = match status {
                        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing => {
                            Some(MediaSessionState::Playing)
                        }
                        GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused => {
                            Some(MediaSessionState::Paused)
                        }
                        _ => None,
                    };
                    if let Some(st) = state {
                        snap.gsmtc_by_exe
                            .entry(exe)
                            .and_modify(|prev| {
                                if st == MediaSessionState::Playing {
                                    *prev = MediaSessionState::Playing;
                                }
                            })
                            .or_insert(st);
                    }
                }
            }
        }
    }

    // 2. WASAPI Audio Meter fallback
    if poll_wasapi {
        snap.active_audio_pids = query_wasapi_active_pids();
    }

    snap
}

fn extract_exe_from_aumid(aumid: &str) -> String {
    let lower = aumid.trim().to_ascii_lowercase();
    if lower.ends_with(".exe") {
        // Sometimes AUMID is full path or bare exe
        return lower
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&lower)
            .to_string();
    }
    // Common Store/UWP/AUMID mappings
    if lower.contains("chrome") {
        "chrome.exe".to_string()
    } else if lower.contains("msedge") || lower.contains("microsoftedge") {
        "msedge.exe".to_string()
    } else if lower.contains("firefox") {
        "firefox.exe".to_string()
    } else if lower.contains("brave") {
        "brave.exe".to_string()
    } else if lower.contains("vivaldi") {
        "vivaldi.exe".to_string()
    } else if lower.contains("opera") {
        "opera.exe".to_string()
    } else if lower.contains("zen") {
        "zen.exe".to_string()
    } else if lower.contains("vlc") {
        "vlc.exe".to_string()
    } else if lower.contains("mpv") {
        "mpv.exe".to_string()
    } else if lower.contains("mpc-hc") {
        "mpc-hc64.exe".to_string()
    } else if lower.contains("potplayer") {
        "potplayermini64.exe".to_string()
    } else {
        lower
    }
}

fn query_wasapi_active_pids() -> HashSet<u32> {
    let mut pids = HashSet::new();
    unsafe {
        let Ok(enumerator): windows::core::Result<IMMDeviceEnumerator> =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return pids;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else {
            return pids;
        };
        let Ok(mgr): windows::core::Result<IAudioSessionManager2> = device.Activate(CLSCTX_ALL, None)
        else {
            return pids;
        };
        let Ok(session_enum) = mgr.GetSessionEnumerator() else {
            return pids;
        };
        let Ok(count) = session_enum.GetCount() else {
            return pids;
        };
        for i in 0..count {
            let Ok(ctrl) = session_enum.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2): windows::core::Result<IAudioSessionControl2> = ctrl.cast() else {
                continue;
            };
            let Ok(pid) = ctrl2.GetProcessId() else {
                continue;
            };
            if pid == 0 {
                continue;
            }
            if let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() {
                if let Ok(peak) = meter.GetPeakValue() {
                    if peak > 0.0001 {
                        pids.insert(pid);
                    }
                }
            }
        }
    }
    pids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_notification_chime_under_2s_is_ignored() {
        let mut tracker = SustainedBrowserAudio::default();
        // 1.5s chime
        assert!(!tracker.update(42, true, 1000));
        assert!(!tracker.update(42, true, 2500));
        // stops
        assert!(!tracker.update(42, false, 2600));
    }

    #[test]
    fn sustained_browser_audio_triggers_after_3s_and_resets_after_2s_gap() {
        let mut tracker = SustainedBrowserAudio::default();
        assert!(!tracker.update(100, true, 10_000));
        assert!(!tracker.update(100, true, 11_000));
        assert!(!tracker.update(100, true, 12_000));
        assert!(tracker.update(100, true, 13_000)); // >= 3000ms continuous

        // Brief silence <= 2000ms keeps confirmed
        assert!(tracker.update(100, false, 14_000));
        // Silence > 2000ms resets (15_500 - 13_000 = 2500 > 2000)
        assert!(!tracker.update(100, false, 15_500));
    }
}
