//! Migration from the retired printer's explicitly identified stock.
use serde_json::Value;
use std::{fs, io::ErrorKind, path::Path};

pub const STOCK: &str = "4cd6e536-4df9-48da-a119-17bd09c43f5d";
pub fn removed_stock(id: &str, name: &str) -> bool {
    id.eq_ignore_ascii_case(STOCK) || name.starts_with("N1 · ")
}

fn old_media(m: &Value) -> bool {
    removed_stock(
        m["id"].as_str().unwrap_or(""),
        m["name"].as_str().unwrap_or(""),
    )
}
fn entries(path: &Path) -> Result<Vec<Value>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("{}：{e}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.to_string()),
    }
}
fn write_list(path: &Path, values: &[Value]) -> Result<(), String> {
    crate::storage::atomic_write(
        path,
        &serde_json::to_vec_pretty(values).map_err(|e| e.to_string())?,
    )
}

pub fn clean_library(dir: &Path) -> Result<(), String> {
    let file = dir.join("templates.json");
    let mut items = entries(&file)?;
    let mut removed = Vec::new();
    let count = items.len();
    items.retain(|t| {
        let retired = old_media(&t["media"]);
        if retired {
            if let Some(name) = t["name"].as_str() {
                removed.push(name.to_owned());
            }
        }
        !retired
    });
    let recent = dir.join("recent-templates.json");
    let mut names = entries(&recent)?;
    let old_count = names.len();
    names.retain(|name| {
        !removed.iter().any(|n| name.as_str() == Some(n))
            || items.iter().any(|t| &t["name"] == name)
    });
    if names.len() != old_count {
        write_list(&recent, &names)?;
    }
    if items.len() != count {
        write_list(&file, &items)?;
    }
    let file = dir.join("media.json");
    let mut stock = entries(&file)?;
    let count = stock.len();
    stock.retain(|m| !old_media(m));
    if stock.len() != count {
        write_list(&file, &stock)?;
    }
    match fs::remove_dir_all(dir.join("views/N1")) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
#[test]
fn cleanup_is_selective_and_repeatable() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let keep = json!({"name":"通用","media":{"name":"P0 · 12 × 30 mm"}});
    write_list(
        &dir.join("templates.json"),
        &[
            json!({"name":"旧版","media":{"name":"N1 · 14 × 50 mm"}}),
            json!({"name":"通用","media":{"id":STOCK}}),
            keep.clone(),
        ],
    )
    .unwrap();
    write_list(
        &dir.join("recent-templates.json"),
        &[json!("旧版"), json!("通用")],
    )
    .unwrap();
    for _ in 0..2 {
        clean_library(dir).unwrap();
    }
    assert_eq!(entries(&dir.join("templates.json")).unwrap(), [keep]);
    assert_eq!(
        entries(&dir.join("recent-templates.json")).unwrap(),
        [json!("通用")]
    );
}
