use crate::features::pixel_refresh::{ensure_aumid_registered, AUMID};
use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::ffi::c_void;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUILD_DATE: &str = env!("OLED_VEIL_BUILD_DATE");
pub const RELEASES_PAGE_URL: &str = "https://github.com/carvalhopatrick/oled-veil/releases";
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_RELEASES_PATH: &str = "/repos/carvalhopatrick/oled-veil/releases?per_page=10";
const MAX_RESPONSE_BYTES: usize = 1024 * 1024; // 1 MB safety cap

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateCheckState {
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UpdateStatus {
    pub state: UpdateCheckState,
    pub current_version: String,
    pub build_date: String,
    pub latest_version: Option<String>,
    pub latest_tag: Option<String>,
    pub latest_published_at: Option<String>,
    pub latest_url: Option<String>,
    pub is_prerelease: bool,
    pub error: Option<String>,
}

impl UpdateStatus {
    pub fn initial() -> Self {
        Self {
            state: UpdateCheckState::Idle,
            current_version: CURRENT_VERSION.to_string(),
            build_date: BUILD_DATE.to_string(),
            latest_version: None,
            latest_tag: None,
            latest_published_at: None,
            latest_url: None,
            is_prerelease: false,
            error: None,
        }
    }

    pub fn checking(&self) -> Self {
        let mut next = self.clone();
        next.state = UpdateCheckState::Checking;
        next.error = None;
        next
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub html_url: String,
    #[serde(default)]
    pub published_at: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreIdent {
    Numeric(u64),
    Alpha(String),
}

impl Ord for PreIdent {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (PreIdent::Numeric(a), PreIdent::Numeric(b)) => a.cmp(b),
            (PreIdent::Numeric(_), PreIdent::Alpha(_)) => Ordering::Less,
            (PreIdent::Alpha(_), PreIdent::Numeric(_)) => Ordering::Greater,
            (PreIdent::Alpha(a), PreIdent::Alpha(b)) => a.cmp(b),
        }
    }
}

impl PartialOrd for PreIdent {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemVer {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pre: Vec<PreIdent>,
}

impl SemVer {
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        let without_v = trimmed
            .strip_prefix('v')
            .or_else(|| trimmed.strip_prefix('V'))
            .unwrap_or(trimmed);
        // Strip +build metadata per SemVer 2.0.0
        let without_build = without_v.split('+').next()?;
        let (core, pre_str) = match without_build.split_once('-') {
            Some((c, p)) => (c, Some(p)),
            None => (without_build, None),
        };
        let mut parts = core.split('.');
        let major: u64 = parts.next()?.parse().ok()?;
        let minor: u64 = parts.next()?.parse().ok()?;
        let patch: u64 = match parts.next() {
            Some(p) => p.parse().ok()?,
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        let pre = match pre_str {
            Some(p) if !p.is_empty() => p
                .split('.')
                .map(|ident| {
                    if !ident.is_empty() && ident.bytes().all(|b| b.is_ascii_digit()) {
                        ident
                            .parse::<u64>()
                            .map(PreIdent::Numeric)
                            .unwrap_or_else(|_| PreIdent::Alpha(ident.to_string()))
                    } else {
                        PreIdent::Alpha(ident.to_string())
                    }
                })
                .collect(),
            _ => Vec::new(),
        };
        Some(Self {
            major,
            minor,
            patch,
            pre,
        })
    }

    pub fn normalized(&self) -> String {
        let base = format!("{}.{}.{}", self.major, self.minor, self.patch);
        if self.pre.is_empty() {
            base
        } else {
            let pre: Vec<String> = self
                .pre
                .iter()
                .map(|id| match id {
                    PreIdent::Numeric(n) => n.to_string(),
                    PreIdent::Alpha(s) => s.clone(),
                })
                .collect();
            format!("{base}-{}", pre.join("."))
        }
    }
}

impl Ord for SemVer {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater, // 1.0.0 > 1.0.0-rc.1
                (false, true) => Ordering::Less,    // 1.0.0-rc.1 < 1.0.0
                (false, false) => self.pre.cmp(&other.pre),
            })
    }
}

impl PartialOrd for SemVer {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Evaluates a list of GitHub releases (including pre-releases, excluding drafts)
/// against `current_version` and produces an `UpdateStatus`.
pub fn evaluate_releases(
    releases: &[GitHubRelease],
    current_version: &str,
    build_date: &str,
) -> UpdateStatus {
    let mut base = UpdateStatus {
        state: UpdateCheckState::UpToDate,
        current_version: current_version.to_string(),
        build_date: build_date.to_string(),
        latest_version: None,
        latest_tag: None,
        latest_published_at: None,
        latest_url: None,
        is_prerelease: false,
        error: None,
    };

    let Some(cur_ver) = SemVer::parse(current_version) else {
        base.state = UpdateCheckState::Error;
        base.error = Some(format!("Invalid local version: {current_version}"));
        return base;
    };

    let best = releases
        .iter()
        .filter(|r| !r.draft)
        .filter_map(|r| SemVer::parse(&r.tag_name).map(|v| (v, r)))
        .max_by(|(va, _), (vb, _)| va.cmp(vb));

    let Some((best_ver, best_rel)) = best else {
        return base;
    };

    let url = if best_rel.html_url.starts_with("https://") {
        best_rel.html_url.clone()
    } else {
        RELEASES_PAGE_URL.to_string()
    };

    base.latest_version = Some(best_ver.normalized());
    base.latest_tag = Some(best_rel.tag_name.clone());
    base.latest_published_at = best_rel.published_at.clone();
    base.latest_url = Some(url);
    base.is_prerelease = best_rel.prerelease || !best_ver.pre.is_empty();

    if best_ver > cur_ver {
        base.state = UpdateCheckState::UpdateAvailable;
    } else {
        base.state = UpdateCheckState::UpToDate;
    }
    base
}

/// Performs a live HTTPS check against GitHub Releases using Windows WinHTTP.
pub fn check_for_updates_now() -> UpdateStatus {
    match fetch_github_releases_json() {
        Ok(json_body) => match serde_json::from_str::<Vec<GitHubRelease>>(&json_body) {
            Ok(releases) => evaluate_releases(&releases, CURRENT_VERSION, BUILD_DATE),
            Err(e) => {
                let mut st = UpdateStatus::initial();
                st.state = UpdateCheckState::Error;
                st.error = Some(format!("Failed to parse GitHub response: {e}"));
                st
            }
        },
        Err(e) => {
            let mut st = UpdateStatus::initial();
            st.state = UpdateCheckState::Error;
            st.error = Some(e.to_string());
            st
        }
    }
}

struct WinHttpHandle(*mut c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn fetch_github_releases_json() -> Result<String> {
    let user_agent = HSTRING::from(format!("OLED-Veil/{CURRENT_VERSION}"));
    let host = HSTRING::from(GITHUB_API_HOST);
    let path = HSTRING::from(GITHUB_RELEASES_PATH);

    unsafe {
        let mut h_session = WinHttpOpen(
            &user_agent,
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            h_session = WinHttpOpen(
                &user_agent,
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            );
        }
        if h_session.is_null() {
            bail!("Failed to initialize Windows HTTP session");
        }
        let session = WinHttpHandle(h_session);

        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 10_000);

        let h_connect = WinHttpConnect(session.0, &host, INTERNET_DEFAULT_HTTPS_PORT, 0);
        if h_connect.is_null() {
            bail!("Could not connect to GitHub");
        }
        let connect = WinHttpHandle(h_connect);

        let h_request = WinHttpOpenRequest(
            connect.0,
            w!("GET"),
            &path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if h_request.is_null() {
            bail!("Failed to create HTTPS request");
        }
        let request = WinHttpHandle(h_request);

        let headers_utf16: Vec<u16> =
            "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28\r\n"
                .encode_utf16()
                .collect();

        WinHttpSendRequest(request.0, Some(&headers_utf16), None, 0, 0, 0)
            .context("Could not reach GitHub (check your internet connection)")?;

        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .context("No response from GitHub")?;

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut c_void),
            &mut status_size,
            std::ptr::null_mut(),
        )
        .context("Failed to read HTTP status code")?;

        match status_code {
            200 => {}
            403 | 429 => bail!("GitHub API rate limit reached — try again later"),
            404 => return Ok("[]".to_string()),
            code => bail!("GitHub returned HTTP {code}"),
        }

        let mut body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .context("Failed while reading GitHub response")?;
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(MAX_RESPONSE_BYTES.saturating_sub(body.len()));
            if to_read == 0 {
                return Err(anyhow!("GitHub response exceeded size limit"));
            }
            let mut chunk = vec![0u8; to_read];
            let mut read: u32 = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr() as *mut c_void,
                to_read as u32,
                &mut read,
            )
            .context("Failed reading response body")?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }

        String::from_utf8(body).context("GitHub returned non-UTF-8 response")
    }
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Sends a clickable Windows toast notification that opens the GitHub release URL in the browser.
pub fn send_update_toast(tag: &str, release_url: &str) {
    ensure_aumid_registered();
    let escaped_tag = xml_escape(tag);
    let escaped_url = xml_escape(release_url);
    let xml_str = format!(
        r#"<toast activationType="protocol" launch="{escaped_url}">
  <visual>
    <binding template="ToastGeneric">
      <text>OLED Veil Update Available</text>
      <text>Version {escaped_tag} is out. Click to view on GitHub.</text>
    </binding>
  </visual>
  <audio silent="true"/>
</toast>"#
    );
    let Ok(doc) = XmlDocument::new() else {
        return;
    };
    if doc.LoadXml(&HSTRING::from(xml_str)).is_err() {
        return;
    }
    let Ok(toast) = ToastNotification::CreateToastNotification(&doc) else {
        return;
    };
    if let Ok(notifier) =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))
    {
        let _ = notifier.Show(&toast);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_ordering_handles_prereleases_and_v_prefix() {
        let v100 = SemVer::parse("1.0.0").unwrap();
        let v100_tag = SemVer::parse("v1.0.0").unwrap();
        let v101_alpha = SemVer::parse("v1.0.1-alpha.1").unwrap();
        let v101_beta = SemVer::parse("v1.0.1-beta.2").unwrap();
        let v101_beta10 = SemVer::parse("v1.0.1-beta.10").unwrap();
        let v101 = SemVer::parse("v1.0.1").unwrap();
        let v110 = SemVer::parse("v1.1.0+build.42").unwrap();

        assert_eq!(v100, v100_tag);
        assert!(v100 < v101_alpha);
        assert!(v101_alpha < v101_beta);
        assert!(v101_beta < v101_beta10);
        assert!(v101_beta10 < v101);
        assert!(v101 < v110);
    }

    #[test]
    fn evaluate_releases_picks_highest_non_draft_including_prereleases() {
        let releases = vec![
            GitHubRelease {
                tag_name: "v2.0.0".to_string(),
                html_url: "https://github.com/carvalhopatrick/oled-veil/releases/tag/v2.0.0"
                    .to_string(),
                published_at: Some("2026-12-20T00:00:00Z".to_string()),
                draft: true,
                prerelease: false,
            },
            GitHubRelease {
                tag_name: "v1.0.0".to_string(),
                html_url: "https://github.com/carvalhopatrick/oled-veil/releases/tag/v1.0.0"
                    .to_string(),
                published_at: Some("2026-12-14T00:00:00Z".to_string()),
                draft: false,
                prerelease: false,
            },
            GitHubRelease {
                tag_name: "v1.1.0-beta.1".to_string(),
                html_url:
                    "https://github.com/carvalhopatrick/oled-veil/releases/tag/v1.1.0-beta.1"
                        .to_string(),
                published_at: Some("2026-12-18T00:00:00Z".to_string()),
                draft: false,
                prerelease: true,
            },
        ];

        let st = evaluate_releases(&releases, "1.0.0", "2026-12-14");
        assert_eq!(st.state, UpdateCheckState::UpdateAvailable);
        assert_eq!(st.latest_tag.as_deref(), Some("v1.1.0-beta.1"));
        assert!(st.is_prerelease);

        let st_up = evaluate_releases(&releases, "1.1.0", "2026-12-19");
        assert_eq!(st_up.state, UpdateCheckState::UpToDate);
    }

    #[test]
    fn evaluate_releases_empty_is_up_to_date() {
        let st = evaluate_releases(&[], "1.0.0", "2026-12-14");
        assert_eq!(st.state, UpdateCheckState::UpToDate);
        assert!(st.latest_tag.is_none());
    }

    #[test]
    fn xml_escape_sanitizes_special_chars() {
        assert_eq!(
            xml_escape("v1.0.1 & <tag> \"x\""),
            "v1.0.1 &amp; &lt;tag&gt; &quot;x&quot;"
        );
    }
}
