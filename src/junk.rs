use std::cmp::Reverse;
use std::path::{Path, PathBuf};

use crate::safe;

pub const NO_ACCESS: &str = "Falta Acceso total al disco";

/// EPERM es la privacidad de macOS; EACCES (permisos normales) no se arregla con ese ajuste.
pub fn explain(e: &std::io::Error) -> String {
    if e.raw_os_error() == Some(1) { NO_ACCESS.into() } else { e.to_string() }
}

pub struct Item {
    pub label: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub error: Option<String>,
    pub checked: bool,
}

pub struct Category {
    pub name: &'static str,
    pub items: Vec<Item>,
    pub note: String,
}

pub fn scan(home: &Path) -> Vec<Category> {
    let mut cats = vec![
        children("Cachés", &home.join("Library/Caches")),
        children("Registros", &home.join("Library/Logs")),
        children("Papelera", &home.join(".Trash")),
        children(
            "Xcode DerivedData",
            &home.join("Library/Developer/Xcode/DerivedData"),
        ),
        // Se regeneran al conectar el dispositivo o abrir el simulador.
        children(
            "Xcode iOS DeviceSupport",
            &home.join("Library/Developer/Xcode/iOS DeviceSupport"),
        ),
        children(
            "Cachés del simulador",
            &home.join("Library/Developer/CoreSimulator/Caches"),
        ),
        children("Cargo registry", &home.join(".cargo/registry/cache")),
        children("Cargo git", &home.join(".cargo/git")),
        single("npm", &home.join(".npm/_cacache")),
        firefox(home),
    ];
    cats.retain(|c| !c.items.is_empty() || !c.note.is_empty());
    for cat in &mut cats {
        cat.items.sort_by_key(|i| Reverse(i.bytes));
    }
    cats.sort_by_key(|c| Reverse(c.items.iter().map(|i| i.bytes).sum::<u64>()));
    cats
}

/// Suma archivos sin seguir symlinks. Lo que no se puede leer cuenta como 0.
pub fn dir_size(path: &Path) -> u64 {
    measure(path).0
}

fn measure(path: &Path) -> (u64, Option<String>) {
    fn walk(path: &Path, total: &mut u64, error: &mut Option<String>) {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) => {
                error.get_or_insert(explain(&e));
                return;
            }
        };
        if meta.file_type().is_symlink() {
            return;
        }
        if meta.is_file() {
            *total += meta.len();
            return;
        }
        if !meta.is_dir() {
            return;
        }
        let rd = match std::fs::read_dir(path) {
            Ok(rd) => rd,
            Err(e) => {
                error.get_or_insert(explain(&e));
                return;
            }
        };
        for entry in rd.flatten() {
            walk(&entry.path(), total, error);
        }
    }
    let mut total = 0;
    let mut error = None;
    walk(path, &mut total, &mut error);
    (total, error)
}

/// `allowed` es la lista blanca de la pestaña que pide borrar.
pub fn trash_paths(home: &Path, paths: &[PathBuf], allowed: fn(&Path, &Path) -> bool) -> Vec<String> {
    let mut errors = Vec::new();
    for path in paths {
        if !allowed(home, path) {
            errors.push(format!("ruta no permitida: {}", path.display()));
            continue;
        }
        let meta = match std::fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) => {
                errors.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        if meta.file_type().is_symlink() {
            errors.push(format!("no sigo el symlink {}", path.display()));
            continue;
        }
        // Ya está en la papelera; Finder no la vuelve a mover.
        let result = if safe::is_in_trash(home, path) {
            remove_path(path)
        } else {
            trash::delete(path).map_err(|e| e.to_string())
        };
        if let Err(e) = result {
            errors.push(format!("{}: {e}", path.display()));
        }
    }
    errors
}

fn remove_path(path: &Path) -> Result<(), String> {
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if meta.is_dir() {
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())
    } else {
        std::fs::remove_file(path).map_err(|e| e.to_string())
    }
}

fn children(name: &'static str, root: &Path) -> Category {
    let mut items = Vec::new();
    let note = match std::fs::read_dir(root) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => explain(&e),
        Ok(rd) => {
            let mut entries: Vec<_> = rd.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                push_item(&mut items, entry.file_name().to_string_lossy().into_owned(), entry.path());
            }
            String::new()
        }
    };
    Category { name, items, note }
}

fn single(name: &'static str, path: &Path) -> Category {
    let mut items = Vec::new();
    if path.exists() {
        push_item(&mut items, name.to_string(), path.to_path_buf());
    }
    Category {
        name,
        items,
        note: String::new(),
    }
}

fn firefox(home: &Path) -> Category {
    let profiles = home.join("Library/Application Support/Firefox/Profiles");
    let mut items = Vec::new();
    let note = match std::fs::read_dir(&profiles) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => explain(&e),
        Ok(rd) => {
            for entry in rd.flatten() {
                let cache = entry.path().join("cache2");
                if cache.is_dir() {
                    let label = format!("{}/cache2", entry.file_name().to_string_lossy());
                    push_item(&mut items, label, cache);
                }
            }
            String::new()
        }
    };
    Category {
        name: "Caché de Firefox",
        items,
        note,
    }
}

fn push_item(items: &mut Vec<Item>, label: String, path: PathBuf) {
    let meta = match std::fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) => {
            items.push(Item {
                label,
                path,
                bytes: 0,
                error: Some(explain(&e)),
                checked: false,
            });
            return;
        }
    };
    if meta.file_type().is_symlink() {
        return;
    }
    let (bytes, error) = measure(&path);
    if bytes == 0 && error.is_none() {
        return;
    }
    // Nada sale marcado: el usuario elige qué borrar.
    items.push(Item {
        label,
        path,
        bytes,
        error,
        checked: false,
    });
}

pub fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_sorts_by_size_and_leaves_everything_unchecked() {
        let home = std::env::temp_dir().join(format!("cmm-scan-{}", std::process::id()));
        for (path, size) in [("Library/Caches/a", 1), ("Library/Caches/b", 9), (".Trash/c", 50)] {
            let path = home.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, vec![0u8; size]).unwrap();
        }
        let cats = scan(&home);
        let items: Vec<_> = cats.iter().flat_map(|c| &c.items).map(|i| (i.label.as_str(), i.checked)).collect();
        assert_eq!(items, [("c", false), ("b", false), ("a", false)]);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn dir_size_skips_symlinks() {
        let id = std::process::id();
        let root = std::env::temp_dir().join(format!("cmm-size-{id}"));
        let outside = std::env::temp_dir().join(format!("cmm-size-out-{id}"));
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outside);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::write(root.join("sub/a.txt"), "1234").unwrap();
        std::fs::write(&outside, vec![0u8; 10_000]).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
        assert_eq!(dir_size(&root), 4);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_file(&outside);
    }
}
