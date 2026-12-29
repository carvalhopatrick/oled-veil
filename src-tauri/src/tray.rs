use crate::config::{AppConfig, ImageProfileMode};
use crate::engine::{EngineCmd, EngineSnapshot, TrayImageMonitor};
use tauri::image::Image;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Wry};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayBadgeState {
    Normal,
    Paused,
    Dimmed,
    RefreshDue,
}

pub struct TrayController {
    tray: Option<TrayIcon<Wry>>,
    last_badge: Option<TrayBadgeState>,
    last_visible: bool,
    last_tooltip: String,
    last_menu_key: String,
}

impl TrayController {
    pub fn new(
        app: &AppHandle<Wry>,
        cfg: &AppConfig,
        snap: &EngineSnapshot,
        engine_tx: crossbeam_channel::Sender<EngineCmd>,
    ) -> anyhow::Result<Self> {
        let badge = compute_badge(snap);
        let menu = build_tray_menu(app, cfg, snap)?;
        let icon = build_status_icon(badge);
        let tooltip = build_tooltip(snap);

        let app_clone = app.clone();
        let tx_click = engine_tx.clone();

        let tray = TrayIconBuilder::with_id("main-tray")
            .icon(icon)
            .tooltip(tooltip.clone())
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_tray_icon_event(move |_tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    let _ = crate::ipc::open_settings_window(&app_clone, &tx_click);
                } else if let TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } = event
                {
                    let _ = crate::ipc::open_settings_window(&app_clone, &tx_click);
                }
            })
            .on_menu_event(move |app_h, ev| {
                let id = ev.id.as_ref();
                match id {
                    "open_settings" => {
                        let _ = crate::ipc::open_settings_window(app_h, &engine_tx);
                    }
                    "toggle_pause" => {
                        let _ = engine_tx.send(EngineCmd::TogglePause);
                    }
                    "toggle_manual_dim" => {
                        let _ = engine_tx.send(EngineCmd::ToggleManualDim);
                    }
                    "toggle_manual_blackout" => {
                        let _ = engine_tx.send(EngineCmd::ToggleManualBlackout);
                    }
                    "toggle_hdr" => {
                        let _ = engine_tx.send(EngineCmd::ToggleHdr);
                    }
                    "preset_auto" => {
                        let _ = engine_tx.send(EngineCmd::PinPreset(None));
                    }
                    "mark_refreshed" => {
                        let _ = engine_tx.send(EngineCmd::MarkPixelRefreshed);
                    }
                    "restore_emergency" => {
                        let _ = engine_tx.send(EngineCmd::RestoreEmergency);
                    }
                    "quit" => {
                        let _ = engine_tx.send(EngineCmd::Quit);
                    }
                    other if other.starts_with("preset_pin:") => {
                        let pid = other.trim_start_matches("preset_pin:").to_string();
                        let _ = engine_tx.send(EngineCmd::PinPreset(Some(pid)));
                    }
                    other if other.starts_with("img_restore:") => {
                        let monitor_id = other.trim_start_matches("img_restore:").to_string();
                        let _ = engine_tx.send(EngineCmd::RestoreMonitorImageProfile { monitor_id });
                    }
                    other if other.starts_with("img_apply:") => {
                        let rest = other.trim_start_matches("img_apply:");
                        if let Some((monitor_id, profile_id)) = rest.split_once('\t') {
                            let _ = engine_tx.send(EngineCmd::ApplySavedImageProfile {
                                monitor_id: monitor_id.to_string(),
                                profile_id: profile_id.to_string(),
                            });
                        }
                    }
                    _ => {}
                }
            })
            .build(app)?;

        let visible = !cfg.system.hide_tray_icon;
        let _ = tray.set_visible(visible);

        Ok(Self {
            tray: Some(tray),
            last_badge: Some(badge),
            last_visible: visible,
            last_tooltip: tooltip,
            last_menu_key: menu_key(cfg, snap),
        })
    }

    pub fn sync(&mut self, app: &AppHandle<Wry>, cfg: &AppConfig, snap: &EngineSnapshot) {
        let Some(ref tray) = self.tray else {
            return;
        };

        let visible = !cfg.system.hide_tray_icon;
        if self.last_visible != visible {
            let _ = tray.set_visible(visible);
            self.last_visible = visible;
        }

        let badge = compute_badge(snap);
        if self.last_badge != Some(badge) {
            let _ = tray.set_icon(Some(build_status_icon(badge)));
            self.last_badge = Some(badge);
        }

        let tooltip = build_tooltip(snap);
        if self.last_tooltip != tooltip {
            let _ = tray.set_tooltip(Some(tooltip.clone()));
            self.last_tooltip = tooltip;
        }

        let key = menu_key(cfg, snap);
        if self.last_menu_key != key {
            if let Ok(menu) = build_tray_menu(app, cfg, snap) {
                let _ = tray.set_menu(Some(menu));
                self.last_menu_key = key;
            }
        }
    }
}

fn compute_badge(snap: &EngineSnapshot) -> TrayBadgeState {
    if snap.paused {
        TrayBadgeState::Paused
    } else if snap.pixel_refresh_overdue {
        TrayBadgeState::RefreshDue
    } else if snap.any_dimmed {
        TrayBadgeState::Dimmed
    } else {
        TrayBadgeState::Normal
    }
}

fn build_tooltip(snap: &EngineSnapshot) -> String {
    if snap.paused {
        "OLED Veil — Paused".to_string()
    } else if snap.manual_blackout {
        "OLED Veil — Blackout Active".to_string()
    } else if snap.manual_dim {
        "OLED Veil — Manual Dim Active".to_string()
    } else if snap.pixel_refresh_overdue {
        format!("OLED Veil — Pixel Refresh Due ({})", snap.pixel_refresh_elapsed)
    } else {
        format!(
            "OLED Veil — Protecting {} monitor(s)",
            snap.protected_count
        )
    }
}

fn menu_key(cfg: &AppConfig, snap: &EngineSnapshot) -> String {
    let mut img_key = String::new();
    for m in &snap.tray_image_monitors {
        img_key.push_str(&format!(
            "|{}:{}:{}:{}",
            m.id,
            m.hdr_enabled,
            m.applied_active,
            m.applied_profile_id.as_deref().unwrap_or("")
        ));
    }
    for p in &cfg.image_adjustments.profiles {
        img_key.push_str(&format!(";{}:{}:{:?}", p.id, p.name, p.mode));
    }
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{}",
        snap.paused,
        snap.manual_dim,
        snap.manual_blackout,
        snap.any_hdr_supported,
        snap.pinned_preset_id,
        snap.pixel_refresh_elapsed,
        snap.pixel_refresh_target,
        cfg.presets.len(),
        img_key,
    )
}

fn populate_monitor_image_submenu(
    app: &AppHandle<Wry>,
    sub: &Submenu<Wry>,
    cfg: &AppConfig,
    m: &TrayImageMonitor,
) -> anyhow::Result<()> {
    let mode = if m.hdr_enabled {
        ImageProfileMode::Hdr
    } else {
        ImageProfileMode::Sdr
    };
    let restore_item = CheckMenuItem::with_id(
        app,
        format!("img_restore:{}", m.id),
        "Restore Original",
        true,
        !m.applied_active,
        None::<&str>,
    )?;
    sub.append(&restore_item)?;

    let matching: Vec<_> = cfg
        .image_adjustments
        .profiles
        .iter()
        .filter(|p| p.mode == mode)
        .collect();

    let sep = PredefinedMenuItem::separator(app)?;
    sub.append(&sep)?;

    if matching.is_empty() {
        let mode_str = if m.hdr_enabled { "HDR" } else { "SDR" };
        let empty_item = MenuItem::with_id(
            app,
            format!("img_empty:{}", m.id),
            format!("(No saved {mode_str} profiles)"),
            false,
            None::<&str>,
        )?;
        sub.append(&empty_item)?;
    } else {
        for p in matching {
            let is_checked =
                m.applied_active && m.applied_profile_id.as_deref() == Some(p.id.as_str());
            let item = CheckMenuItem::with_id(
                app,
                format!("img_apply:{}\t{}", m.id, p.id),
                &p.name,
                true,
                is_checked,
                None::<&str>,
            )?;
            sub.append(&item)?;
        }
    }
    Ok(())
}

fn build_tray_menu(
    app: &AppHandle<Wry>,
    cfg: &AppConfig,
    snap: &EngineSnapshot,
) -> anyhow::Result<Menu<Wry>> {
    let open_settings = MenuItem::with_id(app, "open_settings", "Open Settings", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let pause = CheckMenuItem::with_id(
        app,
        "toggle_pause",
        "Pause Protection",
        true,
        snap.paused,
        None::<&str>,
    )?;
    let manual_dim = CheckMenuItem::with_id(
        app,
        "toggle_manual_dim",
        "Manual Dim Protected Monitors",
        true,
        snap.manual_dim,
        None::<&str>,
    )?;
    let manual_blackout = CheckMenuItem::with_id(
        app,
        "toggle_manual_blackout",
        "Blackout Protected Monitors",
        true,
        snap.manual_blackout,
        None::<&str>,
    )?;
    let toggle_hdr = MenuItem::with_id(
        app,
        "toggle_hdr",
        "Toggle HDR",
        snap.any_hdr_supported,
        None::<&str>,
    )?;

    let preset_sub = Submenu::new(app, "Active Preset", true)?;
    let auto_item = CheckMenuItem::with_id(
        app,
        "preset_auto",
        "Auto (Priority Rules)",
        true,
        snap.pinned_preset_id.is_empty(),
        None::<&str>,
    )?;
    preset_sub.append(&auto_item)?;
    for p in &cfg.presets {
        let item = CheckMenuItem::with_id(
            app,
            format!("preset_pin:{}", p.id),
            &p.name,
            true,
            snap.pinned_preset_id == p.id,
            None::<&str>,
        )?;
        preset_sub.append(&item)?;
    }

    let mut menu_items: Vec<&dyn tauri::menu::IsMenuItem<Wry>> = vec![
        &open_settings,
        &sep1,
        &pause,
        &manual_dim,
        &manual_blackout,
        &toggle_hdr,
        &preset_sub,
    ];

    let image_profile_sub = if !snap.tray_image_monitors.is_empty() {
        let sub = Submenu::new(app, "Image Profile", true)?;
        if snap.tray_image_monitors.len() == 1 {
            populate_monitor_image_submenu(app, &sub, cfg, &snap.tray_image_monitors[0])?;
        } else {
            for m in &snap.tray_image_monitors {
                let mode_str = if m.hdr_enabled { "HDR" } else { "SDR" };
                let mon_sub =
                    Submenu::new(app, format!("{} ({mode_str})", m.friendly_name), true)?;
                populate_monitor_image_submenu(app, &mon_sub, cfg, m)?;
                sub.append(&mon_sub)?;
            }
        }
        Some(sub)
    } else {
        None
    };

    if let Some(ref img_sub) = image_profile_sub {
        menu_items.push(img_sub);
    }

    let sep2 = PredefinedMenuItem::separator(app)?;
    let pr_label = format!(
        "Mark Pixel Refreshed ({} / {})",
        snap.pixel_refresh_elapsed, snap.pixel_refresh_target
    );
    let mark_refreshed = MenuItem::with_id(app, "mark_refreshed", pr_label, true, None::<&str>)?;
    let restore = MenuItem::with_id(
        app,
        "restore_emergency",
        "Restore Cursor / Icons",
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit OLED Veil", true, None::<&str>)?;

    menu_items.extend_from_slice(&[&sep2, &mark_refreshed, &restore, &sep3, &quit]);

    let menu = Menu::with_items(app, &menu_items)?;
    Ok(menu)
}

fn build_status_icon(badge: TrayBadgeState) -> Image<'static> {
    // "Eclipse V" glyph (mirrors icons/tray.svg): five rounded bars stepping down
    // into a V, their tops clipped by the arc of a large "veil" circle.
    // Geometry is authored on a 16-unit grid and rasterised at 32px with 4x4 supersampling.
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    let bar_colors: [(u8, u8, u8); 5] = match badge {
        // Symmetric OLED subpixel order: R G B G R
        TrayBadgeState::Normal => [
            (255, 71, 87),  // Red   #FF4757
            (69, 235, 139), // Green #45EB8B
            (59, 158, 255), // Blue  #3B9EFF
            (69, 235, 139), // Green #45EB8B
            (255, 71, 87),  // Red   #FF4757
        ],
        TrayBadgeState::Dimmed => [
            (153, 43, 52),  // Dimmed Red
            (41, 140, 83),  // Dimmed Green
            (35, 94, 153),  // Dimmed Blue
            (41, 140, 83),  // Dimmed Green
            (153, 43, 52),  // Dimmed Red
        ],
        TrayBadgeState::Paused => [(239, 68, 68); 5],      // Red #EF4444
        TrayBadgeState::RefreshDue => [(245, 158, 11); 5], // Amber #F59E0B
    };

    // (left edge, bottom) of each bar in grid units; bars are 2 wide with radius-1 caps.
    const BARS: [(f32, f32); 5] = [(1.0, 9.5), (4.0, 12.25), (7.0, 15.0), (10.0, 12.25), (13.0, 9.5)];
    const VEIL_CX: f32 = 8.0;
    const VEIL_CY: f32 = -9.5;
    const VEIL_R: f32 = 13.5;

    let hit_bar = |gx: f32, gy: f32| -> Option<usize> {
        let (vx, vy) = (gx - VEIL_CX, gy - VEIL_CY);
        if vx * vx + vy * vy <= VEIL_R * VEIL_R {
            return None;
        }
        BARS.iter().position(|&(left, bottom)| {
            if gx < left || gx > left + 2.0 || gy > bottom {
                return false;
            }
            let cap_y = bottom - 1.0;
            if gy <= cap_y {
                return true;
            }
            let (dx, dy) = (gx - (left + 1.0), gy - cap_y);
            dx * dx + dy * dy <= 1.0
        })
    };

    const SS: usize = 4;
    let scale = 16.0 / size as f32;
    for y in 0..size {
        for x in 0..size {
            let mut hits = 0u32;
            let (mut r_sum, mut g_sum, mut b_sum) = (0u32, 0u32, 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let gx = (x as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let gy = (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    if let Some(bar_idx) = hit_bar(gx, gy) {
                        let (r, g, b) = bar_colors[bar_idx];
                        r_sum += r as u32;
                        g_sum += g as u32;
                        b_sum += b as u32;
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let idx = (y * size + x) * 4;
                rgba[idx] = (r_sum / hits) as u8;
                rgba[idx + 1] = (g_sum / hits) as u8;
                rgba[idx + 2] = (b_sum / hits) as u8;
                rgba[idx + 3] = (hits * 255 / (SS * SS) as u32) as u8;
            }
        }
    }
    Image::new_owned(rgba, size as u32, size as u32)
}
