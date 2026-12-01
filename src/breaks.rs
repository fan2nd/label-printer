//! Exact-value display breakpoints. Offsets count Unicode characters, never bytes.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, sync::OnceLock};
use uuid::Uuid;

pub type Breaks = BTreeMap<String, Vec<usize>>;

#[derive(Deserialize, Serialize)]
struct Entry {
    id: Uuid,
    parts: Vec<String>,
}

impl Entry {
    fn offsets(&self) -> Vec<usize> {
        let mut n = 0;
        self.parts
            .iter()
            .take(self.parts.len().saturating_sub(1))
            .map(|s| {
                n += s.chars().count();
                n
            })
            .collect()
    }
}

pub fn validate(value: &str, points: &[usize]) -> Result<(), String> {
    let len = value.chars().count();
    if value.is_empty()
        || points.iter().any(|&p| p == 0 || p >= len)
        || points.windows(2).any(|w| w[0] >= w[1])
    {
        return Err("断点须位于原文相邻字符之间，并按顺序排列。".into());
    }
    Ok(())
}

fn builtin() -> &'static Breaks {
    static TABLE: OnceLock<Breaks> = OnceLock::new();
    TABLE.get_or_init(|| {
        let list: Vec<Entry> = serde_json::from_str(include_str!("../assets/part-breaks.json"))
            .expect("内置料号分段数据无效");
        list.iter()
            .map(|e| (e.parts.concat(), e.offsets()))
            .collect()
    })
}

fn entries(path: &std::path::Path) -> Result<Vec<Entry>, String> {
    match fs::read(path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|e| format!("无法读取个人料号分段：{e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn allowed(overrides: &Breaks, value: &str) -> Vec<usize> {
    if let Some(v) = overrides.get(value) {
        return v.clone();
    }
    if let Ok(path) = crate::storage::path("part-breaks.json") {
        if let Ok(items) = entries(&path) {
            if let Some(e) = items.iter().find(|e| e.parts.concat() == value) {
                return e.offsets();
            }
        }
    }
    builtin().get(value).cloned().unwrap_or_default()
}

pub fn remember(value: &str, points: &[usize]) -> Result<(), String> {
    validate(value, points)?;
    let path = crate::storage::path("part-breaks.json")?;
    fs::create_dir_all(path.parent().ok_or("无法确定配置目录")?).map_err(|e| e.to_string())?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    let mut items = entries(&path)?;
    let mut parts = Vec::new();
    let mut start = 0;
    for (i, (byte, _)) in value.char_indices().enumerate() {
        if points.binary_search(&i).is_ok() {
            parts.push(value[start..byte].to_owned());
            start = byte;
        }
    }
    parts.push(value[start..].to_owned());
    if let Some(e) = items.iter_mut().find(|e| e.parts.concat() == value) {
        e.parts = parts;
    } else {
        items.push(Entry {
            id: Uuid::new_v4(),
            parts,
        });
    }
    crate::storage::atomic_write(
        &path,
        &serde_json::to_vec_pretty(&items).map_err(|e| e.to_string())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn annotations_only_apply_to_the_exact_value_including_empty_overrides() {
        let mut current = Breaks::new();
        let value = "CW32L012C8U6";
        assert_eq!(builtin().get(value), Some(&vec![4, 8]));
        current.insert(value.into(), vec![]);
        assert!(allowed(&current, value).is_empty());
        assert!(!builtin().contains_key("CW32L012C8U7"));
        assert!(validate("中A", &[1]).is_ok());
        assert!(validate("中A", &[3]).is_err());
    }
}
