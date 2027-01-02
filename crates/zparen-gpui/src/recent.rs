//! The projects opened last, newest first. They are kept in `recent.json` in ZParen's data folder.

use gpui_kit::{App, Global};
use std::path::{Path, PathBuf};

const KEPT: usize = 8;

#[derive(Default)]
struct Recent {
    file: PathBuf,
    projects: Vec<PathBuf>,
}

impl Global for Recent {}

pub fn init(data_dir: &Path, cx: &mut App) {
    let file = data_dir.join("recent.json");
    let projects = read(&file);
    cx.set_global(Recent { file, projects });
}

fn read(file: &Path) -> Vec<PathBuf> {
    let text = std::fs::read(file).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

pub fn projects(cx: &App) -> &[PathBuf] {
    let recent = cx.try_global::<Recent>();
    recent.map_or(&[], |recent| &recent.projects)
}

pub fn remember(project: &Path, cx: &mut App) {
    let projects = with(projects(cx), project);
    keep(projects, cx);
}

pub fn clear(cx: &mut App) {
    keep(Vec::new(), cx);
}

fn with(projects: &[PathBuf], first: &Path) -> Vec<PathBuf> {
    let others = projects.iter().filter(|p| *p != first).cloned();
    std::iter::once(first.to_path_buf())
        .chain(others)
        .take(KEPT)
        .collect()
}

fn keep(projects: Vec<PathBuf>, cx: &mut App) {
    let recent = cx.default_global::<Recent>();
    recent.projects = projects;
    let written = serde_json::to_vec_pretty(&recent.projects)
        .map_err(std::io::Error::other)
        .and_then(|text| std::fs::write(&recent.file, text));
    if let Err(e) = written {
        eprintln!("zparen: cannot write {}: {e}", recent.file.display());
    }
}

/// `path` with the user's folder as `~`.
pub fn shown(path: &Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// The last part of `path`.
pub fn name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::{KEPT, read, with};
    use std::path::{Path, PathBuf};

    #[test]
    fn the_newest_project_is_first_and_each_is_there_once() {
        let mut projects = Vec::new();
        for name in ["/a", "/b", "/a", "/c"] {
            projects = with(&projects, Path::new(name));
        }
        assert_eq!(projects, ["/c", "/a", "/b"].map(PathBuf::from));
        for i in 0..20 {
            projects = with(&projects, Path::new(&format!("/{i}")));
        }
        assert_eq!(projects.len(), KEPT);
        assert_eq!(projects[0], Path::new("/19"));
    }

    #[test]
    fn a_file_that_is_not_a_list_is_empty() {
        let file = std::env::temp_dir().join(format!("zparen-recent-{}", std::process::id()));
        assert!(read(&file).is_empty());
        std::fs::write(&file, r#"["/a","/b"]"#).unwrap();
        assert_eq!(read(&file).len(), 2);
        std::fs::write(&file, "{").unwrap();
        assert!(read(&file).is_empty());
        std::fs::remove_file(file).unwrap();
    }
}
