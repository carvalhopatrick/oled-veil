use crate::config::{AppConfig, ZoneAppConfig, ZoneItem, ZoneShape};
use crate::context::WindowInfo;
use crate::monitors::{MonitorInfo, RectI};
use crate::overlay::bitmap::{rasterize_inverted_cutouts, CutoutShape, DibShape};
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder, Win32Event};
use crossbeam_channel::Sender;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
    SelectObject, SetBkMode, SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX, DT_SINGLELINE,
    DT_VCENTER, FF_SWISS, FW_NORMAL, FW_SEMIBOLD, HDC, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_DELETE, VK_ESCAPE, VK_RETURN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetWindowLongPtrW, LoadCursorW,
    RegisterClassExW, SetCursor, SetForegroundWindow, SetWindowLongPtrW, ShowWindow,
    UpdateLayeredWindow, GWLP_USERDATA, IDC_ARROW, IDC_CROSS, IDC_HAND, SW_SHOWNORMAL, ULW_ALPHA,
    WM_DESTROY, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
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
    if let Ok(existing) = FindWindowW(EDITOR_CLASS, None) {
        if !existing.0.is_null() {
            let _ = ShowWindow(existing, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(existing);
            return;
        }
    }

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
    let _ = SetForegroundWindow(hwnd);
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
    let Some(pixel_count) = (w as usize).checked_mul(h as usize) else {
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(hdc);
        return;
    };
    if bits.is_null() || pixel_count == 0 {
        let _ = DeleteObject(hbmp);
        let _ = DeleteDC(hdc);
        return;
    }
    let old = SelectObject(hdc, hbmp);
    let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, pixel_count);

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
                            fill_rect_alpha(
                                pixels,
                                w,
                                h,
                                b,
                                &zr,
                                premultiply_argb(0x55, 0x14, 0xB8, 0xA6),
                            );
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
                fill_rect_alpha(
                    pixels,
                    w,
                    h,
                    b,
                    &dr,
                    premultiply_argb(0x66, 0x2D, 0xD4, 0xBF),
                );
                draw_rect_outline(pixels, w, h, b, &dr, 0xFF_2D_D4_BF, 2);
            }
            ZoneShape::Circle => {
                draw_ellipse_outline(pixels, w, h, b, &dr, 0xFF_2D_D4_BF);
            }
        }
    }

    // Draw interactive top-center HUD toolbar + hint bar
    let hud = compute_hud_layout(b);
    draw_hud_toolbar(hdc, pixels, w, h, b, st, &hud);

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

fn premultiply_argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    let a32 = a as u32;
    let pr = (r as u32 * a32) / 255;
    let pg = (g as u32 * a32) / 255;
    let pb = (b as u32 * a32) / 255;
    (a32 << 24) | (pr << 16) | (pg << 8) | pb
}

fn rgb_to_colorref(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF((r as u32) | ((g as u32) << 8) | ((b as u32) << 16))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HudAction {
    ToolRect,
    ToolCircle,
    ToggleInvert,
    DeleteSelected,
    SaveDone,
    Cancel,
}

#[derive(Debug, Clone, Copy)]
struct HudLayout {
    bar: RectI,
    hint_bar: RectI,
    btn_rect: RectI,
    btn_circle: RectI,
    btn_invert: RectI,
    btn_delete: RectI,
    btn_done: RectI,
    btn_cancel: RectI,
}

fn compute_hud_layout(b: RectI) -> HudLayout {
    const BAR_W: i32 = 588;
    const BAR_H: i32 = 46;
    const HINT_H: i32 = 26;
    const PAD: i32 = 8;
    const GAP: i32 = 8;

    let w = b.width().max(1);
    let bar_left = b.left + (w - BAR_W) / 2;
    let bar_top = b.top + 16;
    let bar = RectI {
        left: bar_left,
        top: bar_top,
        right: bar_left + BAR_W,
        bottom: bar_top + BAR_H,
    };
    let hint_bar = RectI {
        left: bar_left,
        top: bar.bottom + 8,
        right: bar_left + BAR_W,
        bottom: bar.bottom + 8 + HINT_H,
    };

    let btn_top = bar_top + PAD;
    let btn_bot = bar_top + BAR_H - PAD;
    let mut x = bar_left + PAD;
    let mut next_btn = |width: i32| {
        let r = RectI {
            left: x,
            top: btn_top,
            right: x + width,
            bottom: btn_bot,
        };
        x += width + GAP;
        r
    };

    let btn_rect = next_btn(88);
    let btn_circle = next_btn(94);
    let btn_invert = next_btn(90);
    let btn_delete = next_btn(76);
    let btn_done = next_btn(104);
    let btn_cancel = next_btn(80);

    HudLayout {
        bar,
        hint_bar,
        btn_rect,
        btn_circle,
        btn_invert,
        btn_delete,
        btn_done,
        btn_cancel,
    }
}

impl HudLayout {
    fn hit_test(&self, sx: i32, sy: i32) -> Option<HudAction> {
        let candidates = [
            (self.btn_rect, HudAction::ToolRect),
            (self.btn_circle, HudAction::ToolCircle),
            (self.btn_invert, HudAction::ToggleInvert),
            (self.btn_delete, HudAction::DeleteSelected),
            (self.btn_done, HudAction::SaveDone),
            (self.btn_cancel, HudAction::Cancel),
        ];
        candidates
            .into_iter()
            .find(|(rect, _)| rect.contains_point(sx, sy))
            .map(|(_, action)| action)
    }
}

struct HudBtnStyle {
    rect: RectI,
    bg: u32,
    border: u32,
    text_color: COLORREF,
    label: &'static str,
    text_left_pad: i32,
}

unsafe fn draw_hud_toolbar(
    hdc: HDC,
    pixels: &mut [u32],
    bw: i32,
    bh: i32,
    origin: RectI,
    st: &EditorState,
    hud: &HudLayout,
) {
    fill_rect_alpha(pixels, bw, bh, origin, &hud.bar, 0xFF_15_18_20);
    draw_rect_outline(pixels, bw, bh, origin, &hud.bar, 0xFF_14_B8_A6, 1);

    fill_rect_alpha(pixels, bw, bh, origin, &hud.hint_bar, 0xFF_10_12_17);
    draw_rect_outline(pixels, bw, bh, origin, &hud.hint_bar, 0xFF_27_2B_36, 1);

    let rect_active = st.active_tool == ZoneShape::Rect;
    let circle_active = st.active_tool == ZoneShape::Circle;
    let invert_active = st.invert_next;
    let has_selected_zone = st.selected_zone_id.is_some();

    let buttons = [
        HudBtnStyle {
            rect: hud.btn_rect,
            bg: if rect_active { 0xFF_11_3D_39 } else { 0xFF_1E_22_2D },
            border: if rect_active { 0xFF_2D_D4_BF } else { 0xFF_33_39_47 },
            text_color: if rect_active {
                rgb_to_colorref(0x2D, 0xD4, 0xBF)
            } else {
                rgb_to_colorref(0xD4, 0xD4, 0xD8)
            },
            label: "Rect (R)",
            text_left_pad: 18,
        },
        HudBtnStyle {
            rect: hud.btn_circle,
            bg: if circle_active { 0xFF_11_3D_39 } else { 0xFF_1E_22_2D },
            border: if circle_active { 0xFF_2D_D4_BF } else { 0xFF_33_39_47 },
            text_color: if circle_active {
                rgb_to_colorref(0x2D, 0xD4, 0xBF)
            } else {
                rgb_to_colorref(0xD4, 0xD4, 0xD8)
            },
            label: "Circle (C)",
            text_left_pad: 18,
        },
        HudBtnStyle {
            rect: hud.btn_invert,
            bg: if invert_active { 0xFF_3B_28_12 } else { 0xFF_1E_22_2D },
            border: if invert_active { 0xFF_FB_92_3C } else { 0xFF_33_39_47 },
            text_color: if invert_active {
                rgb_to_colorref(0xFD, 0xBA, 0x74)
            } else {
                rgb_to_colorref(0xD4, 0xD4, 0xD8)
            },
            label: "Invert (I)",
            text_left_pad: 0,
        },
        HudBtnStyle {
            rect: hud.btn_delete,
            bg: if has_selected_zone { 0xFF_1E_22_2D } else { 0xFF_19_1C_24 },
            border: if has_selected_zone { 0xFF_33_39_47 } else { 0xFF_26_2A_35 },
            text_color: if has_selected_zone {
                rgb_to_colorref(0xD4, 0xD4, 0xD8)
            } else {
                rgb_to_colorref(0x52, 0x52, 0x5B)
            },
            label: "Delete",
            text_left_pad: 0,
        },
        HudBtnStyle {
            rect: hud.btn_done,
            bg: 0xFF_14_B8_A6,
            border: 0xFF_2D_D4_BF,
            text_color: rgb_to_colorref(0x0B, 0x0C, 0x0F),
            label: "Done (Enter)",
            text_left_pad: 0,
        },
        HudBtnStyle {
            rect: hud.btn_cancel,
            bg: 0xFF_1E_22_2D,
            border: 0xFF_33_39_47,
            text_color: rgb_to_colorref(0xA1, 0xA1, 0xAA),
            label: "Cancel",
            text_left_pad: 0,
        },
    ];

    for btn in &buttons {
        fill_rect_alpha(pixels, bw, bh, origin, &btn.rect, btn.bg);
        draw_rect_outline(pixels, bw, bh, origin, &btn.rect, btn.border, 1);
    }

    // Draw 10x10 shape icons on Rect and Circle buttons
    let rect_icon_color = if rect_active { 0xFF_2D_D4_BF } else { 0xFF_D4_D4_D8 };
    let rect_icon_top = (hud.btn_rect.top + hud.btn_rect.bottom) / 2 - 5;
    let rect_icon = RectI {
        left: hud.btn_rect.left + 10,
        top: rect_icon_top,
        right: hud.btn_rect.left + 20,
        bottom: rect_icon_top + 10,
    };
    draw_rect_outline(pixels, bw, bh, origin, &rect_icon, rect_icon_color, 1);

    let circle_icon_color = if circle_active { 0xFF_2D_D4_BF } else { 0xFF_D4_D4_D8 };
    let circle_icon_top = (hud.btn_circle.top + hud.btn_circle.bottom) / 2 - 5;
    let circle_icon = RectI {
        left: hud.btn_circle.left + 10,
        top: circle_icon_top,
        right: hud.btn_circle.left + 20,
        bottom: circle_icon_top + 10,
    };
    draw_ellipse_outline(pixels, bw, bh, origin, &circle_icon, circle_icon_color);

    let btn_font = CreateFontW(
        -14,
        0,
        0,
        0,
        FW_SEMIBOLD.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        ANTIALIASED_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
        w!("Segoe UI"),
    );
    let hint_font = CreateFontW(
        -13,
        0,
        0,
        0,
        FW_NORMAL.0 as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        ANTIALIASED_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
        w!("Segoe UI"),
    );

    let old_font = SelectObject(hdc, btn_font);
    SetBkMode(hdc, TRANSPARENT);
    let draw_flags = DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;

    for btn in &buttons {
        SetTextColor(hdc, btn.text_color);
        let mut r = RECT {
            left: (btn.rect.left - origin.left) + btn.text_left_pad,
            top: btn.rect.top - origin.top,
            right: btn.rect.right - origin.left,
            bottom: btn.rect.bottom - origin.top,
        };
        let mut wide: Vec<u16> = btn.label.encode_utf16().collect();
        let _ = DrawTextW(hdc, &mut wide, &mut r, draw_flags);
    }

    let hint_text = match st.selected_win_idx.and_then(|i| st.init.windows.get(i)) {
        None => "Step 1: Click any window to target it  •  Esc to cancel".to_string(),
        Some(win) => {
            let tool_name = match st.active_tool {
                ZoneShape::Rect => "Rect",
                ZoneShape::Circle => "Circle",
            };
            let inv = if st.invert_next { " (Inverted)" } else { "" };
            format!(
                "Target: {}  •  Drag to draw {}{}  •  Shift = square  •  Right-click = switch tool",
                win.exe, tool_name, inv
            )
        }
    };
    SelectObject(hdc, hint_font);
    SetTextColor(hdc, rgb_to_colorref(0xA1, 0xA1, 0xAA));
    let mut hint_rect = RECT {
        left: (hud.hint_bar.left - origin.left) + 10,
        top: hud.hint_bar.top - origin.top,
        right: (hud.hint_bar.right - origin.left) - 10,
        bottom: hud.hint_bar.bottom - origin.top,
    };
    let mut hint_wide: Vec<u16> = hint_text.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut hint_wide, &mut hint_rect, draw_flags);

    // GDI DrawTextW zeroes out the alpha byte in 32-bit DIBs; restore 0xFF alpha across opaque HUD bars.
    let _ = GdiFlush();
    for bar_rect in [hud.bar, hud.hint_bar] {
        let l = (bar_rect.left - origin.left).clamp(0, bw);
        let t = (bar_rect.top - origin.top).clamp(0, bh);
        let ri = (bar_rect.right - origin.left).clamp(0, bw);
        let bo = (bar_rect.bottom - origin.top).clamp(0, bh);
        for y in t..bo {
            let row = (y * bw) as usize;
            for x in l..ri {
                pixels[row + x as usize] |= 0xFF00_0000;
            }
        }
    }

    SelectObject(hdc, old_font);
    let _ = DeleteObject(btn_font);
    let _ = DeleteObject(hint_font);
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

            let hud = compute_hud_layout(st.init.virtual_bounds);
            if let Some(action) = hud.hit_test(sx, sy) {
                match action {
                    HudAction::ToolRect => {
                        st.active_tool = ZoneShape::Rect;
                        render_editor(hwnd);
                    }
                    HudAction::ToolCircle => {
                        st.active_tool = ZoneShape::Circle;
                        render_editor(hwnd);
                    }
                    HudAction::ToggleInvert => {
                        st.invert_next = !st.invert_next;
                        render_editor(hwnd);
                    }
                    HudAction::DeleteSelected => {
                        delete_selected_zone(st);
                        render_editor(hwnd);
                    }
                    HudAction::SaveDone => {
                        let _ = st.evt_tx.send(Win32Event::ZoneEditorSaved(st.apps.clone()));
                        let _ = DestroyWindow(hwnd);
                    }
                    HudAction::Cancel => {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                return LRESULT(0);
            }
            if hud.bar.contains_point(sx, sy) || hud.hint_bar.contains_point(sx, sy) {
                return LRESULT(0);
            }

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
            let lx = (lparam.0 & 0xFFFF) as i16 as i32;
            let ly = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let sx = st.init.virtual_bounds.left + lx;
            let sy = st.init.virtual_bounds.top + ly;

            if let Some((x0, y0, _, _)) = st.dragging {
                st.dragging = Some((x0, y0, sx, sy));
                render_editor(hwnd);
            } else {
                let hud = compute_hud_layout(st.init.virtual_bounds);
                let cursor_id = if hud.hit_test(sx, sy).is_some() {
                    IDC_HAND
                } else if hud.bar.contains_point(sx, sy) || hud.hint_bar.contains_point(sx, sy) {
                    IDC_ARROW
                } else if st.selected_win_idx.is_some() {
                    IDC_CROSS
                } else {
                    IDC_ARROW
                };
                if let Ok(cur) = LoadCursorW(None, cursor_id) {
                    let _ = SetCursor(cur);
                }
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
            if vk == VK_RETURN.0 {
                let _ = st.evt_tx.send(Win32Event::ZoneEditorSaved(st.apps.clone()));
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            } else if vk == VK_ESCAPE.0 {
                let _ = DestroyWindow(hwnd);
                return LRESULT(0);
            } else if vk == VK_DELETE.0 {
                if delete_selected_zone(st) {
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
            } else if vk == b'I' as u16 {
                st.invert_next = !st.invert_next;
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

fn delete_selected_zone(st: &mut EditorState) -> bool {
    let Some(ref zid) = st.selected_zone_id else {
        return false;
    };
    for app in &mut st.apps {
        app.items.retain(|i| &i.id != zid);
    }
    st.apps.retain(|a| !a.items.is_empty());
    st.selected_zone_id = None;
    true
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

    #[test]
    fn hud_layout_hit_tests_all_buttons_and_empty_space() {
        let bounds = RectI { left: 0, top: 0, right: 1920, bottom: 1080 };
        let hud = compute_hud_layout(bounds);
        let center_of = |r: RectI| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);

        let checks = [
            (hud.btn_rect, Some(HudAction::ToolRect)),
            (hud.btn_circle, Some(HudAction::ToolCircle)),
            (hud.btn_invert, Some(HudAction::ToggleInvert)),
            (hud.btn_delete, Some(HudAction::DeleteSelected)),
            (hud.btn_done, Some(HudAction::SaveDone)),
            (hud.btn_cancel, Some(HudAction::Cancel)),
        ];
        for (rect, expected) in checks {
            let (cx, cy) = center_of(rect);
            assert_eq!(hud.hit_test(cx, cy), expected);
        }

        // Empty space outside buttons and inside hint bar should not hit a button
        assert_eq!(hud.hit_test(hud.bar.left + 2, hud.bar.top + 2), None);
        let (hx, hy) = center_of(hud.hint_bar);
        assert_eq!(hud.hit_test(hx, hy), None);
        assert_eq!(hud.hit_test(10, 500), None);
    }
}
