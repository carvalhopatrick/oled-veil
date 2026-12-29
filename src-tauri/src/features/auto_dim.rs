use crate::config::AppConfig;
use crate::context::MonitorContext;
use crate::features::presets::EffectivePresetOverrides;
use crate::monitors::MonitorInfo;
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DimPhase {
    Active,
    PreDim,
    Dimmed,
    ManualDim,
    ManualBlackout,
}

#[derive(Debug, Clone)]
pub struct MonitorDimDecision {
    pub phase: DimPhase,
    pub target_alpha: u8,
    pub fade_ms: u32,
    pub timeout_sec: u32,
}

#[derive(Debug, Default)]
pub struct AutoDimEngine {
    pub manual_dim: bool,
    pub manual_blackout: bool,
    manual_blackout_ids: HashSet<String>,
    manual_blackout_grace_until_ms: u64,
    manual_blackout_held_keys: HashSet<u16>,
    manual_blackout_fallback_grace_until_ms: u64,
    pub paused: bool,
    pub peek_active: bool,
    test_preview_until_ms: u64,
    last_alphas: HashMap<String, u8>,
}

impl AutoDimEngine {
    const BLACKOUT_GRACE_MS: u64 = 400;
    const BLACKOUT_KEY_RELEASE_FALLBACK_GRACE_MS: u64 = 250;

    pub fn set_manual_blackout(
        &mut self,
        on: bool,
        protected_ids: &[String],
        held_vkeys: HashSet<u16>,
        now_ms: u64,
    ) {
        if on {
            self.manual_dim = false;
            self.manual_blackout_ids = protected_ids.iter().cloned().collect();
            self.manual_blackout = !self.manual_blackout_ids.is_empty();
            if self.manual_blackout {
                self.manual_blackout_grace_until_ms = now_ms.saturating_add(Self::BLACKOUT_GRACE_MS);
                self.manual_blackout_held_keys = held_vkeys;
                self.manual_blackout_fallback_grace_until_ms =
                    if self.manual_blackout_held_keys.is_empty() {
                        0
                    } else {
                        now_ms.saturating_add(Self::BLACKOUT_GRACE_MS)
                    };
            } else {
                self.manual_blackout_grace_until_ms = 0;
                self.manual_blackout_held_keys.clear();
                self.manual_blackout_fallback_grace_until_ms = 0;
            }
        } else {
            self.manual_blackout = false;
            self.manual_blackout_ids.clear();
            self.manual_blackout_grace_until_ms = 0;
            self.manual_blackout_held_keys.clear();
            self.manual_blackout_fallback_grace_until_ms = 0;
        }
    }

    pub fn toggle_manual_blackout(
        &mut self,
        protected_ids: &[String],
        held_vkeys: HashSet<u16>,
        now_ms: u64,
    ) {
        let next = !self.manual_blackout;
        self.set_manual_blackout(next, protected_ids, held_vkeys, now_ms);
    }

    pub fn is_blackout_in_grace(&self, now_ms: u64) -> bool {
        self.manual_blackout && now_ms < self.manual_blackout_grace_until_ms
    }

    pub fn is_blackout_key_suppressed(&self, vkey: u16) -> bool {
        self.manual_blackout && self.manual_blackout_held_keys.contains(&vkey)
    }

    pub fn on_blackout_key_released(&mut self, vkey: u16, now_ms: u64) {
        if self.manual_blackout && self.manual_blackout_held_keys.remove(&vkey) {
            self.manual_blackout_fallback_grace_until_ms = self
                .manual_blackout_fallback_grace_until_ms
                .max(now_ms.saturating_add(Self::BLACKOUT_KEY_RELEASE_FALLBACK_GRACE_MS));
        }
    }

    pub fn sync_blackout_held_keys<F>(&mut self, now_ms: u64, mut is_down: F)
    where
        F: FnMut(u16) -> bool,
    {
        if !self.manual_blackout || self.manual_blackout_held_keys.is_empty() {
            return;
        }
        self.manual_blackout_held_keys.retain(|vk| is_down(*vk));
        self.manual_blackout_fallback_grace_until_ms = self
            .manual_blackout_fallback_grace_until_ms
            .max(now_ms.saturating_add(Self::BLACKOUT_KEY_RELEASE_FALLBACK_GRACE_MS));
    }

    pub fn is_blackout_fallback_in_grace(&self, now_ms: u64) -> bool {
        self.manual_blackout
            && (!self.manual_blackout_held_keys.is_empty()
                || now_ms < self.manual_blackout_fallback_grace_until_ms)
    }

    /// Wakes manually blacked-out monitors on user input/mouse move in that monitor.
    /// Returns the monitor IDs that were woken.
    pub fn wake_manual_blackout(
        &mut self,
        target_mon_id: Option<&str>,
        wake_all: bool,
        now_ms: u64,
    ) -> Vec<String> {
        if !self.manual_blackout || now_ms < self.manual_blackout_grace_until_ms {
            return Vec::new();
        }
        if wake_all {
            let woken: Vec<String> = self.manual_blackout_ids.drain().collect();
            self.manual_blackout = false;
            self.manual_blackout_held_keys.clear();
            self.manual_blackout_fallback_grace_until_ms = 0;
            return woken;
        }
        if let Some(id) = target_mon_id {
            if self.manual_blackout_ids.remove(id) {
                self.manual_blackout = !self.manual_blackout_ids.is_empty();
                if !self.manual_blackout {
                    self.manual_blackout_held_keys.clear();
                    self.manual_blackout_fallback_grace_until_ms = 0;
                }
                return vec![id.to_string()];
            }
        }
        Vec::new()
    }

    pub fn start_test_preview(&mut self, now_ms: u64, fade_in_ms: u32) {
        self.test_preview_until_ms = now_ms
            .saturating_add(3000)
            .saturating_add((fade_in_ms as u64).min(2000));
    }

    pub fn is_test_preview_active(&self, now_ms: u64) -> bool {
        now_ms < self.test_preview_until_ms
    }

    pub fn cancel_test_preview(&mut self) {
        self.test_preview_until_ms = 0;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_monitor(
        &mut self,
        mon: &MonitorInfo,
        cfg: &AppConfig,
        context: MonitorContext,
        idle_sec: u64,
        session_locked: bool,
        never_dim_on_mon: bool,
        preset: &EffectivePresetOverrides,
        now_ms: u64,
    ) -> MonitorDimDecision {
        // Manual blackout / manual dim take precedence over idle automation (unless session locked)
        if !session_locked && !self.peek_active {
            if self.manual_blackout && self.manual_blackout_ids.contains(&mon.id) {
                let prev = self.last_alphas.insert(mon.id.clone(), 255).unwrap_or(0);
                let fade_ms = if prev < 255 {
                    cfg.auto_dim.fade_in_ms.min(350)
                } else {
                    cfg.auto_dim.wake_fade_ms
                };
                return MonitorDimDecision {
                    phase: DimPhase::ManualBlackout,
                    target_alpha: 255,
                    fade_ms,
                    timeout_sec: 0,
                };
            }
            if self.manual_dim || self.is_test_preview_active(now_ms) {
                let pct = self.effective_dim_percent(mon, cfg, preset);
                let target = ((pct as f32) * 2.55).round().clamp(0.0, 255.0) as u8;
                let prev = self.last_alphas.insert(mon.id.clone(), target).unwrap_or(0);
                let fade_ms = if prev < target {
                    cfg.auto_dim.fade_in_ms
                } else {
                    cfg.auto_dim.wake_fade_ms
                };
                return MonitorDimDecision {
                    phase: if self.manual_dim {
                        DimPhase::ManualDim
                    } else {
                        DimPhase::Dimmed
                    },
                    target_alpha: target,
                    fade_ms,
                    timeout_sec: 0,
                };
            }
        }

        if self.paused
            || !cfg.auto_dim.enabled
            || self.peek_active
            || session_locked
            || never_dim_on_mon
            || preset.never_dim
            || context == MonitorContext::MoviePlaying
        {
            self.last_alphas.insert(mon.id.clone(), 0);
            return MonitorDimDecision {
                phase: DimPhase::Active,
                target_alpha: 0,
                fade_ms: cfg.auto_dim.wake_fade_ms,
                timeout_sec: 0,
            };
        }

        let timeout_sec = self.effective_timeout_sec(mon, cfg, context, preset);
        if timeout_sec == 0 {
            self.last_alphas.insert(mon.id.clone(), 0);
            return MonitorDimDecision {
                phase: DimPhase::Active,
                target_alpha: 0,
                fade_ms: cfg.auto_dim.wake_fade_ms,
                timeout_sec: 0,
            };
        }

        let dim_pct = self.effective_dim_percent(mon, cfg, preset);
        let full_alpha = ((dim_pct as f32) * 2.55).round().clamp(0.0, 255.0) as u8;

        let (phase, target_alpha) = if idle_sec >= timeout_sec as u64 {
            (DimPhase::Dimmed, full_alpha)
        } else if cfg.auto_dim.gentle_pre_dim_enabled
            && timeout_sec > cfg.auto_dim.gentle_pre_dim_lead_sec
            && idle_sec >= (timeout_sec - cfg.auto_dim.gentle_pre_dim_lead_sec) as u64
            && full_alpha > 0
        {
            let pre_alpha = ((full_alpha as f32) * cfg.auto_dim.gentle_pre_dim_ratio)
                .round()
                .clamp(1.0, 255.0) as u8;
            (DimPhase::PreDim, pre_alpha)
        } else {
            (DimPhase::Active, 0)
        };

        let prev = self
            .last_alphas
            .insert(mon.id.clone(), target_alpha)
            .unwrap_or(0);
        let fade_ms = if target_alpha > prev {
            cfg.auto_dim.fade_in_ms
        } else {
            // Wake fade-out strictly capped at auto_dim.wake_fade_ms
            cfg.auto_dim.wake_fade_ms
        };

        MonitorDimDecision {
            phase,
            target_alpha,
            fade_ms,
            timeout_sec,
        }
    }

    pub fn effective_timeout_sec(
        &self,
        mon: &MonitorInfo,
        cfg: &AppConfig,
        context: MonitorContext,
        preset: &EffectivePresetOverrides,
    ) -> u32 {
        if preset.idle_timeout_sec > 0 && context != MonitorContext::MoviePaused {
            return preset.idle_timeout_sec;
        }
        let profile = if mon.hdr_enabled && cfg.auto_dim.separate_hdr_settings {
            &cfg.auto_dim.hdr
        } else {
            &cfg.auto_dim.sdr
        };
        match context {
            MonitorContext::Desktop => profile.desktop_sec,
            MonitorContext::NormalGame => profile.normal_game_sec,
            MonitorContext::CompGame => profile.comp_game_sec,
            MonitorContext::MoviePaused => profile.movie_paused_sec,
            MonitorContext::MoviePlaying => 0,
        }
    }

    pub fn effective_dim_percent(
        &self,
        mon: &MonitorInfo,
        cfg: &AppConfig,
        preset: &EffectivePresetOverrides,
    ) -> u8 {
        if preset.dim_percent > 0 {
            return preset.dim_percent.min(100);
        }
        let profile = if mon.hdr_enabled && cfg.auto_dim.separate_hdr_settings {
            &cfg.auto_dim.hdr
        } else {
            &cfg.auto_dim.sdr
        };
        profile.dim_percent.min(100)
    }

    pub fn build_overlay_spec(mon: &MonitorInfo, decision: &MonitorDimDecision) -> OverlaySpec {
        OverlaySpec {
            key: OverlayKey::FullScreen(mon.id.clone()),
            rect: mon.rect,
            target_alpha: decision.target_alpha,
            fade_ms: decision.fade_ms,
            visual: OverlayVisual::SolidRect,
            z_order: OverlayZOrder::Topmost,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitors::RectI;

    fn dummy_mon(hdr: bool) -> MonitorInfo {
        MonitorInfo {
            id: "MON_1".to_string(),
            device_path: "DEV".to_string(),
            friendly_name: "OLED".to_string(),
            gdi_name: "\\\\.\\DISPLAY1".to_string(),
            hmonitor: 1,
            rect: RectI {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1440,
            },
            work_area: RectI {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1400,
            },
            dpi_scale: 1.0,
            refresh_hz: 240,
            is_primary: true,
            hdr_supported: true,
            hdr_enabled: hdr,
            acm_enabled: false,
            adapter_id_low: 0,
            adapter_id_high: 0,
            source_id: 0,
            target_id: 1,
        }
    }

    #[test]
    fn sdr_hdr_pre_dim_and_movie_playing_matrix() {
        let mut engine = AutoDimEngine::default();
        let cfg = AppConfig::default();
        let mon_sdr = dummy_mon(false);
        let mon_hdr = dummy_mon(true);
        let preset = EffectivePresetOverrides::default();

        // SDR desktop_sec = 180, lead = 5 -> PreDim at 175s, Dimmed at 180s
        let d_active = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::Desktop,
            174,
            false,
            false,
            &preset,
            0,
        );
        assert_eq!(d_active.phase, DimPhase::Active);
        assert_eq!(d_active.target_alpha, 0);

        let d_pre = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::Desktop,
            175,
            false,
            false,
            &preset,
            0,
        );
        assert_eq!(d_pre.phase, DimPhase::PreDim);
        assert!(d_pre.target_alpha > 0 && d_pre.target_alpha < 166);
        assert_eq!(d_pre.fade_ms, cfg.auto_dim.fade_in_ms);

        let d_dim = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::Desktop,
            180,
            false,
            false,
            &preset,
            0,
        );
        assert_eq!(d_dim.phase, DimPhase::Dimmed);
        assert_eq!(d_dim.target_alpha, (65.0f32 * 2.55).round() as u8);

        // MoviePlaying clears immediately with wake_fade_ms cap
        let d_movie = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::MoviePlaying,
            300,
            false,
            false,
            &preset,
            0,
        );
        assert_eq!(d_movie.phase, DimPhase::Active);
        assert_eq!(d_movie.target_alpha, 0);
        assert_eq!(d_movie.fade_ms, cfg.auto_dim.wake_fade_ms);

        // HDR uses hdr profile (desktop_sec = 120, dim_percent = 75)
        let d_hdr = engine.evaluate_monitor(
            &mon_hdr,
            &cfg,
            MonitorContext::Desktop,
            120,
            false,
            false,
            &preset,
            0,
        );
        assert_eq!(d_hdr.phase, DimPhase::Dimmed);
        assert_eq!(d_hdr.target_alpha, (75.0f32 * 2.55).round() as u8);

        // CompGame default timeout = 0 -> never dims
        let d_comp = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::CompGame,
            9999,
            false,
            false,
            &preset,
            0,
        );
        assert_eq!(d_comp.phase, DimPhase::Active);

        // Test preview dims even when idle_sec is 0 and expires cleanly after window
        engine.start_test_preview(10_000, cfg.auto_dim.fade_in_ms);
        let d_test = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::Desktop,
            0,
            false,
            false,
            &preset,
            10_500,
        );
        assert_eq!(d_test.phase, DimPhase::Dimmed);
        assert_eq!(d_test.target_alpha, (65.0f32 * 2.55).round() as u8);
        let d_after = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::Desktop,
            0,
            false,
            false,
            &preset,
            20_000,
        );
        assert_eq!(d_after.phase, DimPhase::Active);
        assert_eq!(d_after.target_alpha, 0);

        // Manual blackout respects grace period, ignores input on other monitor, wakes on input in blacked-out monitor
        let prot = vec!["MON_1".to_string()];
        engine.set_manual_blackout(true, &prot, HashSet::new(), 30_000);
        let d_blk = engine.evaluate_monitor(
            &mon_sdr,
            &cfg,
            MonitorContext::Desktop,
            0,
            false,
            false,
            &preset,
            30_100,
        );
        assert_eq!(d_blk.phase, DimPhase::ManualBlackout);
        assert_eq!(d_blk.target_alpha, 255);

        assert!(engine.wake_manual_blackout(Some("MON_1"), false, 30_200).is_empty());
        assert!(engine.wake_manual_blackout(Some("MON_2"), false, 30_500).is_empty());
        assert!(engine.manual_blackout);
        assert_eq!(
            engine.wake_manual_blackout(Some("MON_1"), false, 30_600),
            vec!["MON_1".to_string()]
        );
        assert!(!engine.manual_blackout);
    }

    #[test]
    fn manual_blackout_suppresses_held_hotkey_repeats_and_releases() {
        let mut engine = AutoDimEngine::default();
        let prot = vec!["MON_1".to_string()];
        let held = HashSet::from([0x11u16, 0x12u16, b'P' as u16]); // Ctrl + Alt + P

        engine.set_manual_blackout(true, &prot, held, 10_000);
        assert!(engine.manual_blackout);

        // Held keys remain suppressed even past initial 400ms grace while still held
        assert!(engine.is_blackout_key_suppressed(0x11));
        assert!(engine.is_blackout_key_suppressed(0x12));
        assert!(engine.is_blackout_key_suppressed(b'P' as u16));
        assert!(!engine.is_blackout_key_suppressed(0x20)); // Spacebar is not suppressed
        assert!(engine.is_blackout_fallback_in_grace(10_800));

        // Releasing P removes it from held keys and arms the 250ms fallback settle window
        engine.on_blackout_key_released(b'P' as u16, 10_800);
        assert!(!engine.is_blackout_key_suppressed(b'P' as u16));
        assert!(engine.is_blackout_key_suppressed(0x11));
        assert!(engine.is_blackout_fallback_in_grace(10_900));

        // Releasing remaining keys via sync_blackout_held_keys clears held keys and keeps settle window for 250ms
        engine.sync_blackout_held_keys(11_000, |_| false);
        assert!(!engine.is_blackout_key_suppressed(0x11));
        assert!(!engine.is_blackout_key_suppressed(0x12));
        assert!(engine.is_blackout_fallback_in_grace(11_200));
        assert!(!engine.is_blackout_fallback_in_grace(11_250));
    }
}
