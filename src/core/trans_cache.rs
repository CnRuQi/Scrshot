//! Lightweight persistent translation cache (QQ-style local cache for translation results).
//!
//! Stores SHA-256 keys -> translated text in a small JSON file under the app's data root,
//! mirrored in memory. Bounded by entry count and TTL so the cache never grows unbounded.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::paths::portable_data_root;

const MAX_CACHE_ENTRIES: usize = 2_000;
const CACHE_TTL_SECS: u64 = 30 * 24 * 3600; // 30 days

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::from_secs(0))
        .as_secs()
}

pub fn cache_key(src: &str, tgt: &str, text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(src.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(tgt.as_bytes());
    hasher.update(b"\x1f");
    hasher.update(text.as_bytes());
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct CacheState {
    entries: HashMap<String, (String, u64)>,
}

pub struct TranslationCache {
    path: PathBuf,
    state: Mutex<CacheState>,
}

impl TranslationCache {
    pub fn new(path: PathBuf) -> Self {
        let mut entries = HashMap::new();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<HashMap<String, serde_json::Value>>(&raw) {
                let now = now_secs();
                for (k, v) in parsed {
                    if let (Some(text), Some(ts)) = (
                        v.get("t").and_then(|x| x.as_str()),
                        v.get("ts").and_then(|x| x.as_u64()),
                    ) {
                        if now.saturating_sub(ts) <= CACHE_TTL_SECS {
                            entries.insert(k, (text.to_string(), ts));
                        }
                    }
                }
            }
        }
        Self {
            path,
            state: Mutex::new(CacheState { entries }),
        }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = now_secs();
        if let Some((val, ts)) = guard.entries.get(key).cloned() {
            if now.saturating_sub(ts) <= CACHE_TTL_SECS {
                return Some(val);
            }
            guard.entries.remove(key);
        }
        None
    }

    pub fn put_many(&self, items: &[(String, String)]) {
        if items.is_empty() {
            return;
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = now_secs();
        for (k, v) in items {
            if v.is_empty() {
                continue;
            }
            guard.entries.insert(k.clone(), (v.clone(), now));
        }
        self.flush_locked(&mut guard, now);
    }

    fn flush_locked(&self, state: &mut CacheState, now: u64) {
        state
            .entries
            .retain(|_, (_, ts)| now.saturating_sub(*ts) <= CACHE_TTL_SECS);
        if state.entries.len() > MAX_CACHE_ENTRIES {
            let mut ordered: Vec<(String, u64)> = state
                .entries
                .iter()
                .map(|(k, (_, ts))| (k.clone(), *ts))
                .collect();
            ordered.sort_by_key(|(_, ts)| *ts);
            let excess = state.entries.len() - MAX_CACHE_ENTRIES;
            for (k, _) in ordered.into_iter().take(excess) {
                state.entries.remove(&k);
            }
        }

        let map: HashMap<String, serde_json::Value> = state
            .entries
            .iter()
            .map(|(k, (text, ts))| (k.clone(), serde_json::json!({ "t": text, "ts": ts })))
            .collect();
        if let Some(parent) = self.path.parent() {
            if fs::create_dir_all(parent).is_err() {
                return;
            }
        }
        if let Ok(json) = serde_json::to_string(&map) {
            let tmp = self
                .path
                .with_extension(format!("json.{}.tmp", std::process::id()));
            if fs::write(&tmp, json.as_bytes()).is_ok() && fs::rename(&tmp, &self.path).is_ok() {
                // Persisted successfully.
            } else {
                let _ = fs::remove_file(&tmp);
            }
        }
    }

    #[cfg(test)]
    fn entry_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }
}

static GLOBAL_CACHE: OnceLock<TranslationCache> = OnceLock::new();

fn global_cache() -> &'static TranslationCache {
    GLOBAL_CACHE.get_or_init(|| {
        TranslationCache::new(portable_data_root().join("cache").join("trans_cache.json"))
    })
}

pub fn lookup(key: &str) -> Option<String> {
    global_cache().get(key)
}

pub fn store_many(items: &[(String, String)]) {
    global_cache().put_many(items);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_persistence_roundtrip_and_isolation() {
        let dir =
            std::env::temp_dir().join(format!("scrshot_trans_cache_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("cache.json");
        let key = cache_key("en", "zh", "hello world");
        assert_ne!(key, cache_key("zh", "en", "hello world"));

        {
            let c = TranslationCache::new(file.clone());
            assert!(c.get(&key).is_none());
            c.put_many(&[(key.clone(), "你好世界".to_string())]);
            assert_eq!(c.get(&key).as_deref(), Some("你好世界"));
            assert_eq!(c.entry_count(), 1);
        }
        // Reopen from disk: persists across process instances.
        {
            let c2 = TranslationCache::new(file.clone());
            assert_eq!(c2.get(&key).as_deref(), Some("你好世界"));
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
