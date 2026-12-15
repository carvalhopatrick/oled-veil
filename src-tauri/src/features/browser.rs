use crate::config::AppConfig;
use crate::context::{
    is_browser_exe, is_browser_window_class, window_covers_monitor_fullscreen, WindowInfo,
};
use crate::monitors::{MonitorInfo, RectI};
use crate::overlay::bitmap::{DibShape, FeatherEdge};
use crate::overlay::{OverlayKey, OverlaySpec, OverlayVisual, OverlayZOrder};
use crossbeam_channel::{bounded, Sender};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;
use windows::core::VARIANT;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, TRUE};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ControlTypePropertyId,
    UIA_DocumentControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowRect, IsWindowVisible, GW_OWNER,
};

#[derive(Debug, Clone, Copy)]
pub struct BrowserChromeMetrics {
    pub top_px: i32,
    pub left_px: i32,
    pub right_px: i32,
    pub measured_at_ms: u64,
}

#[derive(Debug, Clone, Copy)]
struct CachedBrowserMeasure {
    metrics: Option<BrowserChromeMetrics>,
    win_rect: RectI,
    attempted_at_ms: u64,
}

struct UiaMeasureReq {
    hwnd_raw: isize,
    win_rect: RectI,
    now_ms: u64,
}

#[derive(Debug)]
struct UiaWorkerHandle {
    req_tx: Sender<UiaMeasureReq>,
}

impl UiaWorkerHandle {
    fn spawn(
        cache: Arc<Mutex<HashMap<isize, CachedBrowserMeasure>>>,
        inflight: Arc<Mutex<HashSet<isize>>>,
    ) -> Self {
        let (req_tx, req_rx) = bounded::<UiaMeasureReq>(8);
        let _ = std::thread::Builder::new()
            .name("oled-veil-uia".to_string())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                {
                    let mut uia: Option<IUIAutomation> = None;
                    while let Ok(req) = req_rx.recv() {
                        if uia.is_none() {
                            uia = unsafe {
                                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
                            };
                        }
                        let measured = uia.as_ref().and_then(|u| {
                            measure_browser_viewport_uia(u, req.hwnd_raw, req.win_rect, req.now_ms)
                        });
                        cache.lock().insert(
                            req.hwnd_raw,
                            CachedBrowserMeasure {
                                metrics: measured,
                                win_rect: req.win_rect,
                                attempted_at_ms: req.now_ms,
                            },
                        );
                        inflight.lock().remove(&req.hwnd_raw);
                    }
                }
                unsafe {
                    CoUninitialize();
                }
            });
        Self { req_tx }
    }
}

#[derive(Debug, Default)]
pub struct BrowserDimmer {
    metrics_cache: Arc<Mutex<HashMap<isize, CachedBrowserMeasure>>>,
    measuring_in_flight: Arc<Mutex<HashSet<isize>>>,
    uia_worker: Option<UiaWorkerHandle>,
    /// Window hwnd -> timestamp (ms) when browser window was last active/woken
    last_woken_ms: HashMap<isize, u64>,
    /// Window hwnd -> timestamp (ms) when cursor last hovered over its dimmed strip
    last_strip_hover_ms: HashMap<isize, u64>,
    test_preview_until_ms: u64,
}

impl BrowserDimmer {
    const HOVER_LEAVE_HYSTERESIS_MS: u64 = 350;

    pub fn start_test_preview(&mut self, now_ms: u64) {
        self.test_preview_until_ms = now_ms + 3000;
    }

    pub fn is_test_preview_active(&self, now_ms: u64) -> bool {
        now_ms < self.test_preview_until_ms
    }

    pub fn invalidate_window(&mut self, hwnd: isize) {
        self.metrics_cache.lock().remove(&hwnd);
        self.last_woken_ms.remove(&hwnd);
        self.last_strip_hover_ms.remove(&hwnd);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &mut self,
        cfg: &AppConfig,
        monitors: &[MonitorInfo],
        protected_set: &HashSet<String>,
        windows: &[WindowInfo],
        cursor_pos: (i32, i32),
        address_bar_recent: bool,
        paused: bool,
        session_locked: bool,
        now_ms: u64,
    ) -> Vec<OverlaySpec> {
        let preview = self.is_test_preview_active(now_ms);
        if (!cfg.browser.enabled && !preview) || paused || session_locked {
            return Vec::new();
        }

        let fg_hwnd = unsafe { GetForegroundWindow().0 as isize };
        let mut popup_owners: Option<HashSet<isize>> = None;
        let mut specs = Vec::new();
        let mut active_hwnds = HashSet::new();

        for w in windows {
            if !is_browser_exe(&w.exe, &cfg.rules.extra_browser_exes)
                || !is_browser_window_class(&w.class_name)
            {
                continue;
            }
            let Some(ref mon_id) = w.monitor_id else {
                continue;
            };
            if !protected_set.contains(mon_id) {
                continue;
            }
            let Some(mon) = monitors.iter().find(|m| &m.id == mon_id) else {
                continue;
            };
            if window_covers_monitor_fullscreen(w, mon) {
                continue;
            }
            if cfg.browser.only_when_maximized && !w.is_maximized && !preview {
                continue;
            }

            active_hwnds.insert(w.hwnd);

            // Determine chrome strip geometry
            let ovr = cfg.browser.overrides.get(&w.exe);
            let dpi = mon.dpi_scale;
            let (top_h, left_w, right_w, feather_px) =
                self.resolve_geometry(w, cfg, ovr, dpi, now_ms);

            let top_rect = RectI {
                left: w.rect.left,
                top: w.rect.top,
                right: w.rect.right,
                bottom: (w.rect.top + top_h).min(w.rect.bottom),
            };
            let left_rect = if left_w > 0 {
                Some(RectI {
                    left: w.rect.left,
                    top: top_rect.bottom,
                    right: (w.rect.left + left_w).min(w.rect.right),
                    bottom: w.rect.bottom,
                })
            } else {
                None
            };
            let right_rect = if right_w > 0 {
                Some(RectI {
                    left: (w.rect.right - right_w).max(w.rect.left),
                    top: top_rect.bottom,
                    right: w.rect.right,
                    bottom: w.rect.bottom,
                })
            } else {
                None
            };

            // Wake conditions (unless in test preview)
            let cursor_in_strip = top_rect.contains_point(cursor_pos.0, cursor_pos.1)
                || left_rect
                    .as_ref()
                    .is_some_and(|r| r.contains_point(cursor_pos.0, cursor_pos.1))
                || right_rect
                    .as_ref()
                    .is_some_and(|r| r.contains_point(cursor_pos.0, cursor_pos.1));

            if cursor_in_strip {
                self.last_strip_hover_ms.insert(w.hwnd, now_ms);
            }
            let hover_active = self
                .last_strip_hover_ms
                .get(&w.hwnd)
                .is_some_and(|&t| now_ms.saturating_sub(t) <= Self::HOVER_LEAVE_HYSTERESIS_MS);

            let addr_wake = address_bar_recent && w.hwnd == fg_hwnd;

            if !preview
                && (hover_active
                    || addr_wake
                    || popup_owners
                        .get_or_insert_with(find_open_browser_popup_owners)
                        .contains(&w.hwnd))
            {
                self.last_woken_ms.insert(w.hwnd, now_ms);
                continue;
            }

            let delay_ms = (cfg.browser.delay_sec as u64) * 1000;
            let last_wake = *self.last_woken_ms.entry(w.hwnd).or_insert(now_ms);
            if !preview && now_ms.saturating_sub(last_wake) < delay_ms {
                continue;
            }

            let alpha = ((cfg.browser.dim_percent as f32) * 2.55)
                .round()
                .clamp(0.0, 255.0) as u8;
            let fade_in = if preview { 150 } else { cfg.browser.fade_in_ms };

            if top_rect.width() > 0 && top_rect.height() > 0 {
                let top_overlay = RectI {
                    left: top_rect.left,
                    top: top_rect.top,
                    right: top_rect.right,
                    bottom: (top_rect.bottom + feather_px).min(w.rect.bottom),
                };
                let actual_feather = (top_overlay.bottom - top_rect.bottom).max(0);
                let visual = if actual_feather > 0 {
                    OverlayVisual::Shaped(DibShape::FeatheredStrip {
                        width: top_overlay.width(),
                        height: top_overlay.height(),
                        feather_px: actual_feather,
                        edge: FeatherEdge::Bottom,
                        exclude_left_px: left_w.max(0),
                        exclude_right_px: right_w.max(0),
                    })
                } else {
                    OverlayVisual::SolidRect
                };
                specs.push(OverlaySpec {
                    key: OverlayKey::BrowserTop(w.hwnd),
                    rect: top_overlay,
                    target_alpha: alpha,
                    fade_ms: fade_in,
                    visual,
                    z_order: OverlayZOrder::AboveTarget(w.hwnd),
                });
            }

            if let Some(lr) = left_rect {
                if lr.width() > 0 && lr.height() > 0 {
                    let left_overlay = RectI {
                        left: lr.left,
                        top: lr.top,
                        right: (lr.right + feather_px).min(w.rect.right),
                        bottom: lr.bottom,
                    };
                    let actual_feather = (left_overlay.right - lr.right).max(0);
                    let visual = if actual_feather > 0 {
                        OverlayVisual::Shaped(DibShape::FeatheredStrip {
                            width: left_overlay.width(),
                            height: left_overlay.height(),
                            feather_px: actual_feather,
                            edge: FeatherEdge::Right,
                            exclude_left_px: 0,
                            exclude_right_px: 0,
                        })
                    } else {
                        OverlayVisual::SolidRect
                    };
                    specs.push(OverlaySpec {
                        key: OverlayKey::BrowserLeft(w.hwnd),
                        rect: left_overlay,
                        target_alpha: alpha,
                        fade_ms: fade_in,
                        visual,
                        z_order: OverlayZOrder::AboveTarget(w.hwnd),
                    });
                }
            }

            if let Some(rr) = right_rect {
                if rr.width() > 0 && rr.height() > 0 {
                    let right_overlay = RectI {
                        left: (rr.left - feather_px).max(w.rect.left),
                        top: rr.top,
                        right: rr.right,
                        bottom: rr.bottom,
                    };
                    let actual_feather = (rr.left - right_overlay.left).max(0);
                    let visual = if actual_feather > 0 {
                        OverlayVisual::Shaped(DibShape::FeatheredStrip {
                            width: right_overlay.width(),
                            height: right_overlay.height(),
                            feather_px: actual_feather,
                            edge: FeatherEdge::Left,
                            exclude_left_px: 0,
                            exclude_right_px: 0,
                        })
                    } else {
                        OverlayVisual::SolidRect
                    };
                    specs.push(OverlaySpec {
                        key: OverlayKey::BrowserRight(w.hwnd),
                        rect: right_overlay,
                        target_alpha: alpha,
                        fade_ms: fade_in,
                        visual,
                        z_order: OverlayZOrder::AboveTarget(w.hwnd),
                    });
                }
            }
        }

        self.last_woken_ms.retain(|h, _| active_hwnds.contains(h));
        self.last_strip_hover_ms
            .retain(|h, _| active_hwnds.contains(h));

        specs
    }

    const REMEASURE_INTERVAL_MS: u64 = 4000;

    fn resolve_geometry(
        &mut self,
        w: &WindowInfo,
        cfg: &AppConfig,
        ovr: Option<&crate::config::BrowserOverride>,
        dpi: f32,
        now_ms: u64,
    ) -> (i32, i32, i32, i32) {
        let feather_logical = ovr
            .and_then(|o| (o.feather_px >= 0).then_some(o.feather_px as u32))
            .unwrap_or(cfg.browser.default_feather_px);
        let feather_px = (feather_logical as f32 * dpi).round() as i32;

        let explicit_h = ovr.map(|o| o.height_px).unwrap_or(-1);
        let explicit_l = ovr.map(|o| o.left_px).unwrap_or(-1);
        let explicit_r = ovr.map(|o| o.right_px).unwrap_or(-1);

        let need_auto = !cfg.browser.force_fallback_height
            && (explicit_h < 0
                || (cfg.browser.dim_sidebars
                    && cfg.browser.auto_detect_sidebars
                    && (explicit_l < 0 || explicit_r < 0)));

        let mut measured = None;
        if need_auto {
            let cached = self.metrics_cache.lock().get(&w.hwnd).copied();
            let stale = match cached {
                Some(c) => {
                    c.win_rect != w.rect
                        || now_ms.saturating_sub(c.attempted_at_ms) > Self::REMEASURE_INTERVAL_MS
                }
                None => true,
            };
            if stale {
                if w.class_name.starts_with("Chrome_") {
                    if let Some(m) = measure_chromium_render_child(w.hwnd, w.rect, now_ms) {
                        self.metrics_cache.lock().insert(
                            w.hwnd,
                            CachedBrowserMeasure {
                                metrics: Some(m),
                                win_rect: w.rect,
                                attempted_at_ms: now_ms,
                            },
                        );
                        measured = Some(m);
                    } else {
                        measured = cached.and_then(|c| c.metrics);
                        self.dispatch_uia_measure(w.hwnd, w.rect, now_ms);
                    }
                } else {
                    measured = cached.and_then(|c| c.metrics);
                    self.dispatch_uia_measure(w.hwnd, w.rect, now_ms);
                }
            } else {
                measured = cached.and_then(|c| c.metrics);
            }
        }

        let top_h = if explicit_h == 0 {
            0
        } else if explicit_h > 0 {
            (explicit_h as f32 * dpi).round() as i32
        } else if cfg.browser.force_fallback_height {
            (cfg.browser.fallback_height_px as f32 * dpi).round() as i32
        } else if let Some(m) = measured {
            if m.top_px > 0 {
                m.top_px
            } else {
                (cfg.browser.fallback_height_px as f32 * dpi).round() as i32
            }
        } else {
            (cfg.browser.fallback_height_px as f32 * dpi).round() as i32
        };

        let (left_w, right_w) = if !cfg.browser.dim_sidebars {
            (0, 0)
        } else {
            let l = if explicit_l == 0 {
                0
            } else if explicit_l > 0 {
                (explicit_l as f32 * dpi).round() as i32
            } else if cfg.browser.auto_detect_sidebars {
                measured.map(|m| m.left_px).unwrap_or(0)
            } else {
                0
            };
            let r = if explicit_r == 0 {
                0
            } else if explicit_r > 0 {
                (explicit_r as f32 * dpi).round() as i32
            } else if cfg.browser.auto_detect_sidebars {
                measured.map(|m| m.right_px).unwrap_or(0)
            } else {
                0
            };
            (l, r)
        };

        (top_h, left_w, right_w, feather_px)
    }

    fn dispatch_uia_measure(&mut self, hwnd_raw: isize, win_rect: RectI, now_ms: u64) {
        {
            let mut inflight = self.measuring_in_flight.lock();
            if !inflight.insert(hwnd_raw) {
                return;
            }
        }
        let worker = self.uia_worker.get_or_insert_with(|| {
            UiaWorkerHandle::spawn(self.metrics_cache.clone(), self.measuring_in_flight.clone())
        });
        if worker
            .req_tx
            .try_send(UiaMeasureReq {
                hwnd_raw,
                win_rect,
                now_ms,
            })
            .is_err()
        {
            self.measuring_in_flight.lock().remove(&hwnd_raw);
        }
    }
}

fn slice_eq_ascii(slice: &[u16], ascii: &str) -> bool {
    slice.len() == ascii.len()
        && slice
            .iter()
            .zip(ascii.bytes())
            .all(|(&u, b)| u == b as u16)
}

fn measure_chromium_render_child(
    hwnd_raw: isize,
    win_rect: RectI,
    now_ms: u64,
) -> Option<BrowserChromeMetrics> {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let mut child_rect = RECT::default();
    let mut state = (false, &mut child_rect);
    let found = unsafe {
        let _ = EnumChildWindows(
            hwnd,
            Some(find_chromium_render_child),
            LPARAM(&mut state as *mut _ as isize),
        );
        state.0
    };
    if found {
        let v = RectI::from(child_rect);
        if v.width() > 50 && v.height() > 50 {
            return Some(BrowserChromeMetrics {
                top_px: (v.top - win_rect.top).clamp(0, 400),
                left_px: (v.left - win_rect.left).clamp(0, 600),
                right_px: (win_rect.right - v.right).clamp(0, 600),
                measured_at_ms: now_ms,
            });
        }
    }
    None
}

fn measure_browser_viewport_uia(
    uia: &IUIAutomation,
    hwnd_raw: isize,
    win_rect: RectI,
    now_ms: u64,
) -> Option<BrowserChromeMetrics> {
    let hwnd = HWND(hwnd_raw as *mut c_void);
    unsafe {
        let Ok(root) = uia.ElementFromHandle(hwnd) else {
            return None;
        };
        let doc_var = VARIANT::from(UIA_DocumentControlTypeId.0);
        let Ok(cond) = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &doc_var) else {
            return None;
        };
        let Ok(doc) = root.FindFirst(TreeScope_Descendants, &cond) else {
            return None;
        };
        let Ok(rect) = doc.CurrentBoundingRectangle() else {
            return None;
        };
        let v = RectI::from(rect);
        if v.width() > 50 && v.height() > 50 {
            return Some(BrowserChromeMetrics {
                top_px: (v.top - win_rect.top).clamp(0, 400),
                left_px: (v.left - win_rect.left).clamp(0, 600),
                right_px: (win_rect.right - v.right).clamp(0, 600),
                measured_at_ms: now_ms,
            });
        }
    }
    None
}

unsafe extern "system" fn find_chromium_render_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam.0 as *mut (bool, *mut RECT));
    let mut buf = [0u16; 64];
    let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
    if slice_eq_ascii(&buf[..len], "Chrome_RenderWidgetHostHWND")
        && IsWindowVisible(hwnd).as_bool()
    {
        let mut r = RECT::default();
        if GetWindowRect(hwnd, &mut r).is_ok() {
            *state.1 = r;
            state.0 = true;
            return BOOL(0);
        }
    }
    TRUE
}

fn find_open_browser_popup_owners() -> HashSet<isize> {
    let mut owners = HashSet::new();
    let mut hwnds: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_popup_cb), LPARAM(&mut hwnds as *mut _ as isize));
        for hwnd in hwnds {
            if !IsWindowVisible(hwnd).as_bool() {
                continue;
            }
            let mut buf = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut buf).max(0) as usize;
            let cls = &buf[..len];
            if slice_eq_ascii(cls, "#32768")
                || slice_eq_ascii(cls, "Chrome_WidgetWin_2")
                || slice_eq_ascii(cls, "MozillaDropShadowWindowClass")
            {
                if let Ok(owner) = GetWindow(hwnd, GW_OWNER) {
                    if !owner.is_invalid() {
                        owners.insert(owner.0 as isize);
                    }
                }
            }
        }
    }
    owners
}

unsafe extern "system" fn enum_popup_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<HWND>);
    list.push(hwnd);
    TRUE
}
