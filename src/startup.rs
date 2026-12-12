use std::path::{Path, PathBuf};

use crate::junk::{Category, Item, explain};

pub const ADMIN: &str = "Solo con contraseña de administrador";

pub fn scan(home: &Path) -> Vec<Category> {
    let mut orphans = cat("Huérfanos");
    let mut mine = cat("Tus agentes");
    let mut system = cat("Del sistema");
    match agents(&home.join("Library/LaunchAgents")) {
        Ok(found) => {
            for (item, missing) in found {
                if missing { orphans.items.push(item) } else { mine.items.push(item) }
            }
        }
        Err(e) => mine.note = e,
    }
    for dir in ["/Library/LaunchAgents", "/Library/LaunchDaemons"] {
        let Ok(found) = agents(Path::new(dir)) else {
            continue;
        };
        for (mut item, missing) in found {
            if missing {
                item.label += " · huérfano";
            }
            item.error = Some(ADMIN.into());
            system.items.push(item);
        }
    }
    let mut cats = vec![orphans, mine, system];
    cats.retain(|c| !c.items.is_empty() || !c.note.is_empty());
    cats
}

fn cat(name: &'static str) -> Category {
    Category { name, items: Vec::new(), note: String::new() }
}

/// Cada `.plist` de `dir` como fila, y si el programa que lanza ya no existe.
fn agents(dir: &Path) -> Result<Vec<(Item, bool)>, String> {
    let rd = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(explain(&e)),
        Ok(rd) => rd,
    };
    let mut out: Vec<(Item, bool)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "plist") && !p.is_symlink())
        .map(|path| {
            let (label, program) = read_agent(&path);
            // Sin ruta absoluta (p. ej. "sh") no se puede saber: se asume que existe.
            let missing = program.as_ref().is_some_and(|p| p.is_absolute() && !p.exists());
            let shown = match program.as_ref().and_then(|p| p.file_name()) {
                Some(name) => format!("{label} · {}", name.to_string_lossy()),
                None => label,
            };
            (Item { label: shown, path, bytes: 0, error: None, checked: false }, missing)
        })
        .collect();
    out.sort_by(|a, b| a.0.label.to_lowercase().cmp(&b.0.label.to_lowercase()));
    Ok(out)
}

/// (`Label` o el nombre del archivo, `Program` o el primer `ProgramArguments`).
fn read_agent(path: &Path) -> (String, Option<PathBuf>) {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let Ok(value) = plist::Value::from_file(path) else {
        return (stem, None);
    };
    let Some(dict) = value.as_dictionary() else {
        return (stem, None);
    };
    let label = dict.get("Label").and_then(|v| v.as_string()).map_or(stem, str::to_string);
    let program = dict
        .get("Program")
        .and_then(|v| v.as_string())
        .or_else(|| dict.get("ProgramArguments")?.as_array()?.first()?.as_string())
        .map(PathBuf::from);
    (label, program)
}

/// Ajustes del Sistema → General → Ítems de inicio, donde están los de las apps modernas.
pub fn open_login_items() {
    let url = "x-apple.systempreferences:com.apple.LoginItems-Settings.extension";
    let _ = std::process::Command::new("open").arg(url).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_orphans_from_live_agents() {
        let home = std::env::temp_dir().join(format!("cmm-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let dir = home.join("Library/LaunchAgents");
        std::fs::create_dir_all(&dir).unwrap();
        let agent = |file: &str, label: &str, program: &str| {
            let mut dict = plist::Dictionary::new();
            dict.insert("Label".into(), label.into());
            dict.insert("ProgramArguments".into(), plist::Value::Array(vec![program.into(), "--x".into()]));
            plist::Value::Dictionary(dict).to_file_xml(dir.join(file)).unwrap();
        };
        agent("com.vivo.plist", "com.vivo", "/bin/ls");
        agent("com.muerto.plist", "com.muerto", "/Applications/NoExiste.app/Contents/MacOS/x");
        std::fs::write(dir.join("notas.txt"), "no es plist").unwrap();

        let cats = scan(&home);
        let mine: Vec<_> = cats
            .iter()
            .filter(|c| c.name != "Del sistema")
            .map(|c| (c.name, c.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>()))
            .collect();
        assert_eq!(mine, [("Huérfanos", vec!["com.muerto · x"]), ("Tus agentes", vec!["com.vivo · ls"])]);
        let _ = std::fs::remove_dir_all(&home);
    }
}
