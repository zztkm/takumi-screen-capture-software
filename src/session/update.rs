//! User-initiated release checks. The application never downloads or launches setup.
mod http;

use super::SETTINGS_KEY;
use serde::Deserialize;
use windows::{
    core::{w, Error, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        System::Registry::*,
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};

const CHANNEL_VALUE: PCWSTR = w!("UpdateChannel");
const REPOSITORY: &str = "zztkm/takumi-screen-capture-software";
const INSTALLER: &str = "TSCS-Setup-x64.exe";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const PAGE_SIZE: usize = 30;
const MAX_PAGES: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Channel {
    #[default]
    Stable = 0,
    Development = 1,
}

impl Channel {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Stable => "正式版のみ",
            Self::Development => "開発版も含む",
        }
    }

    pub(super) fn load() -> Result<Self> {
        Self::load_from(SETTINGS_KEY)
    }

    fn load_from(subkey: PCWSTR) -> Result<Self> {
        let mut value = 0u32;
        let mut size = size_of_val(&value) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                subkey,
                CHANNEL_VALUE,
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
        };
        if matches!(status, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(Self::default());
        }
        status.ok()?;
        match (size as usize, value) {
            (4, 0) => Ok(Self::Stable),
            (4, 1) => Ok(Self::Development),
            _ => Err(Error::new(
                E_INVALIDARG,
                "更新チャネルの設定値が正しくありません。",
            )),
        }
    }

    pub(super) fn save(self) -> Result<()> {
        self.save_to(SETTINGS_KEY)
    }

    fn save_to(self, subkey: PCWSTR) -> Result<()> {
        let value = self as u32;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                subkey,
                CHANNEL_VALUE,
                REG_DWORD.0,
                Some((&raw const value).cast()),
                size_of_val(&value) as u32,
            )
            .ok()
        }
    }
}

// Matches scripts/get-release-version.ps1. A numeric suffix sorts by digit count
// first, then digits, so -dev.10 beats -dev.2 without limiting the suffix to u64.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version<'a> {
    base: (u16, u16, u16),
    stage: Stage<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage<'a> {
    Dev,
    DevBuild(usize, &'a str),
    Stable,
}

fn canonical_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'))
}

impl<'a> Version<'a> {
    fn parse(tag: &'a str) -> Option<Self> {
        let (base, suffix) = tag.split_once('-').unwrap_or((tag, ""));
        let stage = match suffix {
            "" if tag == base => Stage::Stable,
            "dev" => Stage::Dev,
            numbered => {
                let n = numbered.strip_prefix("dev.")?;
                if n == "0" || !canonical_digits(n) {
                    return None;
                }
                Stage::DevBuild(n.len(), n)
            }
        };
        let mut parts = base.split('.');
        let year = parts.next()?;
        let month = parts.next()?;
        let micro = parts.next()?;
        if parts.next().is_some()
            || year.len() != 4
            || ![year, month, micro].into_iter().all(canonical_digits)
        {
            return None;
        }
        let (year, month, micro) = (year.parse().ok()?, month.parse().ok()?, micro.parse().ok()?);
        if year < 1000 || !(1..=12).contains(&month) {
            return None;
        }
        Some(Self {
            base: (year, month, micro),
            stage,
        })
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
}

impl Release {
    fn eligible(&self, channel: Channel) -> Option<Version<'_>> {
        let version = Version::parse(&self.tag_name)?;
        if self.draft
            || self.prerelease != (version.stage != Stage::Stable)
            || (self.prerelease && channel == Channel::Stable)
            || !self
                .assets
                .iter()
                .any(|a| a.name == INSTALLER && a.state == "uploaded")
        {
            return None;
        }
        Some(version)
    }
}

pub(super) fn check(channel: Channel) -> Result<Option<String>> {
    let client = http::Client::new()?;
    check_with(channel, CURRENT, |page| {
        client.get(&format!(
            "/repos/{REPOSITORY}/releases?per_page={PAGE_SIZE}&page={page}"
        ))
    })
}

fn check_with(
    channel: Channel,
    current: &str,
    mut fetch: impl FnMut(usize) -> Result<Vec<u8>>,
) -> Result<Option<String>> {
    let current = Version::parse(current)
        .ok_or_else(|| Error::new(E_FAIL, "現在のバージョンの形式が正しくありません。"))?;
    let mut best: Option<String> = None;
    for page in 1..=MAX_PAGES {
        let releases: Vec<Release> = serde_json::from_slice(&fetch(page)?).map_err(|e| {
            Error::new(
                E_FAIL,
                format!("GitHub の応答を読み取れませんでした。\n{e}"),
            )
        })?;
        let last = releases.len() < PAGE_SIZE;
        for release in releases {
            if let Some(candidate) = release.eligible(channel) {
                let best_version = best.as_deref().and_then(Version::parse).unwrap_or(current);
                if candidate > best_version {
                    best = Some(release.tag_name);
                }
            }
        }
        if last {
            return Ok(best);
        }
    }
    Err(Error::new(
        E_FAIL,
        "GitHub のリリース一覧を最後まで確認できませんでした。",
    ))
}

pub(super) unsafe fn show_result(h: HWND, channel: Channel, tag: Option<&str>) -> Result<()> {
    let summary = format!(
        "現在のバージョン: {CURRENT}\n更新チャネル: {}",
        channel.label()
    );
    let Some(tag) = tag else {
        let _ = MessageBoxW(
            Some(h),
            &HSTRING::from(format!(
                "選択中のチャネルに、現在より新しいバージョンはありません。\n\n{summary}"
            )),
            w!("TSCS — 更新の確認"),
            MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND,
        );
        return Ok(());
    };
    let choice = MessageBoxW(Some(h), &HSTRING::from(format!(
        "新しいバージョン {tag} が見つかりました。\n\n{summary}\n\nGitHub のリリースページを開きますか？"
    )), w!("TSCS — 更新の確認"), MB_YESNO | MB_DEFBUTTON2 | MB_ICONINFORMATION | MB_SETFOREGROUND);
    if choice == IDYES {
        // The tag was validated by Version::parse. Never use a URL from the API response.
        let url = HSTRING::from(format!(
            "https://github.com/{REPOSITORY}/releases/tag/{tag}"
        ));
        let opened = ShellExecuteW(Some(h), w!("open"), &url, None, None, SW_SHOWNORMAL);
        if opened.0 as isize <= 32 {
            return Err(Error::new(
                E_FAIL,
                "ブラウザーでリリースページを開けませんでした。",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
