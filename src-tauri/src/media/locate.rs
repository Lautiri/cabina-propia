//! Finding the ffmpeg executable and describing what was found.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FfmpegSource {
    Setting,
    Bundled,
    Path,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub path: PathBuf,
    pub source: FfmpegSource,
}

pub fn exe_name(windows: bool) -> &'static str {
    if windows { "ffmpeg.exe" } else { "ffmpeg" }
}

/// Candidates in priority order: the operator's setting, a sidecar next to the app executable
/// (`ffmpeg` or `binaries/ffmpeg`), then every `PATH` entry.
pub fn candidates(setting: Option<&str>, exe_dir: Option<&Path>, path_env: Option<&OsStr>, windows: bool) -> Vec<Located> {
    let mut out = Vec::new();
    if let Some(s) = setting.map(str::trim).filter(|s| !s.is_empty()) {
        out.push(Located { path: PathBuf::from(s), source: FfmpegSource::Setting });
    }
    let name = exe_name(windows);
    if let Some(dir) = exe_dir {
        out.push(Located { path: dir.join(name), source: FfmpegSource::Bundled });
        out.push(Located { path: dir.join("binaries").join(name), source: FfmpegSource::Bundled });
    }
    if let Some(p) = path_env {
        for dir in std::env::split_paths(p).filter(|d| !d.as_os_str().is_empty()) {
            out.push(Located { path: dir.join(name), source: FfmpegSource::Path });
        }
    }
    out
}

/// First candidate that exists. An explicit setting that does not exist is not silently replaced
/// by another binary: the operator asked for that one, so it is reported as missing.
pub fn locate(cands: &[Located], exists: impl Fn(&Path) -> bool) -> Option<Located> {
    match cands.first() {
        Some(first) if first.source == FfmpegSource::Setting => exists(&first.path).then(|| first.clone()),
        _ => cands.iter().find(|c| exists(&c.path)).cloned(),
    }
}

pub fn locate_system(setting: Option<&str>) -> Option<Located> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let path_env = std::env::var_os("PATH");
    let cands = candidates(setting, exe_dir.as_deref(), path_env.as_deref(), cfg!(windows));
    locate(&cands, |p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(parts: &[&str]) -> std::ffi::OsString {
        std::env::join_paths(parts).unwrap()
    }

    #[test]
    fn candidates_are_ordered_setting_then_bundled_then_path() {
        let p = env(&["bin1", "bin2"]);
        let c = candidates(Some("D:/tools/ffmpeg.exe"), Some(Path::new("app")), Some(&p), true);
        let got: Vec<_> = c.iter().map(|l| (l.source, l.path.clone())).collect();
        assert_eq!(
            got,
            vec![
                (FfmpegSource::Setting, PathBuf::from("D:/tools/ffmpeg.exe")),
                (FfmpegSource::Bundled, Path::new("app").join("ffmpeg.exe")),
                (FfmpegSource::Bundled, Path::new("app").join("binaries").join("ffmpeg.exe")),
                (FfmpegSource::Path, Path::new("bin1").join("ffmpeg.exe")),
                (FfmpegSource::Path, Path::new("bin2").join("ffmpeg.exe")),
            ]
        );
    }

    #[test]
    fn blank_setting_and_empty_path_entries_are_ignored() {
        let p = env(&["bin1"]);
        let c = candidates(Some("  "), None, Some(&p), false);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].path, Path::new("bin1").join("ffmpeg"));
    }

    #[test]
    fn locate_prefers_the_first_existing_candidate() {
        let p = env(&["bin1"]);
        let c = candidates(None, Some(Path::new("app")), Some(&p), true);
        let bundled = Path::new("app").join("ffmpeg.exe");
        let found = locate(&c, |x| x == bundled || x.starts_with("bin1")).unwrap();
        assert_eq!(found.source, FfmpegSource::Bundled);
        let found = locate(&c, |x| x.starts_with("bin1")).unwrap();
        assert_eq!(found.source, FfmpegSource::Path);
        assert!(locate(&c, |_| false).is_none());
    }

    #[test]
    fn a_missing_explicit_setting_is_not_replaced_by_another_binary() {
        let p = env(&["bin1"]);
        let c = candidates(Some("D:/gone/ffmpeg.exe"), None, Some(&p), true);
        assert!(locate(&c, |x| x.starts_with("bin1")).is_none());
        assert_eq!(locate(&c, |_| true).unwrap().source, FfmpegSource::Setting);
    }
}
