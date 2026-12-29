use crate::config::{
    AppConfig, DirtyPresetIccEntry, ImageAdjustmentProfile, ImageProfileMode, MonitorIccBackup,
    MonitorImageSettings,
};
use crate::features::icc::curve::{sample_lut, CurveParams};
use crate::features::icc::icc_file::{
    build_icc_profile, extract_metadata_from_icc, DisplayColorimetry, IccTagKind,
};
use crate::monitors::MonitorInfo;
use anyhow::{anyhow, Result};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::core::{w, Interface, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, HLOCAL, LUID,
};
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
use windows::Win32::Graphics::Gdi::{CreateDCW, DeleteDC};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY,
    REG_VALUE_TYPE,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::ColorSystem::{
    ColorProfileAddDisplayAssociation, ColorProfileGetDisplayDefault,
    ColorProfileGetDisplayUserScope, ColorProfileRemoveDisplayAssociation,
    ColorProfileSetDisplayDefaultAssociation, GetColorDirectoryW, InstallColorProfileW,
    SetDeviceGammaRamp, UninstallColorProfileW, CPST_EXTENDED_DISPLAY_COLOR_MODE,
    CPST_NONE, CPST_STANDARD_DISPLAY_COLOR_MODE, CPT_ICC, WCS_PROFILE_MANAGEMENT_SCOPE,
    WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER, WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

static ICC_OP_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn op_lock() -> &'static Mutex<()> {
    ICC_OP_LOCK.get_or_init(|| Mutex::new(()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorColorInfo {
    pub monitor_id: String,
    pub current_sdr_profile: Option<String>,
    pub current_hdr_profile: Option<String>,
    pub detected_min_nits: f32,
    pub detected_max_nits: f32,
    pub oled_veil_sdr_active: bool,
    pub oled_veil_hdr_active: bool,
    pub has_sdr_backup: bool,
    pub has_hdr_backup: bool,
    pub previous_sdr_profile: Option<String>,
    pub previous_hdr_profile: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum IccElevationJob {
    Apply {
        temp_icm_path: PathBuf,
        install_filename: String,
        old_filename: Option<String>,
        adapter_low: u32,
        adapter_high: i32,
        source_id: u32,
        is_hdr: bool,
    },
    Restore {
        old_filename: Option<String>,
        restore_filename: Option<String>,
        adapter_low: u32,
        adapter_high: i32,
        source_id: u32,
        is_hdr: bool,
    },
    BatchInstall {
        temp_icm_paths: Vec<PathBuf>,
    },
}

fn utf16_ptr_to_string(ptr: PWSTR) -> Option<String> {
    if ptr.0.is_null() {
        return None;
    }
    unsafe {
        let mut len = 0usize;
        while *ptr.0.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, len))
            .trim()
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

pub fn color_directory() -> PathBuf {
    unsafe {
        let mut size = 0u32;
        let _ = GetColorDirectoryW(PCWSTR::null(), PWSTR::null(), &mut size);
        if size > 0 {
            let mut buf = vec![0u16; (size as usize / 2) + 2];
            if GetColorDirectoryW(PCWSTR::null(), PWSTR(buf.as_mut_ptr()), &mut size).as_bool() {
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
                if !s.is_empty() {
                    return PathBuf::from(s);
                }
            }
        }
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
    PathBuf::from(windir).join("System32\\spool\\drivers\\color")
}

fn query_user_scope(adapter_luid: LUID, source_id: u32) -> WCS_PROFILE_MANAGEMENT_SCOPE {
    unsafe {
        ColorProfileGetDisplayUserScope(adapter_luid, source_id)
            .unwrap_or(WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER)
    }
}

fn get_display_default_profile(
    adapter_luid: LUID,
    source_id: u32,
    is_hdr: bool,
) -> Option<String> {
    if adapter_luid.LowPart == 0 && adapter_luid.HighPart == 0 {
        return None;
    }
    let subtypes: &[windows::Win32::UI::ColorSystem::COLORPROFILESUBTYPE] = if is_hdr {
        &[CPST_EXTENDED_DISPLAY_COLOR_MODE]
    } else {
        &[CPST_STANDARD_DISPLAY_COLOR_MODE, CPST_NONE]
    };
    let preferred_scope = query_user_scope(adapter_luid, source_id);
    let scopes = if preferred_scope == WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER {
        [
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
            WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE,
        ]
    } else {
        [
            WCS_PROFILE_MANAGEMENT_SCOPE_SYSTEM_WIDE,
            WCS_PROFILE_MANAGEMENT_SCOPE_CURRENT_USER,
        ]
    };

    for scope in scopes {
        for &subtype in subtypes {
            unsafe {
                if let Ok(pwstr) =
                    ColorProfileGetDisplayDefault(scope, adapter_luid, source_id, CPT_ICC, subtype)
                {
                    let res = utf16_ptr_to_string(pwstr);
                    let _ = LocalFree(HLOCAL(pwstr.0 as _));
                    if res.is_some() {
                        return res;
                    }
                }
            }
        }
    }
    None
}

fn probe_dxgi_colorimetry(hmonitor: isize) -> Option<DisplayColorimetry> {
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut adapter_idx = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(adapter_idx) {
            adapter_idx += 1;
            let mut output_idx = 0u32;
            while let Ok(output) = adapter.EnumOutputs(output_idx) {
                output_idx += 1;
                if let Ok(output6) = output.cast::<IDXGIOutput6>() {
                    if let Ok(desc) = output6.GetDesc1() {
                        if desc.Monitor.0 as isize == hmonitor {
                            let mut col = DisplayColorimetry::hdr_default();
                            let candidate = DisplayColorimetry {
                                red_xy: [desc.RedPrimary[0] as f64, desc.RedPrimary[1] as f64],
                                green_xy: [
                                    desc.GreenPrimary[0] as f64,
                                    desc.GreenPrimary[1] as f64,
                                ],
                                blue_xy: [desc.BluePrimary[0] as f64, desc.BluePrimary[1] as f64],
                                white_xy: [desc.WhitePoint[0] as f64, desc.WhitePoint[1] as f64],
                                min_nits: if desc.MinLuminance.is_finite()
                                    && desc.MinLuminance >= 0.0
                                {
                                    (desc.MinLuminance as f64).clamp(0.0, 10.0)
                                } else {
                                    0.0005
                                },
                                max_nits: if desc.MaxLuminance.is_finite()
                                    && desc.MaxLuminance > 100.0
                                {
                                    (desc.MaxLuminance as f64).clamp(50.0, 10000.0)
                                } else {
                                    return None;
                                },
                            };
                            if candidate.has_valid_primaries() {
                                col = candidate;
                            } else {
                                col.min_nits = candidate.min_nits;
                                col.max_nits = candidate.max_nits;
                            }
                            return Some(col);
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn edid_registry_subkey_from_device_path(device_path: &str) -> Option<String> {
    let trimmed = device_path.trim();
    let without_prefix = trimmed
        .strip_prefix("\\\\?\\")
        .or_else(|| trimmed.strip_prefix("\\\\.\\"))?;
    let without_guid = without_prefix
        .split("#{")
        .next()
        .unwrap_or(without_prefix)
        .trim_end_matches('#');
    if without_guid.is_empty() {
        return None;
    }
    let rel = without_guid.replace('#', "\\");
    Some(format!("SYSTEM\\CurrentControlSet\\Enum\\{rel}\\Device Parameters"))
}

pub fn parse_edid_hdr_colorimetry(edid: &[u8]) -> Option<DisplayColorimetry> {
    const EDID_HDR: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
    if edid.len() < 128 || edid[..8] != EDID_HDR {
        return None;
    }

    // 10-bit CIE chromaticity primaries from EDID base block bytes 25..34
    let rx = (((edid[27] as u16) << 2) | (((edid[25] >> 6) & 0x03) as u16)) as f64 / 1024.0;
    let ry = (((edid[28] as u16) << 2) | (((edid[25] >> 4) & 0x03) as u16)) as f64 / 1024.0;
    let gx = (((edid[29] as u16) << 2) | (((edid[25] >> 2) & 0x03) as u16)) as f64 / 1024.0;
    let gy = (((edid[30] as u16) << 2) | ((edid[25] & 0x03) as u16)) as f64 / 1024.0;
    let bx = (((edid[31] as u16) << 2) | (((edid[26] >> 6) & 0x03) as u16)) as f64 / 1024.0;
    let by = (((edid[32] as u16) << 2) | (((edid[26] >> 4) & 0x03) as u16)) as f64 / 1024.0;
    let wx = (((edid[33] as u16) << 2) | (((edid[26] >> 2) & 0x03) as u16)) as f64 / 1024.0;
    let wy = (((edid[34] as u16) << 2) | ((edid[26] & 0x03) as u16)) as f64 / 1024.0;

    let mut base = DisplayColorimetry::hdr_default();
    let primaries_candidate = DisplayColorimetry {
        red_xy: [rx, ry],
        green_xy: [gx, gy],
        blue_xy: [bx, by],
        white_xy: [wx, wy],
        ..base
    };
    if primaries_candidate.has_valid_primaries() {
        base = primaries_candidate;
    }

    // Walk CTA-861 extension blocks (0x02) for HDR Static Metadata Data Block (tag 7, ext tag 0x06)
    let mut off = 128usize;
    while off + 128 <= edid.len() {
        let block = &edid[off..off + 128];
        if block[0] == 0x02 {
            let d = block[2] as usize;
            if d > 4 && d <= 127 {
                let mut pos = 4usize;
                while pos < d {
                    let header = block[pos];
                    let tag = (header >> 5) & 0x07;
                    let len = (header & 0x1F) as usize;
                    if pos + 1 + len > d {
                        break;
                    }
                    if tag == 7 && len >= 4 && block[pos + 1] == 0x06 && block[pos + 4] > 0 {
                        let cv_max = block[pos + 4] as f64;
                        let max_nits = (50.0 * 2.0_f64.powf(cv_max / 32.0)).clamp(50.0, 10000.0);
                        let min_nits = if len >= 6 {
                            let cv_min = block[pos + 6] as f64;
                            (max_nits * (cv_min / 255.0).powi(2) / 100.0).clamp(0.0, 10.0)
                        } else {
                            0.0005
                        };
                        return Some(DisplayColorimetry {
                            min_nits,
                            max_nits,
                            ..base
                        });
                    }
                    pos += 1 + len;
                }
            }
        }
        off += 128;
    }

    None
}

fn probe_edid_colorimetry(device_path: &str) -> Option<DisplayColorimetry> {
    let subkey = edid_registry_subkey_from_device_path(device_path)?;
    let subkey_h = HSTRING::from(subkey);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, &subkey_h, 0, KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let mut data_type = REG_VALUE_TYPE::default();
        let mut size = 0u32;
        let query_ok = RegQueryValueExW(
            hkey,
            w!("EDID"),
            None,
            Some(&mut data_type),
            None,
            Some(&mut size),
        )
        .is_ok()
            && data_type == REG_BINARY
            && size >= 128
            && size <= 4096;

        let parsed = if query_ok {
            let mut buf = vec![0u8; size as usize];
            if RegQueryValueExW(
                hkey,
                w!("EDID"),
                None,
                Some(&mut data_type),
                Some(buf.as_mut_ptr()),
                Some(&mut size),
            )
            .is_ok()
            {
                buf.truncate(size as usize);
                parse_edid_hdr_colorimetry(&buf)
            } else {
                None
            }
        } else {
            None
        };
        let _ = RegCloseKey(hkey);
        parsed
    }
}

fn is_oled_veil_profile_name(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("oledveil_")
}

fn update_previous_profile_backup(slot: &mut Option<String>, current: Option<&str>) {
    match current {
        Some(cur) if is_oled_veil_profile_name(cur) => {}
        Some(cur) => *slot = Some(cur.to_string()),
        None => *slot = None,
    }
}

fn read_colorimetry_from_installed(dir: &Path, filename: &str) -> Option<DisplayColorimetry> {
    let path = dir.join(filename);
    let bytes = std::fs::read(path).ok()?;
    extract_metadata_from_icc(&bytes)
}

pub fn probe_monitor_color_info(
    mon: &MonitorInfo,
    backup: Option<&MonitorIccBackup>,
) -> (MonitorColorInfo, DisplayColorimetry) {
    let luid = LUID {
        LowPart: mon.adapter_id_low,
        HighPart: mon.adapter_id_high,
    };
    let current_sdr = get_display_default_profile(luid, mon.source_id, false);
    let current_hdr = get_display_default_profile(luid, mon.source_id, true);

    let col_dir = color_directory();
    let mut colorimetry = None;
    if let Some(ref hdr_name) = current_hdr {
        if !is_oled_veil_profile_name(hdr_name) {
            colorimetry = read_colorimetry_from_installed(&col_dir, hdr_name);
        }
    }
    if colorimetry.is_none() {
        if let Some(prev) = backup.and_then(|b| b.previous_hdr_profile.as_deref()) {
            colorimetry = read_colorimetry_from_installed(&col_dir, prev);
        }
    }
    if colorimetry.is_none() && mon.hdr_enabled {
        colorimetry = probe_dxgi_colorimetry(mon.hmonitor);
    }
    if colorimetry.is_none() {
        colorimetry = probe_edid_colorimetry(&mon.device_path);
    }
    let resolved_col = colorimetry.unwrap_or_else(DisplayColorimetry::hdr_default);

    let oled_veil_sdr_active = current_sdr
        .as_deref()
        .is_some_and(|n| {
            is_oled_veil_profile_name(n)
                || backup
                    .and_then(|b| b.installed_sdr_filename.as_deref())
                    .is_some_and(|inst| inst.eq_ignore_ascii_case(n))
        });

    let oled_veil_hdr_active = current_hdr
        .as_deref()
        .is_some_and(|n| {
            is_oled_veil_profile_name(n)
                || backup
                    .and_then(|b| b.installed_hdr_filename.as_deref())
                    .is_some_and(|inst| inst.eq_ignore_ascii_case(n))
        });

    let info = MonitorColorInfo {
        monitor_id: mon.id.clone(),
        current_sdr_profile: current_sdr,
        current_hdr_profile: current_hdr,
        detected_min_nits: resolved_col.min_nits as f32,
        detected_max_nits: resolved_col.max_nits as f32,
        oled_veil_sdr_active,
        oled_veil_hdr_active,
        has_sdr_backup: backup.and_then(|b| b.previous_sdr_profile.as_ref()).is_some(),
        has_hdr_backup: backup.and_then(|b| b.previous_hdr_profile.as_ref()).is_some(),
        previous_sdr_profile: backup.and_then(|b| b.previous_sdr_profile.clone()),
        previous_hdr_profile: backup.and_then(|b| b.previous_hdr_profile.clone()),
    };

    (info, resolved_col)
}

fn fnv1a_32_bytes(bytes: &[u8]) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for b in bytes {
        h ^= *b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn fnv1a_32(s: &str) -> u32 {
    fnv1a_32_bytes(s.as_bytes())
}

pub fn preset_cache_filename(monitor_id: &str, mode: ImageProfileMode, icm_bytes: &[u8]) -> String {
    let mon_hash = fnv1a_32(monitor_id);
    let bytes_hash = fnv1a_32_bytes(icm_bytes);
    let mode_str = if mode == ImageProfileMode::Hdr {
        "hdr"
    } else {
        "sdr"
    };
    format!("OledVeil_p_{mon_hash:08x}_{mode_str}_{bytes_hash:08x}.icm")
}

#[derive(Debug)]
enum JobExecError {
    AccessDenied,
    Other(anyhow::Error),
}

fn last_win32_is_access_denied() -> bool {
    unsafe { GetLastError() == ERROR_ACCESS_DENIED }
}

fn execute_install_or_uninstall_only(job: &IccElevationJob) -> std::result::Result<(), JobExecError> {
    unsafe {
        match job {
            IccElevationJob::Apply {
                temp_icm_path,
                old_filename,
                install_filename,
                ..
            } => {
                let path_h = HSTRING::from(temp_icm_path.to_string_lossy().as_ref());
                if !InstallColorProfileW(PCWSTR::null(), &path_h).as_bool() {
                    if last_win32_is_access_denied() {
                        return Err(JobExecError::AccessDenied);
                    }
                    let err = GetLastError();
                    return Err(JobExecError::Other(anyhow!(
                        "InstallColorProfileW failed (Win32 error {})",
                        err.0
                    )));
                }
                if let Some(old) = old_filename {
                    if !old.eq_ignore_ascii_case(install_filename) {
                        let old_h = HSTRING::from(old.as_str());
                        let _ = UninstallColorProfileW(PCWSTR::null(), &old_h, true);
                    }
                }
            }
            IccElevationJob::Restore { old_filename, .. } => {
                if let Some(old) = old_filename {
                    let old_h = HSTRING::from(old.as_str());
                    if !UninstallColorProfileW(PCWSTR::null(), &old_h, true).as_bool()
                        && last_win32_is_access_denied()
                    {
                        return Err(JobExecError::AccessDenied);
                    }
                }
            }
            IccElevationJob::BatchInstall { temp_icm_paths } => {
                for p in temp_icm_paths {
                    let path_h = HSTRING::from(p.to_string_lossy().as_ref());
                    if !InstallColorProfileW(PCWSTR::null(), &path_h).as_bool() {
                        if last_win32_is_access_denied() {
                            return Err(JobExecError::AccessDenied);
                        }
                        let err = GetLastError();
                        return Err(JobExecError::Other(anyhow!(
                            "InstallColorProfileW failed (Win32 error {})",
                            err.0
                        )));
                    }
                }
            }
        }
    }
    Ok(())
}

unsafe fn associate_profile_current_user(
    luid: LUID,
    source_id: u32,
    filename: &str,
    is_hdr: bool,
) -> Result<()> {
    let scope = query_user_scope(luid, source_id);
    let subtypes: &[windows::Win32::UI::ColorSystem::COLORPROFILESUBTYPE] = if is_hdr {
        &[CPST_EXTENDED_DISPLAY_COLOR_MODE]
    } else {
        &[CPST_STANDARD_DISPLAY_COLOR_MODE, CPST_NONE]
    };
    let name_h = HSTRING::from(filename);
    ColorProfileAddDisplayAssociation(scope, &name_h, luid, source_id, true, is_hdr)
        .map_err(|e| anyhow!("ColorProfileAddDisplayAssociation failed: {e}"))?;
    for &subtype in subtypes {
        if ColorProfileSetDisplayDefaultAssociation(
            scope, &name_h, CPT_ICC, subtype, luid, source_id,
        )
        .is_ok()
        {
            break;
        }
    }
    Ok(())
}

unsafe fn dissociate_profile_current_user(
    luid: LUID,
    source_id: u32,
    filename: &str,
    is_hdr: bool,
) {
    let scope = query_user_scope(luid, source_id);
    let name_h = HSTRING::from(filename);
    let _ = ColorProfileRemoveDisplayAssociation(scope, &name_h, luid, source_id, is_hdr);
}

fn apply_user_display_associations(job: &IccElevationJob) -> Result<()> {
    unsafe {
        match job {
            IccElevationJob::Apply {
                install_filename,
                old_filename,
                adapter_low,
                adapter_high,
                source_id,
                is_hdr,
                ..
            } => {
                let luid = LUID {
                    LowPart: *adapter_low,
                    HighPart: *adapter_high,
                };
                associate_profile_current_user(luid, *source_id, install_filename, *is_hdr)?;

                if let Some(old) = old_filename {
                    if !old.eq_ignore_ascii_case(install_filename) {
                        dissociate_profile_current_user(luid, *source_id, old, *is_hdr);
                    }
                }
            }
            IccElevationJob::Restore {
                old_filename,
                restore_filename,
                adapter_low,
                adapter_high,
                source_id,
                is_hdr,
            } => {
                let luid = LUID {
                    LowPart: *adapter_low,
                    HighPart: *adapter_high,
                };
                if let Some(old) = old_filename {
                    dissociate_profile_current_user(luid, *source_id, old, *is_hdr);
                }
                if let Some(prev) = restore_filename {
                    let prev_path = color_directory().join(prev);
                    if prev_path.exists() {
                        let _ = associate_profile_current_user(luid, *source_id, prev, *is_hdr);
                    }
                }
            }
            IccElevationJob::BatchInstall { .. } => {}
        }
    }
    Ok(())
}

fn run_with_elevation_fallback(job: &IccElevationJob) -> Result<()> {
    match execute_install_or_uninstall_only(job) {
        Ok(()) => {
            apply_user_display_associations(job)?;
            return Ok(());
        }
        Err(JobExecError::Other(e)) => return Err(e),
        Err(JobExecError::AccessDenied) => {}
    }

    // Elevated one-shot helper installs/uninstalls the .icm in System32\spool\drivers\color
    let id = uuid::Uuid::new_v4();
    let job_path = std::env::temp_dir().join(format!("oled-veil-icc-job-{id}.json"));
    let res_path = std::env::temp_dir().join(format!("oled-veil-icc-res-{id}.txt"));
    let json = serde_json::to_string(job)?;
    std::fs::write(&job_path, json)?;

    let exe = std::env::current_exe()?;
    let exe_h = HSTRING::from(exe.to_string_lossy().as_ref());
    let params = format!(
        "--apply-icc \"{}\" \"{}\"",
        job_path.to_string_lossy(),
        res_path.to_string_lossy()
    );
    let params_h = HSTRING::from(params);

    let launch_res: Result<()> = unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe_h.as_ptr()),
            lpParameters: PCWSTR(params_h.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut sei).is_err() {
            Err(anyhow!("Administrator permission (UAC) was cancelled or denied"))
        } else {
            if !sei.hProcess.is_invalid() {
                let _ = WaitForSingleObject(sei.hProcess, 60_000);
                let _ = CloseHandle(sei.hProcess);
            }
            Ok(())
        }
    };

    let helper_err = std::fs::read_to_string(&res_path).ok();
    let _ = std::fs::remove_file(&job_path);
    let _ = std::fs::remove_file(&res_path);

    launch_res?;
    if let Some(msg) = helper_err {
        let trimmed = msg.trim();
        if !trimmed.is_empty() && trimmed != "OK" {
            return Err(anyhow!("{trimmed}"));
        }
    } else {
        return Err(anyhow!("Elevated ICC helper did not complete"));
    }

    // Apply display association in the active desktop user session scope
    apply_user_display_associations(job)?;
    Ok(())
}

pub fn run_elevated_icc_cli(job_path: &str, result_path: &str) -> i32 {
    let outcome = (|| -> Result<()> {
        let raw = std::fs::read_to_string(job_path)?;
        let job: IccElevationJob = serde_json::from_str(&raw)?;
        match execute_install_or_uninstall_only(&job) {
            Ok(()) => Ok(()),
            Err(JobExecError::AccessDenied) => Err(anyhow!("Access denied even when elevated")),
            Err(JobExecError::Other(e)) => Err(e),
        }
    })();

    match outcome {
        Ok(()) => {
            let _ = std::fs::write(result_path, "OK");
            0
        }
        Err(e) => {
            let _ = std::fs::write(result_path, format!("{e}"));
            1
        }
    }
}

fn apply_sdr_gamma_ramp(gdi_name: &str, lut_256: Option<&[f64]>) {
    if gdi_name.is_empty() {
        return;
    }
    let mut ramp = [0u16; 768];
    for i in 0..256 {
        let val = match lut_256 {
            Some(lut) if i < lut.len() => (lut[i].clamp(0.0, 1.0) * 65535.0).round() as u16,
            _ => (i * 257) as u16,
        };
        ramp[i] = val;
        ramp[256 + i] = val;
        ramp[512 + i] = val;
    }
    unsafe {
        let dev_h = HSTRING::from(gdi_name);
        let hdc = CreateDCW(w!("DISPLAY"), &dev_h, PCWSTR::null(), None);
        if !hdc.is_invalid() {
            let _ = SetDeviceGammaRamp(hdc, ramp.as_ptr() as *const _);
            let _ = DeleteDC(hdc);
        }
    }
}

fn build_profile_bytes_with_colorimetry(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    mut colorimetry: DisplayColorimetry,
) -> Vec<u8> {
    let is_hdr = profile.mode == ImageProfileMode::Hdr;
    if is_hdr {
        if let Some(min_n) = profile.min_nits_override {
            colorimetry.min_nits = (min_n as f64).clamp(0.0, 10.0);
        }
        if let Some(max_n) = profile.max_nits_override {
            colorimetry.max_nits = (max_n as f64).clamp(50.0, 10000.0);
        }
        if colorimetry.max_nits < colorimetry.min_nits + 1.0 {
            colorimetry.max_nits = (colorimetry.min_nits + 1.0).clamp(50.0, 10000.0);
        }
    } else {
        colorimetry.min_nits = 0.0;
        colorimetry.max_nits = colorimetry.max_nits.max(80.0);
    }

    let use_mhc2 = is_hdr || mon.acm_enabled;
    let tag_kind = if use_mhc2 {
        IccTagKind::Mhc2Only
    } else {
        IccTagKind::VcgtOnly
    };
    if !is_hdr && !use_mhc2 {
        // Standard SDR (ACM off): match neutral sRGB primaries so color-managed apps don't shift saturation.
        colorimetry = DisplayColorimetry::sdr_default();
    }

    let curve_params = CurveParams {
        mode: profile.mode,
        hdr_s_curve: profile.hdr_s_curve,
        midtone_boost: profile.midtone_boost,
        shadow_lift: profile.shadow_lift,
    };
    let lut_1024 = sample_lut(&curve_params, 1024);
    let mode_tag = if is_hdr { "HDR" } else { "SDR" };
    let desc = format!("OLED Veil - {} ({})", profile.name, mode_tag);
    build_icc_profile(&desc, profile.mode, tag_kind, &lut_1024, &colorimetry)
}

pub fn generate_profile_bytes_for_monitor(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    backup: Option<&MonitorIccBackup>,
) -> Vec<u8> {
    let (_, colorimetry) = probe_monitor_color_info(mon, backup);
    build_profile_bytes_with_colorimetry(mon, profile, colorimetry)
}

pub fn apply_profile_to_monitor(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    backup: &mut MonitorIccBackup,
) -> Result<MonitorColorInfo> {
    let _guard = op_lock().lock();
    let is_hdr = profile.mode == ImageProfileMode::Hdr;

    let (probed, colorimetry) = probe_monitor_color_info(mon, Some(backup));

    // Record current non-OLED-Veil default profile before overwriting
    if is_hdr {
        update_previous_profile_backup(
            &mut backup.previous_hdr_profile,
            probed.current_hdr_profile.as_deref(),
        );
    } else {
        update_previous_profile_backup(
            &mut backup.previous_sdr_profile,
            probed.current_sdr_profile.as_deref(),
        );
    }

    let use_mhc2 = is_hdr || mon.acm_enabled;
    let curve_params = CurveParams {
        mode: profile.mode,
        hdr_s_curve: profile.hdr_s_curve,
        midtone_boost: profile.midtone_boost,
        shadow_lift: profile.shadow_lift,
    };
    let icm_bytes = build_profile_bytes_with_colorimetry(mon, profile, colorimetry);

    backup.generation_counter = backup.generation_counter.wrapping_add(1);
    let mon_hash = fnv1a_32(&mon.id);
    let mode_lower = if is_hdr { "hdr" } else { "sdr" };
    let install_filename = format!(
        "OledVeil_{mon_hash:08x}_{mode_lower}_{}.icm",
        backup.generation_counter
    );

    let temp_icm_path = std::env::temp_dir().join(&install_filename);
    std::fs::write(&temp_icm_path, &icm_bytes)?;

    let old_filename = if is_hdr {
        backup.installed_hdr_filename.clone()
    } else {
        backup.installed_sdr_filename.clone()
    };

    let job = IccElevationJob::Apply {
        temp_icm_path: temp_icm_path.clone(),
        install_filename: install_filename.clone(),
        old_filename,
        adapter_low: mon.adapter_id_low,
        adapter_high: mon.adapter_id_high,
        source_id: mon.source_id,
        is_hdr,
    };

    let res = run_with_elevation_fallback(&job);
    let _ = std::fs::remove_file(&temp_icm_path);
    res?;

    if is_hdr {
        backup.installed_hdr_filename = Some(install_filename);
    } else {
        backup.installed_sdr_filename = Some(install_filename);
        if !mon.hdr_enabled {
            if use_mhc2 {
                // ACM is active: Windows applies MHC2 in DWM. Reset legacy GDI ramp to identity
                // so the curve is never double-applied.
                apply_sdr_gamma_ramp(&mon.gdi_name, None);
            } else {
                // Legacy SDR (vcgt-only): apply directly to GDI gamma ramp for immediate effect.
                // Overwriting the GDI ramp is idempotent with Windows Calibration Loader.
                let lut_256 = sample_lut(&curve_params, 256);
                apply_sdr_gamma_ramp(&mon.gdi_name, Some(&lut_256));
            }
        }
    }

    let (updated_info, _) = probe_monitor_color_info(mon, Some(backup));
    Ok(updated_info)
}

pub fn restore_monitor_profile(
    mon: &MonitorInfo,
    mode: ImageProfileMode,
    backup: &mut MonitorIccBackup,
) -> Result<MonitorColorInfo> {
    let _guard = op_lock().lock();
    let is_hdr = mode == ImageProfileMode::Hdr;

    let (probed, _) = probe_monitor_color_info(mon, Some(backup));
    let mut old_filename = if is_hdr {
        backup.installed_hdr_filename.clone()
    } else {
        backup.installed_sdr_filename.clone()
    };

    // Also catch any active OledVeil_* profile even if state.toml lost track of it
    let current_active = if is_hdr {
        probed.current_hdr_profile
    } else {
        probed.current_sdr_profile
    };
    if old_filename.is_none() {
        if let Some(cur) = current_active {
            if is_oled_veil_profile_name(&cur) {
                old_filename = Some(cur);
            }
        }
    }

    let restore_filename = if is_hdr {
        backup.previous_hdr_profile.clone()
    } else {
        backup.previous_sdr_profile.clone()
    };

    let job = IccElevationJob::Restore {
        old_filename,
        restore_filename,
        adapter_low: mon.adapter_id_low,
        adapter_high: mon.adapter_id_high,
        source_id: mon.source_id,
        is_hdr,
    };

    run_with_elevation_fallback(&job)?;

    if is_hdr {
        backup.installed_hdr_filename = None;
    } else {
        backup.installed_sdr_filename = None;
        if !mon.hdr_enabled {
            apply_sdr_gamma_ramp(&mon.gdi_name, None);
        }
    }

    let (updated_info, _) = probe_monitor_color_info(mon, Some(backup));
    Ok(updated_info)
}

/// Pre-installs any missing cached preset `.icm` files into Windows' color directory in one batch
/// (so subsequent preset switches happen silently with zero UAC prompts).
pub fn prepare_preset_icc_profiles(
    cfg: &AppConfig,
    monitors: &[MonitorInfo],
    backups: &BTreeMap<String, MonitorIccBackup>,
) -> Result<usize> {
    let _guard = op_lock().lock();
    let col_dir = color_directory();
    let protected_set: HashSet<&str> = cfg
        .monitors
        .protected_ids
        .iter()
        .map(String::as_str)
        .collect();

    let mut queued_names = HashSet::new();
    let mut temp_paths: Vec<PathBuf> = Vec::new();

    for preset in &cfg.presets {
        if preset.sdr_image_profile_id.is_none() && preset.hdr_image_profile_id.is_none() {
            continue;
        }
        let target_mons: Vec<&MonitorInfo> = match preset.image_monitor_id.as_deref() {
            Some(id) => monitors.iter().filter(|m| m.id == id).collect(),
            None => monitors
                .iter()
                .filter(|m| protected_set.contains(m.id.as_str()))
                .collect(),
        };

        for mon in target_mons {
            for pid in [
                preset.sdr_image_profile_id.as_deref(),
                preset.hdr_image_profile_id.as_deref(),
            ]
            .into_iter()
            .flatten()
            {
                let Some(prof) = cfg
                    .image_adjustments
                    .profiles
                    .iter()
                    .find(|p| p.id == pid)
                else {
                    continue;
                };
                let icm_bytes =
                    generate_profile_bytes_for_monitor(mon, prof, backups.get(&mon.id));
                let filename = preset_cache_filename(&mon.id, prof.mode, &icm_bytes);
                if col_dir.join(&filename).exists() || !queued_names.insert(filename.clone()) {
                    continue;
                }
                let temp_path = std::env::temp_dir().join(&filename);
                std::fs::write(&temp_path, &icm_bytes)?;
                temp_paths.push(temp_path);
            }
        }
    }

    let count = temp_paths.len();
    if count == 0 {
        return Ok(0);
    }

    let res = run_with_elevation_fallback(&IccElevationJob::BatchInstall {
        temp_icm_paths: temp_paths.clone(),
    });
    for p in &temp_paths {
        let _ = std::fs::remove_file(p);
    }
    res?;
    Ok(count)
}

/// Applies a preset's ICC profile to `mon` (zero UAC if pre-installed) and returns a
/// `DirtyPresetIccEntry` for clean restoration on preset exit or crash recovery.
pub fn apply_preset_icc_profile(
    mon: &MonitorInfo,
    profile: &ImageAdjustmentProfile,
    backup: Option<&MonitorIccBackup>,
    existing_mon_cfg: Option<&MonitorImageSettings>,
) -> Result<DirtyPresetIccEntry> {
    let _guard = op_lock().lock();
    let is_hdr = profile.mode == ImageProfileMode::Hdr;
    let (probed, colorimetry) = probe_monitor_color_info(mon, backup);

    let (restore_windows_profile, restore_oled_veil_profile_id, restore_oled_veil_active) =
        if is_hdr {
            (
                probed.current_hdr_profile,
                existing_mon_cfg.and_then(|s| s.applied_hdr_profile_id.clone()),
                existing_mon_cfg.is_some_and(|s| s.applied_hdr_active),
            )
        } else {
            (
                probed.current_sdr_profile,
                existing_mon_cfg.and_then(|s| s.applied_sdr_profile_id.clone()),
                existing_mon_cfg.is_some_and(|s| s.applied_sdr_active),
            )
        };

    let icm_bytes = build_profile_bytes_with_colorimetry(mon, profile, colorimetry);
    let filename = preset_cache_filename(&mon.id, profile.mode, &icm_bytes);

    if !color_directory().join(&filename).exists() {
        let temp_path = std::env::temp_dir().join(&filename);
        std::fs::write(&temp_path, &icm_bytes)?;
        let res = run_with_elevation_fallback(&IccElevationJob::BatchInstall {
            temp_icm_paths: vec![temp_path.clone()],
        });
        let _ = std::fs::remove_file(&temp_path);
        res?;
    }

    let luid = LUID {
        LowPart: mon.adapter_id_low,
        HighPart: mon.adapter_id_high,
    };
    unsafe {
        associate_profile_current_user(luid, mon.source_id, &filename, is_hdr)?;
    }

    if !is_hdr && !mon.hdr_enabled {
        sync_preset_sdr_gamma_ramp(mon, profile);
    }

    Ok(DirtyPresetIccEntry {
        monitor_id: mon.id.clone(),
        mode: profile.mode,
        preset_installed_filename: filename,
        restore_windows_profile,
        restore_oled_veil_profile_id,
        restore_oled_veil_active,
    })
}

/// Silently reverts a preset-applied ICC profile (never deletes the cached `.icm` so zero UAC).
pub fn revert_preset_icc_entry(
    mon: &MonitorInfo,
    entry: &DirtyPresetIccEntry,
    restore_profile_if_sdr: Option<&ImageAdjustmentProfile>,
) {
    let _guard = op_lock().lock();
    let is_hdr = entry.mode == ImageProfileMode::Hdr;
    let luid = LUID {
        LowPart: mon.adapter_id_low,
        HighPart: mon.adapter_id_high,
    };

    unsafe {
        dissociate_profile_current_user(
            luid,
            mon.source_id,
            &entry.preset_installed_filename,
            is_hdr,
        );
        if let Some(ref prev) = entry.restore_windows_profile {
            if !prev.eq_ignore_ascii_case(&entry.preset_installed_filename)
                && color_directory().join(prev).exists()
            {
                let _ = associate_profile_current_user(luid, mon.source_id, prev, is_hdr);
            }
        }
    }

    if !is_hdr && !mon.hdr_enabled {
        if entry.restore_oled_veil_active && !mon.acm_enabled {
            if let Some(prof) = restore_profile_if_sdr {
                let curve_params = CurveParams {
                    mode: prof.mode,
                    hdr_s_curve: prof.hdr_s_curve,
                    midtone_boost: prof.midtone_boost,
                    shadow_lift: prof.shadow_lift,
                };
                let lut_256 = sample_lut(&curve_params, 256);
                apply_sdr_gamma_ramp(&mon.gdi_name, Some(&lut_256));
                return;
            }
        }
        apply_sdr_gamma_ramp(&mon.gdi_name, None);
    }
}

/// Syncs the SDR GDI gamma ramp for an active preset (e.g. when Windows HDR toggles OFF).
pub fn sync_preset_sdr_gamma_ramp(mon: &MonitorInfo, profile: &ImageAdjustmentProfile) {
    if profile.mode != ImageProfileMode::Sdr || mon.hdr_enabled {
        return;
    }
    if mon.acm_enabled {
        apply_sdr_gamma_ramp(&mon.gdi_name, None);
    } else {
        let curve_params = CurveParams {
            mode: profile.mode,
            hdr_s_curve: profile.hdr_s_curve,
            midtone_boost: profile.midtone_boost,
            shadow_lift: profile.shadow_lift,
        };
        let lut_256 = sample_lut(&curve_params, 256);
        apply_sdr_gamma_ramp(&mon.gdi_name, Some(&lut_256));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previous_profile_backup_updates_for_external_changes_and_preserves_on_oled_veil() {
        let mut slot: Option<String> = Some("OldMonitor.icm".to_string());

        // Switching between OledVeil profiles preserves the saved original
        update_previous_profile_backup(&mut slot, Some("OledVeil_1234abcd_sdr_1.icm"));
        assert_eq!(slot.as_deref(), Some("OldMonitor.icm"));

        // External change in Windows Color Management updates the backup
        update_previous_profile_backup(&mut slot, Some("Calibrated_D65.icm"));
        assert_eq!(slot.as_deref(), Some("Calibrated_D65.icm"));

        // User cleared custom profile in Windows -> backup clears to None
        update_previous_profile_backup(&mut slot, None);
        assert_eq!(slot, None);
    }

    #[test]
    fn preset_cache_filename_is_deterministic_and_distinct() {
        let a = preset_cache_filename("MON_1", ImageProfileMode::Sdr, b"icc-bytes-1");
        let a2 = preset_cache_filename("MON_1", ImageProfileMode::Sdr, b"icc-bytes-1");
        let b = preset_cache_filename("MON_1", ImageProfileMode::Hdr, b"icc-bytes-1");
        let c = preset_cache_filename("MON_2", ImageProfileMode::Sdr, b"icc-bytes-1");
        let d = preset_cache_filename("MON_1", ImageProfileMode::Sdr, b"icc-bytes-2");

        assert_eq!(a, a2);
        assert!(a.starts_with("OledVeil_p_"));
        assert!(a.ends_with(".icm"));
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
    }

    #[test]
    fn edid_registry_subkey_parses_monitor_device_path() {
        let path = r"\\?\DISPLAY#SAM7331#5&1234abcd&0&UID4352#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(
            edid_registry_subkey_from_device_path(path).as_deref(),
            Some(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\SAM7331\5&1234abcd&0&UID4352\Device Parameters")
        );
        assert_eq!(edid_registry_subkey_from_device_path(""), None);
    }

    #[test]
    fn parse_edid_hdr_colorimetry_decodes_cta861_luminance_and_primaries() {
        let mut edid = vec![0u8; 256];
        edid[..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        // sRGB primaries encoded in 10-bit (0.64, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290)
        // rx=655 (0x28F), ry=338 (0x152), gx=307 (0x133), gy=614 (0x266)
        // bx=154 (0x09A), by=61 (0x03D), wx=320 (0x140), wy=337 (0x151)
        edid[25] = (((0x28Fu16 & 0x03) << 6)
            | ((0x152u16 & 0x03) << 4)
            | ((0x133u16 & 0x03) << 2)
            | (0x266u16 & 0x03)) as u8;
        edid[26] = (((0x09Au16 & 0x03) << 6)
            | ((0x03Du16 & 0x03) << 4)
            | ((0x140u16 & 0x03) << 2)
            | (0x151u16 & 0x03)) as u8;
        edid[27] = (0x28F >> 2) as u8;
        edid[28] = (0x152 >> 2) as u8;
        edid[29] = (0x133 >> 2) as u8;
        edid[30] = (0x266 >> 2) as u8;
        edid[31] = (0x09A >> 2) as u8;
        edid[32] = (0x03D >> 2) as u8;
        edid[33] = (0x140 >> 2) as u8;
        edid[34] = (0x151 >> 2) as u8;

        // CTA-861 extension block at 128
        edid[128] = 0x02; // CTA-861 tag
        edid[129] = 0x03; // revision 3
        edid[130] = 11;   // DTD offset -> data blocks at bytes 4..11
        // Data block at offset 4: tag=7 (extended), len=6 => 0xE6
        edid[132] = (7 << 5) | 6;
        edid[133] = 0x06; // HDR Static Metadata Data Block
        edid[134] = 0x04; // EOTF: ST.2084
        edid[135] = 0x01; // Static Metadata Type 1
        edid[136] = 98;   // cv_max = 98 => 50 * 2^(98/32) ~= 417.7 nits
        edid[137] = 98;   // max_fall
        edid[138] = 0;    // cv_min = 0 => 0.0 nits

        let col = parse_edid_hdr_colorimetry(&edid).unwrap();
        assert!((col.max_nits - 417.7).abs() < 0.2);
        assert!((col.min_nits - 0.0).abs() < 1e-6);
        assert!((col.red_xy[0] - 0.64).abs() < 0.002);
        assert!((col.green_xy[1] - 0.60).abs() < 0.002);
    }
}
