use crate::config::AppConfig;
use crate::engine::{EngineCmd, EngineSnapshot};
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

        let app_clone = app.clone();
        let tx_click = engine_tx.clone();

        let tray = TrayIconBuilder::with_id("main-tray")
            .icon(icon)
            .tooltip(build_tooltip(snap))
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

        let _ = tray.set_tooltip(Some(build_tooltip(snap)));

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
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}",
        snap.paused,
        snap.manual_dim,
        snap.manual_blackout,
        snap.any_hdr_supported,
        snap.pinned_preset_id,
        snap.pixel_refresh_elapsed,
        snap.pixel_refresh_target,
        cfg.presets.len(),
    )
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

    let sep2 = PredefinedMenuItem::separator(app)?;
    let pr_label = format!(
        "Mark Pixel Refreshed ({} / {})",
        snap.pixel_refresh_elapsed, snap.pixel_refresh_target
    );
    let mark_refreshed = MenuItem::with_id(app, "mark_refreshed", pr_label, true, None::<&str>)?;
    let restore = MenuItem::with_id(
        app,
        "restore_emergency",
        "Restore Cursor & Icons",
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit OLED Veil", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &open_settings,
            &sep1,
            &pause,
            &manual_dim,
            &manual_blackout,
            &toggle_hdr,
            &preset_sub,
            &sep2,
            &mark_refreshed,
            &restore,
            &sep3,
            &quit,
        ],
    )?;
    Ok(menu)
}

fn build_status_icon(badge: TrayBadgeState) -> Image<'static> {
    // "Eclipse V" glyph (mirrors icons/tray.svg): five rounded bars stepping down
    // into a V, their tops clipped by the arc of a large "veil" circle.
    // Geometry is authored on a 16-unit grid and rasterised at 32px with 4x4 supersampling.
    let size = 32usize;
    let mut rgba = vec![0u8; size * size * 4];
    let (ar, ag, ab) = match badge {
        TrayBadgeState::Normal => (127u8, 216u8, 255u8),    // Brand light blue #7FD8FF
        TrayBadgeState::Dimmed => (46u8, 230u8, 255u8),     // Bright cyan #2EE6FF
        TrayBadgeState::Paused => (239u8, 68u8, 68u8),      // Red #EF4444
        TrayBadgeState::RefreshDue => (245u8, 158u8, 11u8), // Amber #F59E0B
    };

    // (left edge, bottom) of each bar in grid units; bars are 2 wide with radius-1 caps.
    const BARS: [(f32, f32); 5] = [(1.0, 9.5), (4.0, 12.25), (7.0, 15.0), (10.0, 12.25), (13.0, 9.5)];
    const VEIL_CX: f32 = 8.0;
    const VEIL_CY: f32 = -9.5;
    const VEIL_R: f32 = 13.5;

    let inside = |gx: f32, gy: f32| -> bool {
        let (vx, vy) = (gx - VEIL_CX, gy - VEIL_CY);
        if vx * vx + vy * vy <= VEIL_R * VEIL_R {
            return false;
        }
        BARS.iter().any(|&(left, bottom)| {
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
            for sy in 0..SS {
                for sx in 0..SS {
                    let gx = (x as f32 + (sx as f32 + 0.5) / SS as f32) * scale;
                    let gy = (y as f32 + (sy as f32 + 0.5) / SS as f32) * scale;
                    if inside(gx, gy) {
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                let idx = (y * size + x) * 4;
                rgba[idx] = ar;
                rgba[idx + 1] = ag;
                rgba[idx + 2] = ab;
                rgba[idx + 3] = (hits * 255 / (SS * SS) as u32) as u8;
            }
        }
    }
    Image::new_owned(rgba, size as u32, size as u32)
}
