pub mod command;
pub mod panel;
pub mod sample;
use crate::{core::Media, storage};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};
use uuid::Uuid;

pub const LEVELS: [u8; 4] = [1, 5, 10, 15];
pub const ITEMS: [&str; 11] = [
    "1mm",
    "3mm",
    "6mm",
    "12mm",
    "20mm",
    "small",
    "small-bold",
    "large",
    "large-bold",
    "qr",
    "barcode",
];
pub const LABELS: [&str; 11] = [
    "1 mm",
    "3 mm",
    "6 mm",
    "12 mm",
    "20 mm",
    "小字 · 常规",
    "小字 · 粗体",
    "大字 · 常规",
    "大字 · 粗体",
    "二维码 · P2",
    "条码 · 4030",
];
pub fn choices(i: usize) -> &'static [&'static str] {
    match i {
        0..5 => &["合格", "偏淡", "拖尾", "有白点"],
        5..9 => &["清晰", "偏淡", "糊字"],
        _ => &["读值正确", "读值不符", "无法识读"],
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: Uuid,
    pub device: String,
    pub media: Media,
    pub material: String,
    pub font: String,
    pub version: u8,
    pub scores: BTreeMap<u8, BTreeMap<String, String>>,
}
impl Profile {
    pub fn new(
        device: String,
        media: Media,
        material: String,
        font: String,
    ) -> Result<Self, String> {
        if device.trim().is_empty() || material.trim().is_empty() {
            return Err("请填写设备标识和纸材名称。".into());
        }
        Ok(Self {
            id: Uuid::new_v4(),
            device,
            media,
            material,
            font,
            version: 1,
            scores: Default::default(),
        })
    }
    pub fn mark(&mut self, level: u8, item: &str, value: &str) -> Result<(), String> {
        let i = ITEMS
            .iter()
            .position(|k| *k == item)
            .ok_or("未知的样张项目。")?;
        if !LEVELS.contains(&level) || (!value.is_empty() && !choices(i).contains(&value)) {
            return Err("该档位或评价与样张项目不匹配。".into());
        }
        let row = self.scores.entry(level).or_default();
        if value.is_empty() {
            row.remove(item);
        } else {
            row.insert(item.into(), value.into());
        }
        Ok(())
    }
    pub fn score(&self, level: u8, item: &str) -> &str {
        self.scores
            .get(&level)
            .and_then(|r| r.get(item))
            .map(String::as_str)
            .unwrap_or("")
    }
}

fn directory() -> Result<std::path::PathBuf, String> {
    storage::path("p2-quality")
}
pub fn profiles() -> Result<Vec<Profile>, String> {
    let dir = directory()?;
    let entries = match fs::read_dir(dir) {
        Ok(v) => v,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.to_string()),
    };
    let mut all = vec![];
    for e in entries {
        let path = e.map_err(|e| e.to_string())?.path();
        if path.extension().is_some_and(|s| s == "json") {
            let p: Profile = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            if p.version != 1 {
                return Err("本机校准记录版本无法读取。".into());
            }
            all.push(p);
        }
    }
    all.sort_by_key(|p| p.material.clone());
    Ok(all)
}

fn write_directory() -> Result<(std::path::PathBuf, fs::File), String> {
    let dir = directory()?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("write.lock"))
        .map_err(|e| e.to_string())?;
    lock.lock().map_err(|e| e.to_string())?;
    Ok((dir, lock))
}

// Compare-and-save protects a GUI draft from overwriting edits made by the CLI.
pub fn save(profile: &Profile, base: Option<&Profile>) -> Result<(), String> {
    let (dir, _guard) = write_directory()?;
    let path = dir.join(format!("{}.json", profile.id));
    let existing = profiles()?;
    if existing.iter().find(|p| p.id == profile.id) != base {
        return Err("校准记录已更新，请重新载入后保存。".into());
    }
    storage::atomic_write(
        &path,
        &serde_json::to_vec_pretty(profile).map_err(|e| e.to_string())?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Profile {
        Profile::new(
            "P2-test".into(),
            Media::for_model(crate::device::Model::P2),
            "测试纸".into(),
            "sans-serif".into(),
        )
        .unwrap()
    }
    #[test]
    fn one_sheet_per_density_matches_physical_feed_and_clean_tails() {
        let p = fixture();
        let l = sample::Layout::build(&p).unwrap();
        assert_eq!(l.count(), 1);
        assert!(l.omitted.is_empty());
        for d in LEVELS {
            let s = l.render(&p, d, 0).unwrap();
            assert_eq!(s.page.len(), 240 * 48);
            let ink = |x: usize, y: usize| {
                let dot = 32 + x;
                s.page[y * 48 + dot / 8] & (128 >> (dot % 8)) != 0
            };
            for (i, mm) in [1, 3, 6, 12, 20].into_iter().enumerate() {
                let x = 4 + i * 38 + 10;
                assert_eq!((20..181).filter(|&y| ink(x, y)).count(), mm * 8);
                assert!((181..189).all(|y| !ink(x, y)));
            }
        }
    }
}
