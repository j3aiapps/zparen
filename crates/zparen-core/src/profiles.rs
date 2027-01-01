//! Named sets of options for Lisp, its compiler, the debugger and builds. The
//! user picks one for each project. What a profile leaves out stays as
//! Settings ▸ Lisp has it.

use crate::session::{Levels, SessionConfig};
use crate::workbench::CommonLisp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use ts_rs::TS;

const FILE: &str = "profiles.json";

/// The profile of a project that has chosen none: Settings ▸ Lisp and nothing else.
pub const DEFAULT: &str = "Default";

#[derive(Debug, Clone, Default, Deserialize, Serialize, TS, PartialEq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct LispProfile {
    pub name: String,
    /// The Lisp to run; none is the one in Settings ▸ Lisp.
    pub lisp: Option<CommonLisp>,
    /// The program of the Lisp in `lisp`; empty is the one Settings ▸ Lisp finds.
    pub program: String,
    /// SBCL's heap in megabytes; 0 is as in Settings ▸ Lisp.
    pub heap_mb: u32,
    /// Load ~/.sbclrc when SBCL starts; none is as in Settings ▸ Lisp.
    pub load_userinit: Option<bool>,
    /// More arguments for the session's Lisp, as typed in a shell.
    pub args: String,
    /// Environment variables for every Lisp the project runs.
    pub env: Vec<EnvVar>,
    /// Without a debug level, Compile for debugging in Settings ▸ Lisp decides.
    pub levels: Levels,
    pub break_on: BreakOn,
    /// The most frames the debugger shows; 0 is ZParen's own limit.
    pub frames: u32,
    pub build: BuildOptions,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, TS, PartialEq, Hash)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct EnvVar {
    pub name: String,
    pub value: String,
}

/// The conditions that stop code run in the REPL where they are signaled, even handled ones.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, TS, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BreakOn {
    #[default]
    Nothing,
    Warnings,
    Errors,
    Both,
}

impl BreakOn {
    /// The type for `*break-on-signals*`. A style warning comes with every redefinition, so it does not stop.
    pub fn lisp_type(self) -> &'static str {
        match self {
            BreakOn::Nothing => "cl:nil",
            BreakOn::Warnings => "(cl:and cl:warning (cl:not cl:style-warning))",
            BreakOn::Errors => "cl:error",
            BreakOn::Both => "(cl:or cl:error (cl:and cl:warning (cl:not cl:style-warning)))",
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, TS, PartialEq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct BuildOptions {
    pub levels: Levels,
    /// More arguments for the Lisp that builds, as typed in a shell.
    pub args: String,
}

/// Every profile, the open project's choice, and whether the running Lisp
/// started with other options than its next start will use.
#[derive(Debug, Clone, Serialize, TS, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ProfilesInfo {
    pub presets: Vec<LispProfile>,
    pub own: Vec<LispProfile>,
    pub chosen: String,
    pub restart: bool,
}

/// The profiles that come with ZParen. They cannot be changed, only copied.
pub fn presets() -> Vec<LispProfile> {
    vec![
        LispProfile { name: DEFAULT.into(), ..LispProfile::default() },
        LispProfile {
            name: "Fast".into(),
            levels: Levels { debug: Some(1), speed: Some(2), safety: None },
            ..LispProfile::default()
        },
    ]
}

/// The user's own profiles and each project's choice, saved in the data folder.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Store {
    profiles: Vec<LispProfile>,
    /// By the project's root; empty for a Lisp without a project.
    chosen: BTreeMap<String, String>,
}

impl Store {
    /// A file that cannot be read is an error, so that a save does not replace it.
    pub fn load(data_dir: &Path) -> Result<Store, String> {
        let path = data_dir.join(FILE);
        match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| format!("{} is not a list of profiles: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    fn write(&self, data_dir: &Path) -> Result<(), String> {
        let path = data_dir.join(FILE);
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(data_dir)
            .and_then(|_| std::fs::write(&tmp, json))
            .and_then(|_| std::fs::rename(&tmp, &path))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    fn all(&self) -> impl Iterator<Item = LispProfile> {
        presets().into_iter().chain(self.profiles.clone())
    }

    /// The profile of the project at `root`. A name that is gone means the default.
    pub fn chosen(&self, root: &str) -> LispProfile {
        let name = self.chosen.get(root).map_or(DEFAULT, String::as_str);
        self.all().find(|p| p.name == name).unwrap_or_else(|| presets().remove(0))
    }

    pub fn info(&self, root: &str, restart: bool) -> ProfilesInfo {
        ProfilesInfo { presets: presets(), own: self.profiles.clone(), chosen: self.chosen(root).name, restart }
    }

    /// Adds PROFILE, or puts it in place of the one named WAS. A project that chose WAS keeps it under its new name.
    pub fn save(data_dir: &Path, was: Option<&str>, mut profile: LispProfile) -> Result<(), String> {
        let mut store = Store::load(data_dir)?;
        profile.name = profile.name.trim().to_string();
        profile.env.retain(|v| !(v.name.trim().is_empty() && v.value.is_empty()));
        check(&profile)?;
        if store.all().any(|p| Some(p.name.as_str()) != was && p.name.to_lowercase() == profile.name.to_lowercase()) {
            return Err(format!("There is a profile named {} already.", profile.name));
        }
        match was {
            None => store.profiles.push(profile),
            Some(was) => {
                let at = store.profiles.iter().position(|p| p.name == was).ok_or_else(|| format!("{was} is not one of your profiles."))?;
                for name in store.chosen.values_mut().filter(|n| *n == was) {
                    name.clone_from(&profile.name);
                }
                store.profiles[at] = profile;
            }
        }
        store.write(data_dir)
    }

    /// Deletes a profile of the user's. The projects that chose it get the default.
    pub fn delete(data_dir: &Path, name: &str) -> Result<(), String> {
        let mut store = Store::load(data_dir)?;
        let before = store.profiles.len();
        store.profiles.retain(|p| p.name != name);
        if store.profiles.len() == before {
            return Err(format!("{name} is not one of your profiles."));
        }
        store.chosen.retain(|_, n| n != name);
        store.write(data_dir)
    }

    pub fn choose(data_dir: &Path, root: &str, name: &str) -> Result<(), String> {
        let mut store = Store::load(data_dir)?;
        if !store.all().any(|p| p.name == name) {
            return Err(format!("There is no profile named {name}."));
        }
        if name == DEFAULT {
            store.chosen.remove(root);
        } else {
            store.chosen.insert(root.into(), name.into());
        }
        store.write(data_dir)
    }
}

fn check(p: &LispProfile) -> Result<(), String> {
    if p.name.is_empty() {
        return Err("A profile needs a name.".into());
    }
    let program = p.program.trim();
    if !program.is_empty() {
        if p.lisp.is_none() {
            return Err("Choose the Lisp that the program is.".into());
        }
        if !Path::new(program).is_file() {
            return Err(format!("There is no program at {program}."));
        }
    }
    for l in [&p.levels, &p.build.levels] {
        if [l.debug, l.speed, l.safety].into_iter().flatten().any(|n| n > 3) {
            return Err("A compiler level is a number from 0 to 3.".into());
        }
    }
    for v in &p.env {
        if v.name.is_empty() || v.name.contains(['=', '\0']) || v.name.contains(char::is_whitespace) || v.value.contains('\0') {
            return Err(format!("“{}” cannot be the name of an environment variable.", v.name));
        }
    }
    split_args(&p.args)?;
    split_args(&p.build.args)?;
    Ok(())
}

/// The words of a command line. Quotes and backslashes keep spaces, as in a
/// shell; nothing is expanded.
pub fn split_args(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => words.extend(word.take()),
            '\'' | '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next() {
                        None => return Err(format!("A {c} in the arguments is not closed.")),
                        Some(q) if q == c => break,
                        Some('\\') if c == '"' => match chars.next() {
                            Some(e @ ('"' | '\\')) => w.push(e),
                            Some(e) => w.extend(['\\', e]),
                            None => {}
                        },
                        Some(q) => w.push(q),
                    }
                }
            }
            '\\' => word.get_or_insert_default().extend(chars.next()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

impl LispProfile {
    /// Puts the profile's options for a session over those of Settings ▸ Lisp in CFG.
    pub fn apply(self, cfg: &mut SessionConfig) {
        if let Some(lisp) = self.lisp {
            cfg.runtime = lisp.runtime();
            let program = PathBuf::from(self.program.trim());
            if !program.as_os_str().is_empty() {
                match lisp {
                    CommonLisp::Sbcl => {
                        cfg.sbcl = program;
                        cfg.sbcl_home = None;
                        cfg.avoided_sbcl = None;
                    }
                    CommonLisp::Ccl => cfg.ccl = program,
                    CommonLisp::Ecl => cfg.ecl = program,
                }
            }
        }
        if self.heap_mb > 0 {
            cfg.dynamic_space_mb = Some(self.heap_mb);
        }
        cfg.load_userinit = self.load_userinit.unwrap_or(cfg.load_userinit);
        cfg.args = split_args(&self.args).unwrap_or_default();
        cfg.env = self.env.into_iter().map(|v| (v.name, v.value)).collect();
        if let Some(debug) = self.levels.debug {
            cfg.debug_code = debug == 3;
        }
        cfg.levels = self.levels;
        // At 3 it is what DEBUG_CODE does, so both share their fasls.
        cfg.levels.debug = cfg.levels.debug.filter(|&n| n < 3);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("zparen-profiles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn named(name: &str) -> LispProfile {
        LispProfile { name: name.into(), ..LispProfile::default() }
    }

    #[test]
    fn a_project_keeps_its_choice_when_the_profile_is_renamed_and_loses_it_when_it_is_deleted() {
        let d = dir("choice");
        let chosen = |root: &str| Store::load(&d).unwrap().chosen(root).name;
        assert_eq!(chosen("/a"), DEFAULT);
        Store::save(&d, None, named(" Tight ")).unwrap();
        Store::choose(&d, "/a", "Tight").unwrap();
        Store::choose(&d, "/b", "Fast").unwrap();
        assert_eq!((chosen("/a").as_str(), chosen("/b").as_str(), chosen("/c").as_str()), ("Tight", "Fast", DEFAULT));
        Store::save(&d, Some("Tight"), named("Tighter")).unwrap();
        assert_eq!(chosen("/a"), "Tighter");
        Store::delete(&d, "Tighter").unwrap();
        assert_eq!((chosen("/a").as_str(), chosen("/b").as_str()), (DEFAULT, "Fast"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn presets_stay_and_names_are_one_of_a_kind() {
        let d = dir("names");
        Store::save(&d, None, named("Mine")).unwrap();
        assert!(Store::save(&d, None, named("mine")).unwrap_err().contains("already"));
        assert!(Store::save(&d, None, named("fast")).unwrap_err().contains("already"));
        assert!(Store::save(&d, Some("Fast"), named("Faster")).is_err());
        assert!(Store::delete(&d, "Fast").is_err());
        assert!(Store::save(&d, None, named("  ")).is_err());
        assert!(Store::choose(&d, "/a", "Nothing").is_err());
        Store::save(&d, Some("Mine"), LispProfile { heap_mb: 2048, ..named("Mine") }).unwrap();
        assert_eq!(Store::load(&d).unwrap().info("/a", false).own, [LispProfile { heap_mb: 2048, ..named("Mine") }]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_replaced() {
        let d = dir("broken");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(FILE), "{ \"profiles\": [").unwrap();
        assert!(Store::save(&d, None, named("Mine")).is_err());
        assert_eq!(std::fs::read_to_string(d.join(FILE)).unwrap(), "{ \"profiles\": [");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn wrong_values_are_refused() {
        let bad = |p: LispProfile| check(&p).is_err();
        let var = |name: &str| LispProfile { env: vec![EnvVar { name: name.into(), value: "1".into() }], ..named("x") };
        assert!(bad(var("")) && bad(var("A=B")) && bad(var("A B")) && !bad(var("A_B")));
        let program = |lisp, program: &str| LispProfile { lisp, program: program.into(), ..named("x") };
        assert!(bad(program(Some(CommonLisp::Ecl), "/no/such/ecl")) && !bad(program(Some(CommonLisp::Ecl), "/bin/sh")));
        assert!(bad(program(None, "/bin/sh")), "nobody knows which Lisp it is");
        assert!(bad(LispProfile { levels: Levels { speed: Some(4), ..Levels::default() }, ..named("x") }));
        assert!(bad(LispProfile { args: "--eval '(foo".into(), ..named("x") }));
    }

    #[test]
    fn arguments_split_as_in_a_shell() {
        let split = |s: &str| split_args(s).unwrap();
        assert_eq!(split("  --control-stack-size 8MB\n--merge-core-pages "), ["--control-stack-size", "8MB", "--merge-core-pages"]);
        assert_eq!(split(r#"--eval '(print "a b")' "" a\ b "x\"y\n""#), ["--eval", r#"(print "a b")"#, "", "a b", r#"x"y\n"#]);
        assert!(split("").is_empty());
    }
}
