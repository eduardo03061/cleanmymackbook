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
    Ok(MemScan { apps, total, used, compressed, cached, free })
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

/// Vacía la caché de disco. `purge` necesita root: macOS pide la contraseña.
pub fn purge() -> Result<(), String> {
    run("osascript", &["-e", PURGE_SCRIPT])
        .map(drop)
        .map_err(|e| if e.contains("(-128)") { "Cancelado.".into() } else { e })
}

const PURGE_SCRIPT: &str = "do shell script \"/usr/sbin/purge\" with prompt \"Limpiador quiere vaciar la caché de disco.\" with administrator privileges";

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
    }
}
