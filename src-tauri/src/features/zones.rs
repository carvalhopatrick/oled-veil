use crate::config::{AppConfig, ZoneAppConfig, ZoneItem, ZoneShape};
use crate::context::WindowInfo;
use crate::monitors::{MonitorInfo, RectI};
use crate::overlay::bitmap::{rasterize_inverted_cutouts, CutoutShape, DibShape};
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder, Win32Event};
use crossbeam_channel::Sender;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS, HDC,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_DELETE, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, LoadCursorW,
    RegisterClassExW, SetCursor, SetWindowLongPtrW, ShowWindow, UpdateLayeredWindow, GWLP_USERDATA,
    IDC_ARROW, IDC_CROSS, SW_SHOWNORMAL, ULW_ALPHA, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};

#[derive(Debug, Default)]
pub struct ZoneManager {
    /// (hwnd, zone_id) -> timestamp (ms) when cursor last hovered over that zone
    hover_last_ms: HashMap<(isize, String), u64>,
}

impl ZoneManager {
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &mut self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        windows: &[WindowInfo],
        cursor_pos: (i32, i32),
        paused: bool,
        session_locked: bool,
        now_ms: u64,
    ) -> Vec<OverlaySpec> {
        if !cfg.zones.enabled || paused || session_locked {
            return Vec::new();
        }

        let mut specs = Vec::new();
        let mut live_keys = HashSet::new();

        for app_cfg in &cfg.zones.apps {
            if !app_cfg.enabled || app_cfg.exe.is_empty() {
                continue;
            }
            let dim_pct = if app_cfg.dim_percent > 0 {
                app_cfg.dim_percent
            } else {
                cfg.zones.default_dim_percent
            };
            let alpha = ((dim_pct as f32) * 2.55).round().clamp(0.0, 255.0) as u8;
            let fade_ms = if app_cfg.fade_ms > 0 {
                app_cfg.fade_ms
            } else {
                cfg.zones.default_fade_ms
            };

            for w in windows {
                if w.exe != app_cfg.exe {
                    continue;
                }
                let Some(ref mon_id) = w.monitor_id else {
                    continue;
                };
                if !protected_set.contains(mon_id) {
                    continue;
                }
                let dpi = monitors
                    .iter()
                    .find(|m| &m.id == mon_id)
                    .map(|m| m.dpi_scale)
                    .unwrap_or(1.0);

                let mut inverted_cutouts: Vec<CutoutShape> = Vec::new();
                let mut any_inverted_hovered = false;

                for item in &app_cfg.items {
                    if !item.enabled {
                        continue;
                    }
                    let z_rect = compute_zone_screen_rect(item, &w.rect, dpi);
                    if z_rect.width() <= 1 || z_rect.height() <= 1 {
                        continue;
                    }

                    let key = (w.hwnd, item.id.clone());
                    live_keys.insert(key.clone());

                    let hovered_now = z_rect.contains_point(cursor_pos.0, cursor_pos.1);
                    if hovered_now {
                        self.hover_last_ms.insert(key.clone(), now_ms);
                    }
                    let return_delay_ms = (item.hover_return_delay_sec * 1000.0).round() as u64;
                    let hover_suppressed = item.undim_on_hover
                        && self
                            .hover_last_ms
                            .get(&key)
                            .is_some_and(|&t| now_ms.saturating_sub(t) <= return_delay_ms);

                    if item.invert {
                        if hover_suppressed {
                            any_inverted_hovered = true;
                        }
                        let lx = (z_rect.left - w.rect.left) as f32;
                        let ly = (z_rect.top - w.rect.top) as f32;
                        let lw = z_rect.width() as f32;
                        let lh = z_rect.height() as f32;
                        match item.shape {
                            ZoneShape::Rect => inverted_cutouts.push(CutoutShape::Rect {
                                x: lx,
                                y: ly,
                                w: lw,
                                h: lh,
                            }),
                            ZoneShape::Circle => inverted_cutouts.push(CutoutShape::Circle {
                                cx: lx + lw * 0.5,
                                cy: ly + lh * 0.5,
                                rx: lw * 0.5,
                                ry: lh * 0.5,
                            }),
                        }
                        continue;
                    }

                    if hover_suppressed {
                        specs.push(OverlaySpec {
                            key: OverlayKey::Zone(w.hwnd, item.id.clone()),
                            rect: z_rect,
                            target_alpha: 0,
                            fade_ms: cfg.auto_dim.wake_fade_ms,
                            visual: match item.shape {
                                ZoneShape::Rect => OverlayVisual::SolidRect,
                                ZoneShape::Circle => OverlayVisual::Shaped(DibShape::Ellipse {
                                    width: z_rect.width(),
                                    height: z_rect.height(),
                                }),
                            },
                            z_order: OverlayZOrder::AboveTarget(w.hwnd),
                        });
                        continue;
                    }

                    let visual = match item.shape {
                        ZoneShape::Rect => OverlayVisual::SolidRect,
                        ZoneShape::Circle => OverlayVisual::Shaped(DibShape::Ellipse {
                            width: z_rect.width(),
                            height: z_rect.height(),
                        }),
                    };
                    specs.push(OverlaySpec {
                        key: OverlayKey::Zone(w.hwnd, item.id.clone()),
                        rect: z_rect,
                        target_alpha: alpha,
                        fade_ms,
                        visual,
                        z_order: OverlayZOrder::AboveTarget(w.hwnd),
                    });
                }

                if !inverted_cutouts.is_empty() {
                    let target_alpha = if any_inverted_hovered { 0 } else { alpha };
                    let target_fade = if any_inverted_hovered {
                        cfg.auto_dim.wake_fade_ms
                    } else {
                        fade_ms
                    };
                    specs.push(OverlaySpec {
                        key: OverlayKey::Zone(w.hwnd, "__inverted__".to_string()),
                        rect: w.rect,
                        target_alpha,
                        fade_ms: target_fade,
                        visual: OverlayVisual::Shaped(DibShape::InvertedCutouts {
                            width: w.rect.width(),
                            height: w.rect.height(),
                            cutouts: inverted_cutouts,
                        }),
                        z_order: OverlayZOrder::AboveTarget(w.hwnd),
                    });
                }
            }
        }

        self.hover_last_ms.retain(|k, _| live_keys.contains(k));
        specs
    }
}

pub fn compute_zone_screen_rect(item: &ZoneItem, win_rect: &RectI, dpi_scale: f32) -> RectI {
    let base = if item.pinned && item.shape == ZoneShape::Rect {
        let scale = dpi_scale.max(1.0);
        let l = win_rect.left + (item.pin_left as f32 * scale).round() as i32;
        let t = win_rect.top + (item.pin_top as f32 * scale).round() as i32;
        let r = win_rect.right - (item.pin_right as f32 * scale).round() as i32;
        let b = win_rect.bottom - (item.pin_bottom as f32 * scale).round() as i32;
        RectI {
            left: l,
            top: t,
            right: r.max(l + 1),
            bottom: b.max(t + 1),
        }
    } else {
        let ww = win_rect.width() as f32;
        let wh = win_rect.height() as f32;
        let l = win_rect.left + (item.x * ww).round() as i32;
        let t = win_rect.top + (item.y * wh).round() as i32;
        let r = win_rect.left + ((item.x + item.w) * ww).round() as i32;
        let b = win_rect.top + ((item.y + item.h) * wh).round() as i32;
        RectI {
            left: l,
            top: t,
            right: r.max(l + 1),
            bottom: b.max(t + 1),
        }
    };

    let scale = dpi_scale.max(1.0);
    let el = (item.expand_px.left as f32 * scale).round() as i32;
    let et = (item.expand_px.top as f32 * scale).round() as i32;
    let er = (item.expand_px.right as f32 * scale).round() as i32;
    let eb = (item.expand_px.bottom as f32 * scale).round() as i32;

    RectI {
        left: (base.left - el).max(win_rect.left),
        top: (base.top - et).max(win_rect.top),
        right: (base.right + er).min(win_rect.right),
        bottom: (base.bottom + eb).min(win_rect.bottom),
    }
}

// ============================================================================
// Interactive On-Screen Zone Editor (Native Win32 Overlay)
// ============================================================================

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ZoneEditorTargetWin {
    pub hwnd: isize,
    pub exe: String,
    pub title: String,
    pub rect: RectI,
}

#[derive(Debug, Clone)]
pub struct ZoneEditorInit {
    pub virtual_bounds: RectI,
    pub windows: Vec<ZoneEditorTargetWin>,
    pub existing_apps: Vec<ZoneAppConfig>,
}

const EDITOR_CLASS: PCWSTR = w!("OledVeilZoneEditor");

struct EditorState {
    init: ZoneEditorInit,
    apps: Vec<ZoneAppConfig>,
    selected_win_idx: Option<usize>,
    active_tool: ZoneShape,
    invert_next: bool,
    dragging: Option<(i32, i32, i32, i32)>,
    selected_zone_id: Option<String>,
    evt_tx: Sender<Win32Event>,
}

pub unsafe fn launch_native_zone_editor(init: ZoneEditorInit, evt_tx: Sender<Win32Event>) {
    let hinst = GetModuleHandleW(None).unwrap_or_default();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(zone_editor_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: EDITOR_CLASS,
        ..Default::default()
    };
    RegisterClassExW(&wc);

    let bounds = init.virtual_bounds;
    let apps = init.existing_apps.clone();
    let state = Box::new(EditorState {
        init,
        apps,
        selected_win_idx: None,
        active_tool: ZoneShape::Rect,
        invert_next: false,
        dragging: None,
        selected_zone_id: None,
        evt_tx,
    });
    let state_ptr = Box::into_raw(state);

    let Ok(hwnd) = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        EDITOR_CLASS,
        w!("OLED Veil Zone Editor"),
        WS_POPUP,
        bounds.left,
        bounds.top,
        bounds.width().max(100),
        bounds.height().max(100),
        None,
        None,
        hinst,
        Some(state_ptr as *const c_void),
    ) else {
        drop(Box::from_raw(state_ptr));
        return;
    };

    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
    render_editor(hwnd);
    let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
}

unsafe fn render_editor(hwnd: HWND) {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const EditorState;
    if ptr.is_null() {
        return;
    }
    let st = &*ptr;
    let b = st.init.virtual_bounds;
    let w = b.width().max(1);
    let h = b.height().max(1);

    let hdc = CreateCompatibleDC(HDC::default());
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut c_void = std::ptr::null_mut();
    let Ok(hbmp) = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(hdc);
        return;
    };
    let old = SelectObject(hdc, hbmp);
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, (w * h) as usize);

    // Translucent dark backdrop (alpha ~110)
    pixels.fill(0x6E_08_0A_0D);

    // Highlight selected target window
    if let Some(idx) = st.selected_win_idx {
        if let Some(win) = st.init.windows.get(idx) {
            draw_rect_outline(pixels, w, h, b, &win.rect, 0xFF_14_B8_A6, 2);

            // Draw existing zones for this exe
            if let Some(app_cfg) = st.apps.iter().find(|a| a.exe == win.exe) {
                for item in &app_cfg.items {
                    let zr = compute_zone_screen_rect(item, &win.rect, 1.0);
                    let color = if st.selected_zone_id.as_deref() == Some(&item.id) {
                        0xFF_2D_D4_BF
                    } else {
                        0xCC_14_B8_A6
                    };
                    match item.shape {
                        ZoneShape::Rect => {
                            fill_rect_alpha(pixels, w, h, b, &zr, 0x55_14_B8_A6);
                            draw_rect_outline(pixels, w, h, b, &zr, color, 2);
                        }
                        ZoneShape::Circle => {
                            draw_ellipse_outline(pixels, w, h, b, &zr, color);
                        }
                    }
                }
            }
        }
    }

    // Draw live drag preview
    if let Some((x0, y0, x1, y1)) = st.dragging {
        let dr = normalize_drag_rect(x0, y0, x1, y1, (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0);
        match st.active_tool {
            ZoneShape::Rect => {
                fill_rect_alpha(pixels, w, h, b, &dr, 0x66_2D_D4_BF);
                draw_rect_outline(pixels, w, h, b, &dr, 0xFF_2D_D4_BF, 2);
            }
            ZoneShape::Circle => {
                draw_ellipse_outline(pixels, w, h, b, &dr, 0xFF_2D_D4_BF);
            }
        }
    }

    // Draw simple top-center HUD pill (Rect / Circle / Done)
    let hud = RectI {
        left: b.left + (w - 340) / 2,
        top: b.top + 16,
        right: b.left + (w + 340) / 2,
        bottom: b.top + 56,
    };
    fill_rect_alpha(pixels, w, h, b, &hud, 0xEE_15_18_20);
    draw_rect_outline(pixels, w, h, b, &hud, 0xFF_14_B8_A6, 1);

    let pt_dst = POINT { x: b.left, y: b.top };
    let size = SIZE { cx: w, cy: h };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    let _ = UpdateLayeredWindow(
        hwnd,
        HDC::default(),
        Some(&pt_dst),
        Some(&size),
        hdc,
        Some(&pt_src),
        COLORREF(0),
        Some(&blend),
        ULW_ALPHA,
    );

    SelectObject(hdc, old);
    let _ = DeleteObject(hbmp);
    let _ = DeleteDC(hdc);
}

fn normalize_drag_rect(x0: i32, y0: i32, x1: i32, y1: i32, lock_square: bool) -> RectI {
    let mut dx = x1 - x0;
    let mut dy = y1 - y0;
    if lock_square {
        let side = dx.abs().max(dy.abs());
        dx = if dx >= 0 { side } else { -side };
        dy = if dy >= 0 { side } else { -side };
    }
    let rx1 = x0 + dx;
    let ry1 = y0 + dy;
    RectI {
        left: x0.min(rx1),
        top: y0.min(ry1),
        right: x0.max(rx1),
        bottom: y0.max(ry1),
    }
}

fn fill_rect_alpha(pixels: &mut [u32], bw: i32, bh: i32, origin: RectI, r: &RectI, argb: u32) {
    let l = (r.left - origin.left).clamp(0, bw);
    let t = (r.top - origin.top).clamp(0, bh);
    let ri = (r.right - origin.left).clamp(0, bw);
    let bo = (r.bottom - origin.top).clamp(0, bh);
    for y in t..bo {
        let row = (y * bw) as usize;
        for x in l..ri {
            pixels[row + x as usize] = argb;
        }
    }
}

fn draw_rect_outline(
    pixels: &mut [u32],
    bw: i32,
    bh: i32,
    origin: RectI,
    r: &RectI,
    argb: u32,
    thickness: i32,
) {
    let top = RectI { left: r.left, top: r.top, right: r.right, bottom: r.top + thickness };
    let bot = RectI { left: r.left, top: r.bottom - thickness, right: r.right, bottom: r.bottom };
    let left = RectI { left: r.left, top: r.top, right: r.left + thickness, bottom: r.bottom };
    let right = RectI { left: r.right - thickness, top: r.top, right: r.right, bottom: r.bottom };
    fill_rect_alpha(pixels, bw, bh, origin, &top, argb);
    fill_rect_alpha(pixels, bw, bh, origin, &bot, argb);
    fill_rect_alpha(pixels, bw, bh, origin, &left, argb);
    fill_rect_alpha(pixels, bw, bh, origin, &right, argb);
}

fn draw_ellipse_outline(pixels: &mut [u32], bw: i32, bh: i32, origin: RectI, r: &RectI, argb: u32) {
    let l = (r.left - origin.left).clamp(0, bw);
    let t = (r.top - origin.top).clamp(0, bh);
    let ri = (r.right - origin.left).clamp(0, bw);
    let bo = (r.bottom - origin.top).clamp(0, bh);
    let cx = (l + ri) as f32 * 0.5;
    let cy = (t + bo) as f32 * 0.5;
    let rx = ((ri - l) as f32 * 0.5).max(1.0);
    let ry = ((bo - t) as f32 * 0.5).max(1.0);
    for y in t..bo {
        let dy = (y as f32 - cy) / ry;
        let row = (y * bw) as usize;
        for x in l..ri {
            let dx = (x as f32 - cx) / rx;
            let d = (dx * dx + dy * dy).sqrt();
            if (d - 1.0).abs() * rx.min(ry) <= 1.5 {
                pixels[row + x as usize] = argb;
            }
        }
    }
}

unsafe extern "system" fn zone_editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut EditorState;
    if ptr.is_null() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }
    let st = &mut *ptr;

    match msg {
        WM_LBUTTONDOWN => {
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let sx = st.init.virtual_bounds.left + lx;
            let sy = st.init.virtual_bounds.top + ly;

            if st.selected_win_idx.is_none() {
                // Click selects target window underneath
                if let Some((idx, _)) = st
                    .init
                    .windows
                    .iter()
                    .enumerate()
                    .find(|(_, w)| w.rect.contains_point(sx, sy))
                {
                    st.selected_win_idx = Some(idx);
                    if let Ok(cur) = LoadCursorW(None, IDC_CROSS) {
                        let _ = SetCursor(cur);
                    }
                    render_editor(hwnd);
                }
            } else {
                st.dragging = Some((sx, sy, sx, sy));
                SetCapture(hwnd);
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if let Some((x0, y0, _, _)) = st.dragging {
                let lx = (lparam.0 & 0xFFFF) as i16 as i32;
                let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let sx = st.init.virtual_bounds.left + lx;
                let sy = st.init.virtual_bounds.top + ly;
                st.dragging = Some((x0, y0, sx, sy));
                render_editor(hwnd);
            } else if st.selected_win_idx.is_some() {
                if let Ok(cur) = LoadCursorW(None, IDC_CROSS) {
                    let _ = SetCursor(cur);
                }
            } else if let Ok(cur) = LoadCursorW(None, IDC_ARROW) {
                let _ = SetCursor(cur);
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if let Some((x0, y0, x1, y1)) = st.dragging.take() {
                let _ = ReleaseCapture();
                let lock = (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
                let dr = normalize_drag_rect(x0, y0, x1, y1, lock);
                if dr.width() >= 10 && dr.height() >= 10 {
                    if let Some(idx) = st.selected_win_idx {
                        if let Some(win) = st.init.windows.get(idx) {
                            let ww = win.rect.width().max(1) as f32;
                            let wh = win.rect.height().max(1) as f32;
                            let nx = ((dr.left - win.rect.left) as f32 / ww).clamp(0.0, 1.0);
                            let ny = ((dr.top - win.rect.top) as f32 / wh).clamp(0.0, 1.0);
                            let nw = (dr.width() as f32 / ww).clamp(0.01, 1.0);
                            let nh = (dr.height() as f32 / wh).clamp(0.01, 1.0);
                            let new_item = ZoneItem {
                                name: format!(
                                    "{} Zone",
                                    match st.active_tool {
                                        ZoneShape::Rect => "Rect",
                                        ZoneShape::Circle => "Circle",
                                    }
                                ),
                                shape: st.active_tool.clone(),
                                x: nx,
                                y: ny,
                                w: nw,
                                h: nh,
                                invert: st.invert_next,
                                ..Default::default()
                            };
                            let zid = new_item.id.clone();
                            if let Some(app_cfg) = st.apps.iter_mut().find(|a| a.exe == win.exe) {
                                app_cfg.items.push(new_item);
                            } else {
                                st.apps.push(ZoneAppConfig {
                                    exe: win.exe.clone(),
                                    enabled: true,
                                    dim_percent: 100,
                                    fade_ms: 300,
                                    items: vec![new_item],
                                });
                            }
                            st.selected_zone_id = Some(zid);
                        }
                    }
                }
                render_editor(hwnd);
            }
            return LRESULT(0);
        }
        WM_RBUTTONDOWN => {
            // Right-click toggles between Rect and Circle tools
            st.active_tool = match st.active_tool {
                ZoneShape::Rect => ZoneShape::Circle,
                ZoneShape::Circle => ZoneShape::Rect,
            };
            render_editor(hwnd);
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if vk == VK_ESCAPE.0 || vk == VK_RETURN.0 {
                let _ = st.evt_tx.send(Win32Event::ZoneEditorSaved(st.apps.clone()));
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            } else if vk == VK_DELETE.0 {
                if let Some(ref zid) = st.selected_zone_id {
                    for app in &mut st.apps {
                        app.items.retain(|i| &i.id != zid);
                    }
                    st.apps.retain(|a| !a.items.is_empty());
                    st.selected_zone_id = None;
                    render_editor(hwnd);
                }
                return LRESULT(0);
            } else if vk == b'C' as u16 {
                st.active_tool = ZoneShape::Circle;
                render_editor(hwnd);
                return LRESULT(0);
            } else if vk == b'R' as u16 {
                st.active_tool = ZoneShape::Rect;
                render_editor(hwnd);
                return LRESULT(0);
            }
        }
        WM_DESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return LRESULT(0);
        }
        _ => {}
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[allow(dead_code)]
fn _unused_cutout(_: fn(i32, i32, &[CutoutShape], &mut [u32])) {
    let _ = rasterize_inverted_cutouts;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ExpandPx;

    #[test]
    fn normalized_and_pinned_zone_math() {
        let win = RectI {
            left: 100,
            top: 50,
            right: 1100,
            bottom: 850,
        };
        let norm_item = ZoneItem {
            x: 0.1,
            y: 0.2,
            w: 0.5,
            h: 0.25,
            pinned: false,
            ..Default::default()
        };
        let r1 = compute_zone_screen_rect(&norm_item, &win, 1.0);
        assert_eq!(r1, RectI { left: 200, top: 210, right: 700, bottom: 410 });

        let pinned_item = ZoneItem {
            pinned: true,
            pin_left: 0,
            pin_top: 40,
            pin_right: 800,
            pin_bottom: 0,
            expand_px: ExpandPx { left: 0, top: 0, right: 10, bottom: 0 },
            ..Default::default()
        };
        let r2 = compute_zone_screen_rect(&pinned_item, &win, 1.5);
        // top: 50 + 60 = 110; right: 1100 - 1200 clamped to left+1=101, + 15 expand
        assert_eq!(r2.top, 110);
        assert_eq!(r2.bottom, 850);
    }
}
