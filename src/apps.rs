use std::path::{Path, PathBuf};

use crate::junk::dir_size;
use crate::safe;

pub struct Leftover {
    pub path: PathBuf,
    pub bytes: u64,
    pub checked: bool,
}

pub struct AppEntry {
    pub name: String,
    pub bundle_id: String,
    /// Nombre de carpeta exacto (CFBundleName, o el del .app si no hay).
    pub match_name: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub checked: bool,
    pub leftovers: Vec<Leftover>,
}

pub struct Uninstall {
    pub bundle_path: Option<PathBuf>,
    pub bundle_id: String,
    pub match_name: String,
    pub leftovers: Vec<PathBuf>,
}

pub fn scan(home: &Path) -> Vec<AppEntry> {
    let mut apps = Vec::new();
    collect(&PathBuf::from("/Applications"), home, &mut apps);
    collect(&home.join("Applications"), home, &mut apps);
    apps.sort_by_key(|app| std::cmp::Reverse(app.bytes));
    apps
}

pub fn leftover_paths(home: &Path, bundle_id: &str, bundle_name: &str) -> Vec<PathBuf> {
    let lib = home.join("Library");
    let mut candidates = Vec::new();
    for name in [bundle_id, bundle_name] {
        for dir in [
            "Application Support",
            "Caches",
            "Preferences",
            "Containers",
            "Logs",
            "Saved Application State",
            "HTTPStorages",
            "WebKit",
        ] {
            if let Some(path) = named_child(&lib.join(dir), name) {
                candidates.push(path);
            }
        }
        if let Some(path) = named_child(&lib.join("Preferences"), &format!("{name}.plist")) {
            candidates.push(path);
        }
        if let Some(path) = named_child(
            &lib.join("Saved Application State"),
            &format!("{name}.savedState"),
        ) {
            candidates.push(path);
        }
    }
    if !bundle_id.is_empty() && !unsafe_name(bundle_id) {
        let agents = lib.join("LaunchAgents");
        if let Ok(rd) = std::fs::read_dir(&agents) {
            for entry in rd.flatten() {
                let file_name = entry.file_name();
                let file_name = file_name.to_string_lossy();
                if agent_matches(&file_name, bundle_id) {
                    candidates.push(entry.path());
                }
            }
        }
    }
    candidates.sort();
    candidates.dedup();
    candidates.retain(|path| path.starts_with(&lib) && path != &lib && !safe::has_parent_dir(path) && path.exists());
    candidates
}

pub fn trash_uninstalls(home: &Path, items: &[Uninstall]) -> Vec<String> {
    let mut errors = Vec::new();
    let exe = std::env::current_exe().ok();
    for item in items {
        // Si la app no se va, sus datos tampoco.
        if let Some(path) = &item.bundle_path {
            if exe.as_ref().is_some_and(|exe| exe.starts_with(path)) {
                errors.push("no borro la app que está en ejecución".into());
                continue;
            } else if !safe::is_user_app(home, path) {
                errors.push(format!("ruta no permitida: {}", path.display()));
                continue;
            } else if let Err(e) = trash_one(path) {
                errors.push(format!("{}: {e}", path.display()));
                continue;
            }
        }
        let allowed = leftover_paths(home, &item.bundle_id, &item.match_name);
        for path in &item.leftovers {
            if !allowed.iter().any(|candidate| candidate == path) {
                errors.push(format!("resto no permitido: {}", path.display()));
                continue;
            }
            if let Err(e) = trash_one(path) {
                errors.push(format!("{}: {e}", path.display()));
            }
        }
    }
    errors
}

fn trash_one(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() {
        return Err("es un symlink".into());
    }
    trash::delete(path).map_err(|e| e.to_string())
}

fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

fn collect(dir: &Path, home: &Path, out: &mut Vec<AppEntry>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(".app") {
            if safe::is_user_app(home, &path) {
                out.push(load_app(home, path));
            }
            continue;
        }
        // Un nivel más: Utilities y similares. No entramos en bundles.
        if !meta.is_dir() || name.starts_with('.') {
            continue;
        }
        let Ok(inner) = std::fs::read_dir(&path) else {
            continue;
        };
        for child in inner.flatten() {
            let child_path = child.path();
            let child_name = child.file_name().to_string_lossy().into_owned();
            if child_name.ends_with(".app")
                && safe::is_user_app(home, &child_path)
                && !is_symlink(&child_path)
            {
                out.push(load_app(home, child_path));
            }
        }
    }
}

fn load_app(home: &Path, path: PathBuf) -> AppEntry {
    let folder = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .trim_end_matches(".app")
        .to_string();
    let (bundle_id, bundle_name) = read_plist(&path.join("Contents/Info.plist")).unwrap_or_default();
    let match_name = if bundle_name.is_empty() {
        folder.clone()
    } else {
        bundle_name.clone()
    };
    let name = if bundle_name.is_empty() { folder } else { bundle_name };
    let leftovers = leftover_paths(home, &bundle_id, &match_name)
        .into_iter()
        .filter(|leftover| leftover != &path)
        .map(|leftover| Leftover {
            bytes: dir_size(&leftover),
            path: leftover,
            checked: true,
        })
        .collect();
    AppEntry {
        name,
        bundle_id,
        match_name,
        bytes: dir_size(&path),
        path,
        checked: false,
        leftovers,
    }
}

pub fn read_plist(path: &Path) -> Option<(String, String)> {
    let value = plist::Value::from_file(path).ok()?;
    let dict = value.as_dictionary()?;
    let id = dict
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string();
    let name = dict
        .get("CFBundleName")
        .and_then(|v| v.as_string())
        .unwrap_or("")
        .to_string();
    Some((id, name))
}

fn named_child(dir: &Path, name: &str) -> Option<PathBuf> {
    if unsafe_name(name) {
        return None;
    }
    Some(dir.join(name))
}

fn agent_matches(file_name: &str, bundle_id: &str) -> bool {
    let stem = file_name.strip_suffix(".plist").unwrap_or(file_name);
    stem == bundle_id || stem.starts_with(&format!("{bundle_id}."))
}

fn unsafe_name(name: &str) -> bool {
    name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || name.contains('\0')
        || name.contains('\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_uninstall_keeps_leftovers() {
        let home = std::env::temp_dir().join(format!("cmm-uninstall-{}", std::process::id()));
        let prefs = home.join("Library/Preferences/com.test.cmm.plist");
        std::fs::create_dir_all(prefs.parent().unwrap()).unwrap();
        std::fs::write(&prefs, "x").unwrap();
        // Una ruta no permitida y una permitida que no existe: las dos fallan sin tocar nada.
        for app in ["/nope/Cmm.app".into(), PathBuf::from("/Applications/cmm-no-existe.app")] {
            let item = Uninstall {
                bundle_path: Some(app),
                bundle_id: "com.test.cmm".into(),
                match_name: "cmm-test".into(),
                leftovers: vec![prefs.clone()],
            };
            assert_eq!(trash_uninstalls(&home, &[item]).len(), 1);
            assert!(prefs.exists());
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn leftovers_stay_on_the_allowlist() {
        let id = std::process::id();
        let home = std::env::temp_dir().join(format!("cmm-left-{id}"));
        let _ = std::fs::remove_dir_all(&home);
        let lib = home.join("Library");
        for dir in [
            "Application Support/com.foo.app",
            "Application Support/Foo",
            "Application Support/Other",
            "Caches/com.foo.app",
            "Containers/com.foo.app",
            "Logs/Foo",
            "WebKit/com.foo.app",
            "HTTPStorages/com.foo.app",
            "LaunchAgents",
            "Saved Application State",
            "Preferences",
        ] {
            std::fs::create_dir_all(lib.join(dir)).unwrap();
        }
        std::fs::write(lib.join("Preferences/com.foo.app.plist"), b"").unwrap();
        std::fs::write(lib.join("Preferences/com.other.plist"), b"").unwrap();
        std::fs::write(lib.join("Saved Application State/com.foo.app.savedState"), b"").unwrap();
        std::fs::write(lib.join("LaunchAgents/com.foo.app.plist"), b"").unwrap();
        std::fs::write(lib.join("LaunchAgents/com.foo.application.plist"), b"").unwrap();
        std::fs::write(lib.join("LaunchAgents/com.bar.plist"), b"").unwrap();

        let found = leftover_paths(&home, "com.foo.app", "Foo");
        let has = |suffix: &str| found.iter().any(|p| p.ends_with(suffix));
        assert!(has("Application Support/com.foo.app"));
        assert!(has("Application Support/Foo"));
        assert!(has("Caches/com.foo.app"));
        assert!(has("Preferences/com.foo.app.plist"));
        assert!(has("LaunchAgents/com.foo.app.plist"));
        assert!(has("Saved Application State/com.foo.app.savedState"));
        assert!(!has("Application Support/Other"));
        assert!(!has("Preferences/com.other.plist"));
        assert!(!has("LaunchAgents/com.bar.plist"));
        assert!(!has("LaunchAgents/com.foo.application.plist"));
        assert!(!found.iter().any(|p| p == &lib));
        let _ = std::fs::remove_dir_all(&home);
    }
}
