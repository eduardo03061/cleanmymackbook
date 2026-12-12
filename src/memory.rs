use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::safe;

pub struct MemApp {
    pub name: String,
    /// Igual que "Memoria" en Monitor de Actividad: ya incluye la comprimida.
    pub bytes: u64,
    pub compressed: u64,
}

pub struct MemScan {
    pub apps: Vec<MemApp>,
    pub total: u64,
    /// Lo que usan apps y sistema sin comprimir: el resto del total.
    pub used: u64,
    pub compressed: u64,
    pub cached: u64,
    pub free: u64,
    /// `kern.memorystatus_vm_pressure_level`: 1 normal, 2 advertencia, 4 crítica.
    pub pressure: u32,
}

pub fn scan(home: &Path) -> Result<MemScan, String> {
    let vm = run("vm_stat", &[])?;
    let pages = |key| vm_bytes(&vm, key).ok_or("no se pudo leer vm_stat");
    let compressed = pages("Pages occupied by compressor")?;
    let cached = pages("File-backed pages")? + pages("Pages purgeable")?;
    let free = pages("Pages free")?;
    let total: u64 = run("sysctl", &["-n", "hw.memsize"])?
        .trim()
        .parse()
        .map_err(|_| "no se pudo leer la RAM total")?;
    let used = total.saturating_sub(compressed + cached + free);
    let pressure = run("sysctl", &["-n", "kern.memorystatus_vm_pressure_level"])
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(1);

    let top = run("top", &["-l", "1", "-stats", "pid,mem,cmprs"])?;
    let usage: BTreeMap<u32, (u64, u64)> = top.lines().filter_map(parse_top_line).collect();

    let ps = run("ps", &["-axo", "pid=,command="])?;
    let mut totals: BTreeMap<PathBuf, (u64, u64)> = BTreeMap::new();
    for line in ps.lines() {
        let Some((pid, cmd)) = parse_ps_line(line) else {
            continue;
        };
        let Some(bundle) = app_bundle(cmd) else {
            continue;
        };
        if !safe::is_user_app(home, &bundle) {
            continue;
        }
        let Some((bytes, compressed)) = usage.get(&pid) else {
            continue;
        };
        let total = totals.entry(bundle).or_default();
        total.0 += bytes;
        total.1 += compressed;
    }
    let mut apps: Vec<_> = totals
        .into_iter()
        .map(|(app_path, (bytes, compressed))| {
            let name = app_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("app")
                .trim_end_matches(".app")
                .to_string();
            MemApp { name, bytes, compressed }
        })
        .collect();
    apps.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    Ok(MemScan { apps, total, used, compressed, cached, free, pressure })
}

pub fn quit(app_name: &str) -> Result<(), String> {
    if app_name.is_empty()
        || app_name.contains(['"', '\\', '\n', '\r', '\0'])
        || app_name.contains('/')
    {
        return Err("nombre no válido".into());
    }
    let script = format!("tell application \"{app_name}\" to quit");
    run("osascript", &["-e", &script]).map(drop)
}

/// Vacía la caché de disco. `purge` necesita root: la primera vez macOS pide la contraseña
/// y se deja una regla de sudo solo para `/usr/sbin/purge`, así las siguientes no la piden.
pub fn purge() -> Result<(), String> {
    if run("sudo", &["-n", PURGE]).is_ok() {
        return Ok(());
    }
    let user = run("id", &["-un"]).unwrap_or_default();
    run("osascript", &["-e", &purge_script(user.trim())])
        .map(drop)
        .map_err(|e| if e.contains("(-128)") { "Cancelado.".into() } else { e })
}

const PURGE: &str = "/usr/sbin/purge";
const SUDOERS: &str = "/etc/sudoers.d/limpiador";

/// AppleScript que instala la regla (validada con visudo antes de copiarla) y corre purge.
fn purge_script(user: &str) -> String {
    let valid = !user.is_empty() && user.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    // Un nombre raro no entra en sudoers ni en el shell: solo se vacía la caché, sin recordar.
    let install = if valid {
        format!(
            "f=$(mktemp) && echo '{user} ALL=(root) NOPASSWD: {PURGE}' > $f && /usr/sbin/visudo -cqf $f \
             && install -m 0440 -o root -g wheel $f {SUDOERS}; rm -f $f; "
        )
    } else {
        String::new()
    };
    format!(
        "do shell script \"{install}{PURGE}\" with prompt \"Limpiador quiere vaciar la caché de disco. \
         Solo te pedirá la contraseña esta vez.\" with administrator privileges"
    )
}

/// (bundle id, nombre) de las apps de /Applications y ~/Applications en ejecución.
pub fn running_apps(home: &Path) -> Vec<(String, String)> {
    let Ok(ps) = run("ps", &["-axo", "pid=,command="]) else {
        return Vec::new();
    };
    let mut bundles: Vec<PathBuf> = ps
        .lines()
        .filter_map(parse_ps_line)
        .filter_map(|(_, cmd)| app_bundle(cmd))
        .filter(|bundle| safe::is_user_app(home, bundle))
        .collect();
    bundles.sort();
    bundles.dedup();
    bundles
        .iter()
        .filter_map(|bundle| crate::apps::read_plist(&bundle.join("Contents/Info.plist")))
        .collect()
}

/// Nombres de las apps en ejecución a las que pertenece alguna de estas carpetas.
/// Una carpeta es de una app si se llama como su bundle id (o empieza por `id.`) o como su nombre.
pub fn in_use<'a>(folders: impl IntoIterator<Item = &'a str>, running: &[(String, String)]) -> Vec<String> {
    let folders: Vec<String> = folders.into_iter().map(str::to_lowercase).collect();
    let mut names: Vec<String> = running
        .iter()
        .filter(|(id, name)| {
            let (id, name) = (id.to_lowercase(), name.to_lowercase());
            folders.iter().any(|f| {
                (!id.is_empty() && (*f == id || f.starts_with(&format!("{id}."))))
                    || (!name.is_empty() && *f == name)
            })
        })
        .map(|(id, name)| if name.is_empty() { id.clone() } else { name.clone() })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// (total, libre) del volumen de arranque. En APFS el libre es el del contenedor.
pub fn disk() -> Option<(u64, u64)> {
    parse_df(&run("df", &["-k", "/"]).ok()?)
}

fn parse_df(df: &str) -> Option<(u64, u64)> {
    let cols: Vec<&str> = df.lines().nth(1)?.split_whitespace().collect();
    let kb = |i: usize| cols.get(i)?.parse::<u64>().ok().map(|n| n * 1024);
    Some((kb(1)?, kb(3)?))
}

/// Selecciona el archivo en el Finder.
pub fn reveal(path: &Path) {
    let _ = std::process::Command::new("open").arg("-R").arg(path).spawn();
}

/// El `.app` que contiene este ejecutable; `None` desde `cargo run`.
pub fn own_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(Path::to_path_buf)
}

/// Abre Ajustes del Sistema en Privacidad y seguridad → Acceso total al disco.
/// macOS no deja que una app pida este permiso con un diálogo ni la añade sola a la
/// lista: hay que arrastrarla. Por eso también se muestra el `.app` en el Finder.
pub fn open_full_disk_access() {
    let url = "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";
    let _ = std::process::Command::new("open").arg(url).spawn();
    if let Some(app) = own_bundle() {
        reveal(&app);
    }
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new(cmd)
        .args(args)
        .output()
        .map_err(|e| format!("{cmd}: {e}"))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).into_owned());
    }
    let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Err(if err.is_empty() { format!("{cmd} falló") } else { err })
}

fn vm_bytes(vm: &str, key: &str) -> Option<u64> {
    let page: u64 = vm.split_once("page size of ")?.1.split(' ').next()?.parse().ok()?;
    let line = vm.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(':'))?;
    let pages: u64 = line.trim().trim_end_matches('.').parse().ok()?;
    Some(pages * page)
}

fn parse_top_line(line: &str) -> Option<(u32, (u64, u64))> {
    let mut cols = line.split_whitespace();
    let pid = cols.next()?.parse().ok()?;
    Some((pid, (top_bytes(cols.next()?)?, top_bytes(cols.next()?)?)))
}

/// `top` escribe "2984M", a veces con + o - al final si cambió.
fn top_bytes(text: &str) -> Option<u64> {
    let text = text.trim_end_matches(['+', '-']);
    let unit = 1 << (10 * "BKMGT".find(text.chars().last()?)?);
    Some(text[..text.len() - 1].parse::<u64>().ok()? * unit)
}

fn parse_ps_line(line: &str) -> Option<(u32, &str)> {
    let (pid, cmd) = line.trim().split_once(char::is_whitespace)?;
    Some((pid.parse().ok()?, cmd.trim_start()))
}

fn app_bundle(cmd: &str) -> Option<PathBuf> {
    let end = cmd.find(".app/").map(|i| i + 4).or_else(|| {
        cmd.ends_with(".app").then_some(cmd.len())
    })?;
    let path = &cmd[..end];
    if path.starts_with('/') {
        Some(PathBuf::from(path))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purge_script_only_remembers_safe_user_names() {
        let ok = purge_script("eduardo.h");
        assert!(ok.contains("echo 'eduardo.h ALL=(root) NOPASSWD: /usr/sbin/purge'"));
        assert!(ok.contains("visudo -cqf"));
        for bad in ["", "a b", "x'; rm -rf /", "ana\"", "ñ"] {
            let script = purge_script(bad);
            assert!(!script.contains("sudoers"), "{bad}");
            assert!(script.starts_with("do shell script \"/usr/sbin/purge\""), "{bad}");
        }
    }

    #[test]
    fn parses_ps_and_bundle() {
        let (pid, cmd) = parse_ps_line("  99 /Applications/Slack.app/Contents/MacOS/Slack").unwrap();
        assert_eq!(pid, 99);
        assert_eq!(
            app_bundle(cmd).unwrap(),
            PathBuf::from("/Applications/Slack.app")
        );
        assert!(app_bundle("/usr/libexec/trustd").is_none());
    }

    #[test]
    fn parses_top_and_vm_stat() {
        assert_eq!(parse_top_line("960    618M+ 16K  "), Some((960, (618 << 20, 16 << 10))));
        assert_eq!(parse_top_line("7 0B 0B"), Some((7, (0, 0))));
        assert_eq!(parse_top_line("PID    MEM   CMPRS"), None);
        assert_eq!(parse_top_line("2026/12/08 17:40:00"), None);
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:      20.\n";
        assert_eq!(vm_bytes(vm, "Pages free"), Some(20 * 16384));
        assert_eq!(vm_bytes(vm, "Pages purgeable"), None);
        let df = "Filesystem 1024-blocks Used Available Capacity iused ifree %iused Mounted on\n/dev/disk3s1s1 1000 10 700 2% 1 2 0% /\n";
        assert_eq!(parse_df(df), Some((1000 * 1024, 700 * 1024)));
        assert_eq!(parse_df("Filesystem\n"), None);
    }

    #[test]
    fn in_use_matches_id_prefix_and_name() {
        let running = [
            ("com.brave.Browser".to_string(), "Brave Browser".to_string()),
            ("com.apple.dt.Xcode".to_string(), "Xcode".to_string()),
            ("com.idle".to_string(), "Idle".to_string()),
        ];
        let folders = ["com.brave.Browser.helper", "Xcode", "com.idler", "Other"];
        assert_eq!(in_use(folders, &running), ["Brave Browser", "Xcode"]);
        assert!(in_use(["com.brave.browser"], &running) == ["Brave Browser"]);
        assert!(in_use(["anything"], &[]).is_empty());
    }
}
