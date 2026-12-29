use crate::config::{AppConfig, AppPreset, DirtyHdrEntry, ImageProfileMode, PresetHdrMode, RuntimeState};
use crate::context::WindowInfo;
use crate::features::icc::revert_preset_icc_entry;
use crate::monitors::{set_monitor_hdr, MonitorInfo};
use crate::watchdog::WatchdogController;
use std::collections::HashSet;

#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct EffectivePresetOverrides {
    pub active_preset_id: Option<String>,
    pub active_preset_name: Option<String>,
    pub never_dim: bool,
    pub auto_hide_taskbar: bool,
    pub idle_timeout_sec: u32,
    pub dim_percent: u8,
    pub desktop_icon_delay_sec: u32,
    pub hdr_mode: PresetHdrMode,
    pub preset_changed: bool,
    pub matched_preset: Option<AppPreset>,
}

pub fn preset_target_monitors<'a>(
    preset: &AppPreset,
    monitors: &'a [MonitorInfo],
    protected_set: &HashSet<String>,
) -> Vec<&'a MonitorInfo> {
    match preset.image_monitor_id.as_deref() {
        Some(id) => monitors.iter().filter(|m| m.id == id).collect(),
        None => monitors
            .iter()
            .filter(|m| protected_set.contains(m.id.as_str()))
            .collect(),
    }
}

pub fn restore_icc_sync(state: &mut RuntimeState, cfg: &AppConfig, monitors: &[MonitorInfo]) {
    if state.dirty_icc_restore.is_empty() {
        return;
    }
    for entry in state.dirty_icc_restore.drain(..) {
        if let Some(m) = monitors.iter().find(|m| m.id == entry.monitor_id) {
            let restore_prof = if entry.mode == ImageProfileMode::Sdr && entry.restore_oled_veil_active {
                entry
                    .restore_oled_veil_profile_id
                    .as_deref()
                    .and_then(|id| cfg.image_adjustments.profiles.iter().find(|p| p.id == id))
            } else {
                None
            };
            revert_preset_icc_entry(m, &entry, restore_prof);
        }
    }
}

#[derive(Debug, Default)]
pub struct PresetController {
    last_active_preset_id: Option<String>,
}

impl PresetController {
    pub fn evaluate(
        &mut self,
        cfg: &AppConfig,
        state: &mut RuntimeState,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        windows: &[WindowInfo],
        watchdog: &mut WatchdogController,
    ) -> EffectivePresetOverrides {
        let matched: Option<&AppPreset> = if !state.pinned_preset_id.is_empty() {
            cfg.presets
                .iter()
                .find(|p| p.id == state.pinned_preset_id)
        } else {
            cfg.presets.iter().find(|p| {
                p.enabled
                    && windows.iter().any(|w| {
                        p.exes.contains(&w.exe) && (!p.foreground_only || w.is_foreground)
                    })
            })
        };

        let next_id = matched.map(|p| p.id.clone());
        let preset_changed = next_id != self.last_active_preset_id;
        if preset_changed {
            // Preset changed: restore any previous preset HDR overrides first
            self.restore_hdr_if_needed(state, monitors);
            self.last_active_preset_id = next_id.clone();

            if let Some(p) = matched {
                if p.hdr_mode != PresetHdrMode::Unchanged {
                    let desired_hdr = p.hdr_mode == PresetHdrMode::On;
                    for mon in monitors {
                        if !protected_set.contains(&mon.id) || !mon.hdr_supported {
                            continue;
                        }
                        if mon.hdr_enabled != desired_hdr {
                            state.dirty_hdr_restore.push(DirtyHdrEntry {
                                monitor_id: mon.id.clone(),
                                original_hdr_enabled: mon.hdr_enabled,
                            });
                            watchdog.ensure_running_and_save_state(state);
                            let _ = set_monitor_hdr(mon, desired_hdr);
                        }
                    }
                }
            }
        }

        match matched {
            Some(p) => EffectivePresetOverrides {
                active_preset_id: Some(p.id.clone()),
                active_preset_name: Some(p.name.clone()),
                never_dim: p.never_dim,
                auto_hide_taskbar: p.auto_hide_taskbar,
                idle_timeout_sec: p.idle_timeout_sec,
                dim_percent: p.dim_percent,
                desktop_icon_delay_sec: p.desktop_icon_delay_sec,
                hdr_mode: p.hdr_mode.clone(),
                preset_changed,
                matched_preset: Some(p.clone()),
            },
            None => EffectivePresetOverrides {
                preset_changed,
                ..Default::default()
            },
        }
    }

    pub fn restore_hdr_if_needed(&self, state: &mut RuntimeState, monitors: &[MonitorInfo]) {
        if state.dirty_hdr_restore.is_empty() {
            return;
        }
        for entry in state.dirty_hdr_restore.drain(..) {
            if let Some(m) = monitors.iter().find(|m| m.id == entry.monitor_id) {
                if m.hdr_enabled != entry.original_hdr_enabled {
                    let _ = set_monitor_hdr(m, entry.original_hdr_enabled);
                }
            }
        }
    }
}
