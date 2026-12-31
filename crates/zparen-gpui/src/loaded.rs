//! The systems that each project's sessions loaded, which its next session loads again. They
//! are kept in `loaded.json` in ZParen's data folder.

use gpui_kit::{App, Global};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Loaded {
    file: PathBuf,
    systems: BTreeMap<PathBuf, Vec<String>>,
}

impl Global for Loaded {}

pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("loaded.json");
    let text = std::fs::read(&file).unwrap_or_default();
    let systems = serde_json::from_slice(&text).unwrap_or_default();
    cx.set_global(Loaded { file, systems });
}

pub fn of<'a>(project: &Path, cx: &'a App) -> &'a [String] {
    let loaded = cx.try_global::<Loaded>();
    let systems = loaded.and_then(|loaded| loaded.systems.get(project));
    systems.map_or(&[], Vec::as_slice)
}

pub fn remember(project: &Path, system: &str, cx: &mut App) {
    if of(project, cx).iter().any(|s| s == system) {
        return;
    }
    let loaded = cx.default_global::<Loaded>();
    let systems = loaded.systems.entry(project.into()).or_default();
    systems.push(system.into());
    let written = serde_json::to_vec_pretty(&loaded.systems)
        .map_err(std::io::Error::other)
        .and_then(|text| std::fs::write(&loaded.file, text));
    if let Err(e) = written {
        eprintln!("zparen: cannot write {}: {e}", loaded.file.display());
    }
}
