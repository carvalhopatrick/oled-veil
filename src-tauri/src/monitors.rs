use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QueryDisplayConfig, DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ONLY_ACTIVE_PATHS,
};
use windows::Win32::Foundation::{BOOL, LPARAM, LUID, RECT, TRUE};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
    HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub fn width(&self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersection_area(&self, other: &RectI) -> i64 {
        let l = self.left.max(other.left);
        let t = self.top.max(other.top);
        let r = self.right.min(other.right);
        let b = self.bottom.min(other.bottom);
        if r > l && b > t {
            (r - l) as i64 * (b - t) as i64
        } else {
            0
        }
    }

    pub fn center(&self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }
}

impl From<RECT> for RectI {
    fn from(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub device_path: String,
    pub friendly_name: String,
    pub gdi_name: String,
    pub hmonitor: isize,
    pub rect: RectI,
    pub work_area: RectI,
    pub dpi_scale: f32,
    pub refresh_hz: u32,
    pub is_primary: bool,
    pub hdr_supported: bool,
    pub hdr_enabled: bool,
    pub acm_enabled: bool,
    pub adapter_id_low: u32,
    pub adapter_id_high: i32,
    pub source_id: u32,
    pub target_id: u32,
}

// Windows 11 24H2+ (build >= 26100) DisplayConfig structs (wingdi.h)
const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2: i32 = 15;
const DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE: i32 = 16;
const DISPLAYCONFIG_ADVANCED_COLOR_MODE_HDR: i32 = 2;

#[repr(C)]
struct DisplayConfigGetAdvancedColorInfo {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32, // bit 0: supported, bit 1: enabled, bit 2: wideColorEnforced, bit 3: forceDisabled
    color_encoding: i32,
    bits_per_color_channel: u32,
}

#[repr(C)]
struct DisplayConfigGetAdvancedColorInfo2 {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32, // bit 0: advancedColorSupported, bit 1: advancedColorActive, bit 2: reserved, bit 3: advancedColorLimitedByPolicy, bit 4: highDynamicRangeSupported, bit 5: highDynamicRangeUserEnabled, bit 6: wideColorSupported, bit 7: wideColorUserEnabled
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32, // 0 = SDR, 1 = WCG/ACM, 2 = HDR
}

#[repr(C)]
struct DisplayConfigSetAdvancedColorState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    enable_advanced_color: u32,
}

#[repr(C)]
struct DisplayConfigSetHdrState {
    header: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    enable_hdr: u32,
}

fn parse_advanced_color_info_2(value: u32, active_color_mode: i32) -> (bool, bool, bool) {
    let hdr_supported = (value & (1 << 4)) != 0;
    let hdr_enabled = active_color_mode == DISPLAYCONFIG_ADVANCED_COLOR_MODE_HDR;
    let acm_enabled = active_color_mode == 1 || (value & (1 << 7)) != 0;
    (hdr_supported, hdr_enabled, acm_enabled)
}

fn parse_advanced_color_info_legacy(value: u32) -> (bool, bool, bool) {
    let supported = (value & 1) != 0;
    let enabled = (value & (1 << 1)) != 0;
    let wide_color_enforced = (value & (1 << 2)) != 0;
    let force_disabled = (value & (1 << 3)) != 0;
    (
        supported && !force_disabled,
        enabled && !wide_color_enforced && !force_disabled,
        wide_color_enforced && !force_disabled,
    )
}

fn utf16_z_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end]).trim().to_string()
}

struct DisplayConfigTargetMeta {
    stable_id: String,
    device_path: String,
    friendly_name: String,
    gdi_name: String,
    adapter_id: LUID,
    source_id: u32,
    target_id: u32,
    hdr_supported: bool,
    hdr_enabled: bool,
    acm_enabled: bool,
}

fn query_display_config_meta() -> HashMap<String, DisplayConfigTargetMeta> {
    let mut result = HashMap::new();
    let mut num_paths = 0u32;
    let mut num_modes = 0u32;
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut num_paths, &mut num_modes).0 != 0 {
            return result;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); num_paths as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); num_modes as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut num_paths,
            paths.as_mut_ptr(),
            &mut num_modes,
            modes.as_mut_ptr(),
            None,
        )
        .0 != 0
        {
            return result;
        }
        paths.truncate(num_paths as usize);

        for path in paths {
            let adapter_id = path.sourceInfo.adapterId;
            let source_id = path.sourceInfo.id;
            let target_id = path.targetInfo.id;

            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src_name.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src_name.header.adapterId = adapter_id;
            src_name.header.id = source_id;
            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            let gdi_name = utf16_z_to_string(&src_name.viewGdiDeviceName);
            if gdi_name.is_empty() {
                continue;
            }

            let mut tgt_name = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt_name.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt_name.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt_name.header.adapterId = path.targetInfo.adapterId;
            tgt_name.header.id = target_id;
            let tgt_ok = DisplayConfigGetDeviceInfo(&mut tgt_name.header) == 0;

            let device_path = if tgt_ok {
                utf16_z_to_string(&tgt_name.monitorDevicePath)
            } else {
                String::new()
            };
            let friendly_name = if tgt_ok {
                let s = utf16_z_to_string(&tgt_name.monitorFriendlyDeviceName);
                if s.is_empty() {
                    gdi_name.clone()
                } else {
                    s
                }
            } else {
                gdi_name.clone()
            };

            let stable_id = if !device_path.is_empty() {
                device_path.clone()
            } else if tgt_ok {
                format!(
                    "{}_{:04X}_{:04X}",
                    friendly_name, tgt_name.edidManufactureId, tgt_name.edidProductCodeId
                )
            } else {
                gdi_name.clone()
            };

            let (hdr_supported, hdr_enabled, acm_enabled) =
                query_target_hdr(path.targetInfo.adapterId, target_id);

            result.insert(
                gdi_name.clone(),
                DisplayConfigTargetMeta {
                    stable_id,
                    device_path,
                    friendly_name,
                    gdi_name,
                    adapter_id: path.targetInfo.adapterId,
                    source_id,
                    target_id,
                    hdr_supported,
                    hdr_enabled,
                    acm_enabled,
                },
            );
        }
    }
    result
}

unsafe fn query_target_hdr(adapter_id: LUID, target_id: u32) -> (bool, bool, bool) {
    let mut info2: DisplayConfigGetAdvancedColorInfo2 = std::mem::zeroed();
    info2.header.r#type = windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_TYPE(
        DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2,
    );
    info2.header.size = size_of::<DisplayConfigGetAdvancedColorInfo2>() as u32;
    info2.header.adapterId = adapter_id;
    info2.header.id = target_id;
    if DisplayConfigGetDeviceInfo(&mut info2.header) == 0 {
        return parse_advanced_color_info_2(info2.value, info2.active_color_mode);
    }

    let mut info: DisplayConfigGetAdvancedColorInfo = std::mem::zeroed();
    info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
    info.header.size = size_of::<DisplayConfigGetAdvancedColorInfo>() as u32;
    info.header.adapterId = adapter_id;
    info.header.id = target_id;
    if DisplayConfigGetDeviceInfo(&mut info.header) == 0 {
        return parse_advanced_color_info_legacy(info.value);
    }
    (false, false, false)
}

unsafe extern "system" fn enum_monitor_cb(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<(HMONITOR, MONITORINFOEXW)>);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
        list.push((hmon, mi));
    }
    TRUE
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let meta_map = query_display_config_meta();
    let mut raw_list: Vec<(HMONITOR, MONITORINFOEXW)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(enum_monitor_cb),
            LPARAM(&mut raw_list as *mut _ as isize),
        );
    }

    let mut monitors = Vec::with_capacity(raw_list.len());
    for (hmon, mi) in raw_list {
        let gdi_name = utf16_z_to_string(&mi.szDevice);
        let is_primary = (mi.monitorInfo.dwFlags & 1) != 0;

        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        unsafe {
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        }
        let dpi_scale = (dpi_x as f32 / 96.0).max(1.0);

        let mut devmode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let refresh_hz = unsafe {
            let wide: Vec<u16> = gdi_name.encode_utf16().chain(std::iter::once(0)).collect();
            if EnumDisplaySettingsW(PCWSTR(wide.as_ptr()), ENUM_CURRENT_SETTINGS, &mut devmode)
                .as_bool()
            {
                devmode.dmDisplayFrequency
            } else {
                60
            }
        };

        if let Some(meta) = meta_map.get(&gdi_name) {
            monitors.push(MonitorInfo {
                id: meta.stable_id.clone(),
                device_path: meta.device_path.clone(),
                friendly_name: meta.friendly_name.clone(),
                gdi_name: meta.gdi_name.clone(),
                hmonitor: hmon.0 as isize,
                rect: RectI::from(mi.monitorInfo.rcMonitor),
                work_area: RectI::from(mi.monitorInfo.rcWork),
                dpi_scale,
                refresh_hz,
                is_primary,
                hdr_supported: meta.hdr_supported,
                hdr_enabled: meta.hdr_enabled,
                acm_enabled: meta.acm_enabled,
                adapter_id_low: meta.adapter_id.LowPart,
                adapter_id_high: meta.adapter_id.HighPart,
                source_id: meta.source_id,
                target_id: meta.target_id,
            });
        } else {
            monitors.push(MonitorInfo {
                id: gdi_name.clone(),
                device_path: String::new(),
                friendly_name: gdi_name.clone(),
                gdi_name,
                hmonitor: hmon.0 as isize,
                rect: RectI::from(mi.monitorInfo.rcMonitor),
                work_area: RectI::from(mi.monitorInfo.rcWork),
                dpi_scale,
                refresh_hz,
                is_primary,
                hdr_supported: false,
                hdr_enabled: false,
                acm_enabled: false,
                adapter_id_low: 0,
                adapter_id_high: 0,
                source_id: 0,
                target_id: 0,
            });
        }
    }

    // Sort deterministically: primary first, then left-to-right
    monitors.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then(a.rect.left.cmp(&b.rect.left))
            .then(a.rect.top.cmp(&b.rect.top))
    });

    monitors
}

pub fn set_monitor_hdr(mon: &MonitorInfo, enable: bool) -> Result<()> {
    if !mon.hdr_supported || mon.target_id == 0 {
        return Err(anyhow!("Monitor '{}' does not support HDR", mon.friendly_name));
    }
    let adapter_id = LUID {
        LowPart: mon.adapter_id_low,
        HighPart: mon.adapter_id_high,
    };
    unsafe {
        let mut set_hdr: DisplayConfigSetHdrState = std::mem::zeroed();
        set_hdr.header.r#type = windows::Win32::Devices::Display::DISPLAYCONFIG_DEVICE_INFO_TYPE(
            DISPLAYCONFIG_DEVICE_INFO_SET_HDR_STATE,
        );
        set_hdr.header.size = size_of::<DisplayConfigSetHdrState>() as u32;
        set_hdr.header.adapterId = adapter_id;
        set_hdr.header.id = mon.target_id;
        set_hdr.enable_hdr = if enable { 1 } else { 0 };
        let status = DisplayConfigSetDeviceInfo(&set_hdr.header);
        if status == 0 {
            return Ok(());
        }

        let mut set_adv: DisplayConfigSetAdvancedColorState = std::mem::zeroed();
        set_adv.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
        set_adv.header.size = size_of::<DisplayConfigSetAdvancedColorState>() as u32;
        set_adv.header.adapterId = adapter_id;
        set_adv.header.id = mon.target_id;
        set_adv.enable_advanced_color = if enable { 1 } else { 0 };
        let status = DisplayConfigSetDeviceInfo(&set_adv.header);
        if status != 0 {
            return Err(anyhow!(
                "DisplayConfigSetDeviceInfo failed with status {}",
                status
            ));
        }
    }
    Ok(())
}

/// Helper to pick which monitor contains a given HMONITOR handle.
#[allow(dead_code)]
pub fn monitor_for_hmonitor<'a>(
    monitors: &'a [MonitorInfo],
    hmonitor: isize,
) -> Option<&'a MonitorInfo> {
    monitors.iter().find(|m| m.hmonitor == hmonitor)
}

/// Finds the monitor holding the largest intersection area (or center) of a window rect.
pub fn monitor_for_rect<'a>(monitors: &'a [MonitorInfo], rect: &RectI) -> Option<&'a MonitorInfo> {
    let (cx, cy) = rect.center();
    if let Some(m) = monitors.iter().find(|m| m.rect.contains_point(cx, cy)) {
        return Some(m);
    }
    monitors
        .iter()
        .max_by_key(|m| m.rect.intersection_area(rect))
        .filter(|m| m.rect.intersection_area(rect) > 0)
}

/// First-run initialization: protects primary monitor by default and caches known names.
pub fn apply_first_run_monitor_defaults(
    cfg: &mut crate::config::AppConfig,
    monitors: &[MonitorInfo],
) {
    if cfg.monitors.protected_ids.is_empty() {
        if let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
            cfg.monitors.protected_ids.push(primary.id.clone());
        }
    }
    for m in monitors {
        cfg.monitors
            .known_names
            .insert(m.id.clone(), m.friendly_name.clone());
    }
}

/// Re-queries HDR support/enabled flags for all connected monitors and returns `true` if any changed.
pub fn refresh_monitor_hdr_states(monitors: &mut [MonitorInfo]) -> bool {
    let mut changed = false;
    for mon in monitors.iter_mut() {
        if mon.target_id == 0 {
            continue;
        }
        let luid = LUID {
            LowPart: mon.adapter_id_low,
            HighPart: mon.adapter_id_high,
        };
        let (hdr_supported, hdr_enabled, acm_enabled) = unsafe { query_target_hdr(luid, mon.target_id) };
        if mon.hdr_supported != hdr_supported
            || mon.hdr_enabled != hdr_enabled
            || mon.acm_enabled != acm_enabled
        {
            mon.hdr_supported = hdr_supported;
            mon.hdr_enabled = hdr_enabled;
            mon.acm_enabled = acm_enabled;
            changed = true;
        }
    }
    changed
}

#[allow(dead_code)]
fn _unused_void_ptr(_: *mut c_void) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_v2_distinguishes_sdr_acm_wcg_and_hdr() {
        assert_eq!(parse_advanced_color_info_2(0x51, 0), (true, false, false));
        assert_eq!(parse_advanced_color_info_2(0xD7, 1), (true, false, true));
        assert_eq!(parse_advanced_color_info_2(0xC3, 1), (false, false, true));
        assert_eq!(parse_advanced_color_info_2(0xF3, 2), (true, true, true));
        assert_eq!(parse_advanced_color_info_2(0x71, 0), (true, false, false));
    }

    #[test]
    fn parse_legacy_filters_wide_color_enforced_and_force_disabled() {
        assert_eq!(parse_advanced_color_info_legacy(0x1), (true, false, false));
        assert_eq!(parse_advanced_color_info_legacy(0x7), (true, false, true));
        assert_eq!(parse_advanced_color_info_legacy(0x3), (true, true, false));
        assert_eq!(parse_advanced_color_info_legacy(0xB), (false, false, false));
    }
}
