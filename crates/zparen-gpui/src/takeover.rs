//! What ZParen kept in its web view before it had this window: the settings, the recent projects,
//! the REPL's inputs, the systems of each project, and the places in the tour and the courses.
//! The first start writes them to the files that the native app reads.

use rusqlite::Connection;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};

/// Written last, also when the web view kept nothing, so the web view is read only once.
const LAST: &str = "recent.json";

/// Takes the web view's data over, unless this data folder already has the native app's.
pub fn run(data_dir: &Path) {
    // A folder of its own is for a trial or a test, which does not start from the user's data.
    if std::env::var_os("ZPAREN_DATA_DIR").is_some() || data_dir.join(LAST).exists() {
        return;
    }
    if let Err(e) = take(web_folder().as_deref(), data_dir) {
        eprintln!("zparen: the settings of the earlier app are not taken over: {e}");
    }
}

/// Writes nothing when the web view's data cannot be read, so the next start tries again.
fn take(web: Option<&Path>, data_dir: &Path) -> Result<(), Box<dyn Error>> {
    let stored = web.map(stored).transpose()?;
    Ok(write(data_dir, &stored.unwrap_or_default())?)
}

fn web_folder() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    if cfg!(target_os = "macos") {
        return Some(home.join("Library/WebKit/dev.zparen.ide"));
    }
    let data = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let data = data.unwrap_or_else(|| home.join(".local/share"));
    Some(data.join("dev.zparen.ide"))
}

/// What the web view under `folder` stored last, by its key without `zparen.`. An error when no
/// database has anything and one cannot be read.
fn stored(folder: &Path) -> Result<HashMap<String, String>, Box<dyn Error>> {
    let mut databases = Vec::new();
    find(folder, &mut databases);
    databases.sort_by_key(|file| file.metadata().and_then(|m| m.modified()).ok());
    let mut failed = None;
    for file in databases.iter().rev() {
        match read(file) {
            Ok(stored) if !stored.is_empty() => return Ok(stored),
            Ok(_) => {}
            Err(e) => failed = Some(format!("cannot read {}: {e}", file.display())),
        }
    }
    failed.map_or_else(|| Ok(HashMap::new()), |e| Err(e.into()))
}

/// The databases of local storage. WebKit names them so on a Mac and on Linux.
fn find(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            find(&path, found);
        } else if path.ends_with("localstorage.sqlite3")
            || path.extension().is_some_and(|e| e == "localstorage")
        {
            found.push(path);
        }
    }
}

fn read(database: &Path) -> Result<HashMap<String, String>, Box<dyn Error>> {
    // The earlier app may be open, so only a copy is opened, with the changes beside it.
    let folder = tempfile::tempdir()?;
    let copy = folder.path().join("copy");
    std::fs::copy(database, &copy)?;
    for part in ["-wal", "-shm"] {
        let beside = |file: &Path| {
            let mut name = file.as_os_str().to_owned();
            name.push(part);
            PathBuf::from(name)
        };
        if beside(database).exists() {
            std::fs::copy(beside(database), beside(&copy))?;
        }
    }
    let copy = Connection::open(&copy)?;
    let mut query = copy.prepare("select key, value from ItemTable")?;
    let mut rows = query.query([])?;
    let mut stored = HashMap::new();
    while let Some(row) = rows.next()? {
        // A row in another form is not from the app.
        if let Ok(key) = row.get_ref(0)?.as_str()
            && let Ok(value) = row.get_ref(1)?.as_bytes()
            && let Some(value) = text(value)
        {
            keep(&mut stored, key, value);
        }
    }
    Ok(stored)
}

/// WebKit keeps a value in UTF-16.
fn text(value: &[u8]) -> Option<String> {
    let (units, _) = value.as_chunks();
    let units: Vec<u16> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    String::from_utf16(&units).ok()
}

fn keep(stored: &mut HashMap<String, String>, key: &str, value: String) {
    if let Some(name) = key.strip_prefix("zparen.") {
        stored.insert(name.to_string(), value);
    } else if let Some(name) = key.strip_prefix("zenlisp.") {
        // From before the app had its name.
        stored.entry(name.to_string()).or_insert(value);
    }
}

fn write(data_dir: &Path, stored: &HashMap<String, String>) -> io::Result<()> {
    std::fs::create_dir_all(data_dir)?;
    let value = |name: &str| {
        let text = stored.get(name)?;
        serde_json::from_str::<Value>(text).ok()
    };
    let shown = stored.iter().filter_map(|(key, lesson)| {
        let project = key.strip_prefix("learn.lesson:")?;
        (!lesson.is_empty()).then(|| (project.to_string(), json!(lesson)))
    });
    let shown = Map::from_iter(shown);
    for (file, value) in [
        ("settings.json", value("settings").map(settings)),
        ("history.json", value("replHistory")),
        ("loaded.json", value("loaded")),
        ("tour.json", value("tour")),
        ("learn.json", (!shown.is_empty()).then(|| shown.into())),
        (LAST, Some(value("recent").unwrap_or(json!([])))),
    ] {
        let file = data_dir.join(file);
        if let Some(value) = value
            && !file.exists()
        {
            std::fs::write(file, serde_json::to_vec_pretty(&value)?)?;
        }
    }
    Ok(())
}

fn settings(mut settings: Value) -> Value {
    if let Some(all) = settings.as_object_mut()
        && let Some(problems) = all.remove("problems")
    {
        all.insert("inlineProblems".into(), json!(problems != "box"));
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::{keep, settings, stored, take, write};
    use rusqlite::Connection;
    use serde_json::{Value, json};
    use std::collections::HashMap;
    use std::path::Path;

    /// A database as WebKit makes it, in the folder that it has under `web`.
    fn database(web: &Path) -> Connection {
        let folder = web.join("Default/a/a/LocalStorage");
        std::fs::create_dir_all(&folder).unwrap();
        let made = Connection::open(folder.join("localstorage.sqlite3")).unwrap();
        let table = "create table ItemTable (key text unique, value blob not null)";
        made.execute(table, []).unwrap();
        made
    }

    fn insert(database: &Connection, key: &str, value: &str) {
        let value: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let row = "insert into ItemTable values (?1, ?2)";
        database.execute(row, (key, value)).unwrap();
    }

    fn json_of(file: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap()
    }

    #[test]
    fn the_web_views_data_becomes_the_apps_files() {
        let folder = tempfile::tempdir().unwrap();
        let web = folder.path().join("web");
        let made = database(&web);
        let history = json!(["(+ 1 2)", "\"λ\n🙂\""]);
        let rows = [
            ("zparen.recent", r#"["/b","/a"]"#.to_string()),
            ("zparen.replHistory", history.to_string()),
            (
                "zparen.settings",
                r#"{"vim":false,"problems":"box","showLambda":false}"#.into(),
            ),
            ("zparen.loaded", r#"{"/a":["alexandria"]}"#.into()),
            ("zparen.learn.lesson:/learn", "lists".into()),
            ("zparen.learn.lesson:/other", String::new()),
            ("other", "{}".into()),
        ];
        for (key, value) in rows {
            insert(&made, key, &value);
        }

        let data = folder.path().join("data");
        let stored = stored(&web).unwrap();
        assert_eq!(stored.len(), 6);
        write(&data, &stored).unwrap();
        assert_eq!(json_of(&data.join("recent.json")), json!(["/b", "/a"]));
        assert_eq!(json_of(&data.join("history.json")), history);
        assert_eq!(
            json_of(&data.join("loaded.json")),
            json!({"/a": ["alexandria"]})
        );
        assert_eq!(
            json_of(&data.join("learn.json")),
            json!({"/learn": "lists"})
        );
        let settings = json!({"vim": false, "inlineProblems": false, "showLambda": false});
        assert_eq!(json_of(&data.join("settings.json")), settings);
        assert!(!data.join("tour.json").exists());
    }

    #[test]
    fn what_the_app_already_has_stays() {
        let data = tempfile::tempdir().unwrap();
        let file = data.path().join("settings.json");
        std::fs::write(&file, "{}").unwrap();
        let stored = HashMap::from([("settings".to_string(), r#"{"vim":false}"#.to_string())]);
        write(data.path(), &stored).unwrap();
        assert_eq!(json_of(&file), json!({}));
        assert_eq!(json_of(&data.path().join("recent.json")), json!([]));
    }

    #[test]
    fn the_data_of_an_open_app_is_read() {
        let web = tempfile::tempdir().unwrap();
        let made = database(web.path());
        let mode = made.pragma_update(None, "journal_mode", "wal");
        mode.unwrap();
        // It is only in the file beside the database until the app closes.
        insert(&made, "zparen.recent", "[]");
        assert_eq!(stored(web.path()).unwrap()["recent"], "[]");
        drop(made);
    }

    #[test]
    fn data_that_cannot_be_read_is_tried_again() {
        let folder = tempfile::tempdir().unwrap();
        let (web, data) = (folder.path().join("web"), folder.path().join("data"));
        std::fs::create_dir_all(&web).unwrap();
        let file = web.join("localstorage.sqlite3");
        std::fs::write(&file, "this is not a database").unwrap();
        assert!(take(Some(&web), &data).is_err());
        assert!(!data.join("recent.json").exists());

        std::fs::remove_file(&file).unwrap();
        insert(&database(&web), "zparen.recent", r#"["/a"]"#);
        take(Some(&web), &data).unwrap();
        assert_eq!(json_of(&data.join("recent.json")), json!(["/a"]));
    }

    #[test]
    fn a_start_without_an_earlier_app_is_the_only_one() {
        let folder = tempfile::tempdir().unwrap();
        let data = folder.path().join("data");
        take(Some(&folder.path().join("none")), &data).unwrap();
        assert_eq!(json_of(&data.join("recent.json")), json!([]));
    }

    #[test]
    fn the_newer_name_wins() {
        let rows = [("zenlisp.recent", "old"), ("zparen.recent", "new")];
        for rows in [[rows[0], rows[1]], [rows[1], rows[0]]] {
            let mut stored = HashMap::new();
            for (key, value) in rows {
                keep(&mut stored, key, value.to_string());
            }
            assert_eq!(stored["recent"], "new");
        }
        let mut stored = HashMap::new();
        keep(&mut stored, "zenlisp.recent", "old".to_string());
        assert_eq!(stored["recent"], "old");
    }

    #[test]
    fn the_place_of_problems_gets_its_new_name() {
        assert_eq!(
            settings(json!({"problems": "inline"})),
            json!({"inlineProblems": true})
        );
    }
}
