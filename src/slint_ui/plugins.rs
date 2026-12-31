use crate::core::config::AppConfig;
use crate::core::ipc::{notify_daemon, WM_IPC_PLUGINS_CHANGED};
use crate::core::paths::plugins_root_dir;
use crate::core::plugin_manager::{
    default_catalog, download_and_install_plugin, install_from_local_zip, refresh_single_status,
    uninstall_plugin, PluginInfo, PluginStatus,
};
use crate::core::save_path::pick_open_file_dialog;
use crate::slint_ui::open_dir_in_explorer;
use crate::{PluginRow, SettingsWindow};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

fn status_code(s: PluginStatus) -> i32 {
    match s {
        PluginStatus::NotInstalled => 0,
        PluginStatus::Downloading => 1,
        PluginStatus::Extracting => 2,
        PluginStatus::Installed => 3,
        PluginStatus::Failed => 4,
    }
}

fn icon_kind(id: &str) -> i32 {
    if id.contains("latex") {
        2
    } else if id.contains("trans") {
        1
    } else {
        0
    }
}

pub(crate) fn build_rows(list: &[PluginInfo], query: &str, category: &str) -> Vec<PluginRow> {
    let q = query.trim().to_ascii_lowercase();
    list.iter()
        .filter(|p| {
            let cat_ok = category == "全部" || p.category == category;
            let q_ok = q.is_empty()
                || p.name.to_lowercase().contains(&q)
                || p.description.to_lowercase().contains(&q)
                || p.category.to_lowercase().contains(&q);
            cat_ok && q_ok
        })
        .map(|p| PluginRow {
            id: p.id.clone().into(),
            name: p.name.clone().into(),
            category: p.category.clone().into(),
            description: p.description.clone().into(),
            size_display: p.size_display.clone().into(),
            status_code: status_code(p.status),
            status_message: p.status_message.clone().into(),
            progress: (p.progress_percent as f32 / 100.0).clamp(0.0, 1.0),
            icon_kind: icon_kind(&p.id),
        })
        .collect()
}

pub(crate) fn attach_plugins_tab(
    win: &SettingsWindow,
    instance_name: &str,
    cfg_provider: Rc<dyn Fn() -> AppConfig>,
) -> Arc<dyn Fn() + Send + Sync> {
    let state: Arc<Mutex<Vec<PluginInfo>>> = Arc::default();
    let cancels: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let cancel_all = {
        let cn = cancels.clone();
        Arc::new(move || {
            for flag in cn.lock().unwrap_or_else(|e| e.into_inner()).values() {
                flag.store(true, Ordering::Relaxed);
            }
        })
    };

    {
        let weak = win.as_weak();
        let st = state.clone();
        win.on_plugin_filter_changed(move |q, cat| {
            if let Some(w) = weak.upgrade() {
                let mut catalog = st.lock().unwrap_or_else(|e| e.into_inner());
                // The first visit is the only one that needs to scan the plugin directories.
                if catalog.is_empty() {
                    *catalog = default_catalog();
                }
                let rows = build_rows(&catalog, &q, &cat);
                w.set_plugins(ModelRc::from(Rc::new(VecModel::from(rows))));
            }
        });
    }

    win.on_plugin_open_dir_clicked(|| {
        let dir = plugins_root_dir();
        let _ = std::fs::create_dir_all(&dir);
        open_dir_in_explorer(&dir);
    });

    {
        let weak = win.as_weak();
        let st = state.clone();
        win.on_plugin_refresh_clicked(move || {
            let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
            for p in g.iter_mut() {
                if !matches!(
                    p.status,
                    PluginStatus::Downloading | PluginStatus::Extracting
                ) {
                    refresh_single_status(p);
                }
            }
            if let Some(w) = weak.upgrade() {
                let q = w.get_plugin_search_text().to_string();
                let cat = w.get_plugin_selected_category().to_string();
                w.set_plugins(ModelRc::from(Rc::new(VecModel::from(build_rows(
                    &g, &q, &cat,
                )))));
                w.set_plugin_toast_is_error(false);
                w.set_plugin_toast_msg("已刷新本地插件状态".into());
            }
        });
    }

    {
        let weak = win.as_weak();
        let st = state.clone();
        let inst = instance_name.to_string();
        win.on_plugin_import_zip_clicked(move || {
            let Some(zip_path) =
                pick_open_file_dialog("选择离线插件 ZIP 包", &[("ZIP 压缩包 (*.zip)", "*.zip")])
            else {
                return;
            };
            if let Some(w) = weak.upgrade() {
                w.set_plugin_toast_is_error(false);
                w.set_plugin_toast_msg("正在校验并解压导入本地插件…".into());
            }
            let st_t = st.clone();
            let weak_t = weak.clone();
            let inst_t = inst.clone();
            std::thread::spawn(move || {
                let res = install_from_local_zip(&zip_path);
                let snap = {
                    let mut g = st_t.lock().unwrap_or_else(|e| e.into_inner());
                    for p in g.iter_mut() {
                        if !matches!(
                            p.status,
                            PluginStatus::Downloading | PluginStatus::Extracting
                        ) {
                            refresh_single_status(p);
                        }
                    }
                    g.clone()
                };
                if res.is_ok() {
                    notify_daemon(&inst_t, WM_IPC_PLUGINS_CHANGED);
                }
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = weak_t.upgrade() {
                        let q = w.get_plugin_search_text().to_string();
                        let cat = w.get_plugin_selected_category().to_string();
                        w.set_plugins(ModelRc::from(Rc::new(VecModel::from(build_rows(
                            &snap, &q, &cat,
                        )))));
                        match res {
                            Ok(_) => {
                                w.set_plugin_toast_is_error(false);
                                w.set_plugin_toast_msg("本地插件导入成功并已热生效！".into());
                            }
                            Err(e) => {
                                w.set_plugin_toast_is_error(true);
                                w.set_plugin_toast_msg(format!("导入失败：{e}").into());
                            }
                        }
                    }
                });
            });
        });
    }

    {
        let weak = win.as_weak();
        let st = state.clone();
        let cn = cancels.clone();
        let inst = instance_name.to_string();
        win.on_plugin_install_clicked(move |id_s| {
            let id = id_s.to_string();
            let cfg_now = cfg_provider();
            let plugin_opt = {
                let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                let p = g.iter_mut().find(|p| p.id == id);
                if let Some(info) = p {
                    if matches!(
                        info.status,
                        PluginStatus::Downloading | PluginStatus::Extracting
                    ) {
                        return;
                    }
                    info.status = PluginStatus::Downloading;
                    info.progress_percent = 0;
                    info.status_message = "正在建立连接…".into();
                    let cloned = info.clone();
                    if let Some(w) = weak.upgrade() {
                        let q = w.get_plugin_search_text().to_string();
                        let cat = w.get_plugin_selected_category().to_string();
                        w.set_plugins(ModelRc::from(Rc::new(VecModel::from(build_rows(
                            &g, &q, &cat,
                        )))));
                    }
                    Some(cloned)
                } else {
                    None
                }
            };
            let Some(plugin) = plugin_opt else { return };

            let flag = Arc::new(AtomicBool::new(false));
            cn.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id.clone(), flag.clone());
            let weak_t = weak.clone();
            let st_t = st.clone();
            let inst_t = inst.clone();
            let cn_t = cn.clone();
            std::thread::spawn(move || {
                let res = download_and_install_plugin(
                    &plugin,
                    &cfg_now,
                    flag,
                    |status, pct, _got, _tot, speed, msg| {
                        let mut g = st_t.lock().unwrap_or_else(|e| e.into_inner());
                        if let Some(p) = g.iter_mut().find(|x| x.id == id) {
                            p.status = status;
                            p.progress_percent = pct;
                            p.status_message = if !msg.is_empty() {
                                msg.to_string()
                            } else if status == PluginStatus::Downloading && speed > 0.01 {
                                format!("{pct}% · {speed:.2} MB/s")
                            } else {
                                format!("{pct}%")
                            };
                        }
                        let snap = g.clone();
                        let w_ui = weak_t.clone();
                        let _ = slint::invoke_from_event_loop(move || {
                            if let Some(w) = w_ui.upgrade() {
                                let q = w.get_plugin_search_text().to_string();
                                let cat = w.get_plugin_selected_category().to_string();
                                w.set_plugins(ModelRc::from(Rc::new(VecModel::from(build_rows(
                                    &snap, &q, &cat,
                                )))));
                            }
                        });
                    },
                );
                cn_t.lock().unwrap_or_else(|e| e.into_inner()).remove(&id);
                let mut g = st_t.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(p) = g.iter_mut().find(|x| x.id == id) {
                    match res {
                        Ok(()) => {
                            p.status = PluginStatus::Installed;
                            p.progress_percent = 100;
                            p.status_message = "已安装并热加载就绪".into();
                            notify_daemon(&inst_t, WM_IPC_PLUGINS_CHANGED);
                        }
                        Err(e) => {
                            refresh_single_status(p);
                            if p.status != PluginStatus::Installed {
                                p.status = PluginStatus::Failed;
                                p.status_message = e;
                            }
                        }
                    }
                }
                let snap = g.clone();
                let w_ui = weak_t.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(w) = w_ui.upgrade() {
                        let q = w.get_plugin_search_text().to_string();
                        let cat = w.get_plugin_selected_category().to_string();
                        w.set_plugins(ModelRc::from(Rc::new(VecModel::from(build_rows(
                            &snap, &q, &cat,
                        )))));
                    }
                });
            });
        });
    }

    {
        let cn = cancels.clone();
        win.on_plugin_cancel_clicked(move |id_s| {
            if let Some(flag) = cn
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(id_s.as_str())
            {
                flag.store(true, Ordering::Relaxed);
            }
        });
    }

    {
        let weak = win.as_weak();
        let st = state.clone();
        let inst = instance_name.to_string();
        win.on_plugin_uninstall_clicked(move |id_s| {
            let id = id_s.to_string();
            let res = uninstall_plugin(&id);
            let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
            let mut still_installed = false;
            if let Some(p) = g.iter_mut().find(|x| x.id == id) {
                refresh_single_status(p);
                if p.status == PluginStatus::Installed {
                    still_installed = true;
                } else if res.is_ok() {
                    p.status = PluginStatus::NotInstalled;
                    p.status_message = "已卸载".into();
                    p.progress_percent = 0;
                } else if let Err(ref e) = res {
                    p.status_message = format!("卸载失败：{e}");
                }
            }
            if let Some(w) = weak.upgrade() {
                let q = w.get_plugin_search_text().to_string();
                let cat = w.get_plugin_selected_category().to_string();
                w.set_plugins(ModelRc::from(Rc::new(VecModel::from(build_rows(
                    &g, &q, &cat,
                )))));
                match (&res, still_installed) {
                    (Err(e), _) => {
                        w.set_plugin_toast_is_error(true);
                        w.set_plugin_toast_msg(format!("卸载失败：{e}").into());
                    }
                    (Ok(()), true) => {
                        w.set_plugin_toast_is_error(true);
                        w.set_plugin_toast_msg(
                            "卸载未完全清除（插件文件可能仍被占用），请关闭相关窗口后重试".into(),
                        );
                    }
                    (Ok(()), false) => {
                        w.set_plugin_toast_is_error(false);
                        w.set_plugin_toast_msg("插件已卸载".into());
                    }
                }
            }
            if res.is_ok() && !still_installed {
                notify_daemon(&inst, WM_IPC_PLUGINS_CHANGED);
            }
        });
    }

    cancel_all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_rows_filter_and_status() {
        let mut list = default_catalog();
        assert!(!list.is_empty());
        list[0].status = PluginStatus::Installed;
        list[0].progress_percent = 100;

        let all = build_rows(&list, "", "全部");
        assert_eq!(all.len(), list.len());
        assert_eq!(all[0].status_code, 3);
        assert!((all[0].progress - 1.0).abs() < 1e-6);

        let ocr_only = build_rows(&list, "", "文字识别");
        assert!(ocr_only.iter().all(|r| r.category == "文字识别"));

        let by_query = build_rows(&list, "rapidocr", "全部");
        assert!(!by_query.is_empty());
        assert!(by_query
            .iter()
            .any(|r| r.name.to_ascii_lowercase().contains("rapidocr")
                || r.description.to_ascii_lowercase().contains("rapidocr")));

        let empty = build_rows(&list, "__no_match_xyz__", "全部");
        assert!(empty.is_empty());
    }
}
