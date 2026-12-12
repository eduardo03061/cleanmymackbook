use std::cmp::Reverse;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::junk::{Category, Item, explain};
use crate::safe;

const MB: u64 = 1024 * 1024;
const BIG: u64 = 500 * MB;
const OLD: u64 = 100 * MB;
const OLD_AGE: Duration = Duration::from_secs(180 * 24 * 3600);
const INSTALLERS: [&str; 4] = ["dmg", "pkg", "iso", "xip"];

pub fn scan(home: &Path) -> Vec<Category> {
    scan_with(home, BIG, OLD, SystemTime::now())
}

/// Cada archivo cae en una sola categoría: instalador, viejo o grande, en ese orden.
fn scan_with(home: &Path, big: u64, old: u64, now: SystemTime) -> Vec<Category> {
    let downloads = home.join("Downloads");
    let mut cats = vec![
        cat("Instaladores en Descargas"),
        cat("Sin abrir hace 6 meses"),
        cat("Más de 500 MB"),
    ];
    for root in safe::large_roots(home) {
        let mut files = Vec::new();
        match std::fs::read_dir(&root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                let mut c = cat(root_name(&root));
                c.note = explain(&e);
                cats.push(c);
                continue;
            }
            Ok(_) => walk(&root, &mut files),
        }
        for (path, meta) in files {
            // Bloques en disco, no tamaño lógico: un archivo de iCloud sin descargar no libera nada.
            let bytes = meta.blocks() * 512;
            let used = [meta.modified(), meta.accessed()].into_iter().flatten().max();
            let stale = used.is_some_and(|t| now.duration_since(t).unwrap_or_default() > OLD_AGE);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            let slot = if root == downloads && INSTALLERS.contains(&ext.as_str()) {
                0
            } else if stale && bytes >= old {
                1
            } else if bytes >= big {
                2
            } else {
                continue;
            };
            let label = path.strip_prefix(home).unwrap_or(&path).display().to_string();
            cats[slot].items.push(Item { label, path, bytes, error: None, checked: false });
        }
    }
    cats.retain(|c| !c.items.is_empty() || !c.note.is_empty());
    for c in &mut cats {
        c.items.sort_by_key(|i| Reverse(i.bytes));
    }
    cats
}

fn cat(name: &'static str) -> Category {
    Category { name, items: Vec::new(), note: String::new() }
}

fn root_name(root: &Path) -> &'static str {
    match root.file_name().and_then(|n| n.to_str()) {
        Some("Downloads") => "Descargas",
        Some("Desktop") => "Escritorio",
        Some("Documents") => "Documentos",
        _ => "Películas",
    }
}

/// Archivos normales bajo `dir`. No sigue symlinks ni entra en ocultos ni en paquetes.
fn walk(dir: &Path, out: &mut Vec<(PathBuf, std::fs::Metadata)>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_file() {
            out.push((entry.path(), meta));
        } else if meta.is_dir() && !name.contains('.') {
            // shortcut: una carpeta con punto se trata como paquete (.photoslibrary, .fcpbundle, .app),
            // así no se rompen por dentro; usar NSWorkspace.isFilePackage si se pierden carpetas normales.
            walk(&entry.path(), out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File, FileTimes};

    #[test]
    fn sorts_files_into_one_category_and_skips_packages() {
        let home = std::env::temp_dir().join(format!("cmm-large-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let year_ago = SystemTime::now() - Duration::from_secs(365 * 24 * 3600);
        for (path, size, old) in [
            ("Downloads/setup.dmg", 1_000, false),
            ("Documents/video.mov", 200_000, false),
            ("Documents/sub/viejo.bin", 60_000, true),
            ("Desktop/nota.txt", 1_000, true),
            ("Documents/Fotos.photoslibrary/master.heic", 200_000, false),
            ("Documents/.git/pack", 200_000, false),
        ] {
            let path = home.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, vec![1u8; size]).unwrap();
            if old {
                let times = FileTimes::new().set_accessed(year_ago).set_modified(year_ago);
                File::options().write(true).open(&path).unwrap().set_times(times).unwrap();
            }
        }
        std::os::unix::fs::symlink(home.join("Documents/video.mov"), home.join("Desktop/enlace.mov")).unwrap();

        let cats = scan_with(&home, 100_000, 50_000, SystemTime::now());
        let got: Vec<_> = cats
            .iter()
            .map(|c| (c.name, c.items.iter().map(|i| (i.label.as_str(), i.checked)).collect::<Vec<_>>()))
            .collect();
        assert_eq!(
            got,
            [
                ("Instaladores en Descargas", vec![("Downloads/setup.dmg", false)]),
                ("Sin abrir hace 6 meses", vec![("Documents/sub/viejo.bin", false)]),
                ("Más de 500 MB", vec![("Documents/video.mov", false)]),
            ]
        );
        let _ = fs::remove_dir_all(&home);
    }
}
