use std::path::{Path, PathBuf};

use super::config::AppConfig;
use super::paths::{dir_writable, pictures_dir};

#[derive(Debug, Clone)]
pub struct SaveResult {
    pub saved: bool,
    pub auto_saved: bool,
    pub file_path: String,
    pub error: String,
}

pub fn is_auto_save_enabled(cfg: &AppConfig) -> bool {
    let dir = cfg.custom_save_dir.trim();
    !dir.is_empty() && dir_writable(Path::new(dir))
}

pub fn build_base_dir(cfg: &AppConfig) -> PathBuf {
    let custom = cfg.custom_save_dir.trim();
    if !custom.is_empty() && Path::new(custom).is_dir() {
        return PathBuf::from(custom);
    }
    let last = cfg.last_used_dir.trim();
    if cfg.remember_last_dir && !last.is_empty() && Path::new(last).is_dir() {
        return PathBuf::from(last);
    }
    pictures_dir()
}

pub fn build_unique_save_path(cfg: &AppConfig, default_name: &str) -> PathBuf {
    let dir = build_base_dir(cfg);
    let base = dir.join(default_name);
    if !base.exists() {
        return base;
    }
    let stem = base
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Scrshot");
    let ext = base.extension().and_then(|s| s.to_str()).unwrap_or("");
    for i in 1..1000 {
        let name = if ext.is_empty() {
            format!("{stem}_{i}")
        } else {
            format!("{stem}_{i}.{ext}")
        };
        let cand = dir.join(name);
        if !cand.exists() {
            return cand;
        }
    }
    base
}

pub fn remember_saved_path(file_path: &Path) {
    let mut cfg = AppConfig::load();
    if !cfg.remember_last_dir {
        return;
    }
    if let Some(parent) = file_path.parent() {
        let s = parent.to_string_lossy().to_string();
        if !s.is_empty() && s != cfg.last_used_dir {
            cfg.last_used_dir = s;
            let _ = cfg.save();
        }
    }
}

pub fn save_with_policy<F>(
    default_name: &str,
    title: &str,
    filter_pairs: &[(&str, &str)],
    default_ext: &str,
    owner: Option<isize>,
    mut writer: F,
) -> SaveResult
where
    F: FnMut(&Path) -> Result<(), String>,
{
    let cfg = AppConfig::load();
    if is_auto_save_enabled(&cfg) {
        let target = build_unique_save_path(&cfg, default_name);
        if writer(&target).is_ok() {
            remember_saved_path(&target);
            return SaveResult {
                saved: true,
                auto_saved: true,
                file_path: target.to_string_lossy().to_string(),
                error: String::new(),
            };
        }
    }

    let initial_dir = build_base_dir(&cfg);
    let Some(chosen) = pick_save_file_dialog(
        title,
        &initial_dir,
        default_name,
        filter_pairs,
        default_ext,
        owner,
    ) else {
        return SaveResult {
            saved: false,
            auto_saved: false,
            file_path: String::new(),
            error: String::new(),
        };
    };

    match writer(&chosen) {
        Ok(()) => {
            remember_saved_path(&chosen);
            SaveResult {
                saved: true,
                auto_saved: false,
                file_path: chosen.to_string_lossy().to_string(),
                error: String::new(),
            }
        }
        Err(err) => SaveResult {
            saved: false,
            auto_saved: false,
            file_path: String::new(),
            error: err,
        },
    }
}

#[cfg(windows)]
pub fn pick_save_file_dialog(
    title: &str,
    initial_dir: &Path,
    default_name: &str,
    filter_pairs: &[(&str, &str)],
    default_ext: &str,
    owner: Option<isize>,
) -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut filter_w: Vec<u16> = Vec::new();
    for (desc, pat) in filter_pairs {
        filter_w.extend(desc.encode_utf16());
        filter_w.push(0);
        filter_w.extend(pat.encode_utf16());
        filter_w.push(0);
    }
    filter_w.push(0);

    let mut file_buf = vec![0u16; 1024];
    let wide_default: Vec<u16> = default_name.encode_utf16().collect();
    let mut n = wide_default.len().min(file_buf.len() - 1);
    if n > 0 && (0xD800..=0xDBFF).contains(&wide_default[n - 1]) {
        n -= 1;
    }
    file_buf[..n].copy_from_slice(&wide_default[..n]);

    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let dir_w: Vec<u16> = initial_dir
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let ext_w: Vec<u16> = default_ext
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner
            .map(|h| windows::Win32::Foundation::HWND(h as _))
            .unwrap_or_default(),
        lpstrFilter: PCWSTR(filter_w.as_ptr()),
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrInitialDir: PCWSTR(dir_w.as_ptr()),
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        lpstrDefExt: PCWSTR(ext_w.as_ptr()),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    if unsafe { GetSaveFileNameW(&mut ofn) }.as_bool() {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let p = String::from_utf16_lossy(&file_buf[..len]);
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

#[cfg(windows)]
pub fn pick_open_file_dialog(title: &str, filter_pairs: &[(&str, &str)]) -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };

    let mut filter_w: Vec<u16> = Vec::new();
    for (desc, pat) in filter_pairs {
        filter_w.extend(desc.encode_utf16());
        filter_w.push(0);
        filter_w.extend(pat.encode_utf16());
        filter_w.push(0);
    }
    filter_w.push(0);

    let mut file_buf = vec![0u16; 1024];
    let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter_w.as_ptr()),
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_w.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    if unsafe { GetOpenFileNameW(&mut ofn) }.as_bool() {
        let len = file_buf
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(file_buf.len());
        let p = String::from_utf16_lossy(&file_buf[..len]);
        if !p.is_empty() {
            return Some(PathBuf::from(p));
        }
    }
    None
}

#[cfg(windows)]
pub fn pick_folder_dialog(title: &str) -> Option<PathBuf> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let opts = dialog.GetOptions().ok()?;
        let _ = dialog.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM);
        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let _ = dialog.SetTitle(PCWSTR(title_w.as_ptr()));
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let path_pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = path_pwstr.to_string().ok();
        CoTaskMemFree(Some(path_pwstr.0.cast()));
        s.map(PathBuf::from)
    }
}

pub fn image_filter_pairs() -> &'static [(&'static str, &'static str)] {
    &[
        ("PNG 图像 (*.png)", "*.png"),
        ("GIF 图像 (*.gif)", "*.gif"),
        ("WebP 图像 (*.webp)", "*.webp"),
        ("JPEG 图像 (*.jpg;*.jpeg)", "*.jpg;*.jpeg"),
        ("位图 (*.bmp)", "*.bmp"),
    ]
}
