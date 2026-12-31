use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static DATA_ROOT: OnceLock<PathBuf> = OnceLock::new();

pub struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self(path)
    }

    pub fn from_path(path: PathBuf) -> Self {
        Self(Some(path))
    }

    pub fn cleanup_now(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }

    pub fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        self.cleanup_now();
    }
}

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("scrshot.exe"))
}

pub fn exe_dir() -> PathBuf {
    exe_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn dir_writable(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() || !dir.is_dir() {
        return false;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let probe = dir.join(format!(
        ".scrshot_write_probe.{}.{stamp}",
        std::process::id()
    ));
    match fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn portable_data_root() -> &'static PathBuf {
    DATA_ROOT.get_or_init(|| {
        let app_dir = exe_dir();
        if dir_writable(&app_dir) {
            return app_dir;
        }
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let fallback = PathBuf::from(appdata).join("Scrshot").join("Scrshot");
            let _ = fs::create_dir_all(&fallback);
            if dir_writable(&fallback) {
                return fallback;
            }
        }
        app_dir
    })
}

pub fn portable_config_path() -> PathBuf {
    let dir = portable_data_root().join("config");
    let _ = fs::create_dir_all(&dir);
    dir.join("scrshot.ini")
}

pub fn portable_log_path() -> PathBuf {
    let dir = portable_data_root().join("logs");
    let _ = fs::create_dir_all(&dir);
    dir.join("scrshot.log")
}

pub fn plugins_root_dir() -> PathBuf {
    portable_data_root().join("plugins")
}

/// Returns deduplicated plugin search roots: writable data root first, then exe_dir fallback.
pub fn plugin_search_roots() -> Vec<PathBuf> {
    let primary = plugins_root_dir();
    let fallback = exe_dir().join("plugins");
    if primary == fallback {
        vec![primary]
    } else {
        vec![primary, fallback]
    }
}

pub fn pictures_dir() -> PathBuf {
    if let Some(user_profile) = std::env::var_os("USERPROFILE") {
        let pics = PathBuf::from(&user_profile).join("Pictures");
        if pics.is_dir() {
            return pics;
        }
        let docs = PathBuf::from(&user_profile).join("Documents");
        if docs.is_dir() {
            return docs;
        }
        return PathBuf::from(user_profile);
    }
    exe_dir()
}

pub fn temp_dir() -> PathBuf {
    std::env::temp_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_paths_non_empty() {
        assert!(!exe_dir().as_os_str().is_empty());
        assert!(portable_config_path().ends_with("scrshot.ini"));
        assert!(portable_log_path().ends_with("scrshot.log"));
        assert!(plugin_search_roots().contains(&plugins_root_dir()));
    }
}
