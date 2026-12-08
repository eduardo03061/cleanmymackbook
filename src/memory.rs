use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::safe;

pub struct MemApp {
    pub name: String,
    pub rss_bytes: u64,
}

pub fn scan(home: &Path) -> Result<Vec<MemApp>, String> {
    let output = std::process::Command::new("ps")
        .args(["-axo", "rss=,pid=,command="])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut totals: BTreeMap<PathBuf, u64> = BTreeMap::new();
    for line in text.lines() {
        let Some((rss_kb, cmd)) = parse_ps_line(line) else {
            continue;
        };
        let Some(bundle) = app_bundle(cmd) else {
            continue;
        };
        if !safe::is_user_app(home, &bundle) {
            continue;
        }
        *totals.entry(bundle).or_insert(0) += rss_kb.saturating_mul(1024);
    }
    let mut apps: Vec<_> = totals
        .into_iter()
        .map(|(app_path, rss_bytes)| {
            let name = app_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("app")
                .trim_end_matches(".app")
                .to_string();
            MemApp { name, rss_bytes }
        })
        .collect();
    apps.sort_by(|a, b| b.rss_bytes.cmp(&a.rss_bytes));
    Ok(apps)
}

pub fn quit(app_name: &str) -> Result<(), String> {
    if app_name.is_empty()
        || app_name.contains(['"', '\\', '\n', '\r', '\0'])
        || app_name.contains('/')
    {
        return Err("nombre no válido".into());
    }
    let script = format!("tell application \"{app_name}\" to quit");
    let output = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if err.is_empty() {
            "no se pudo cerrar".into()
        } else {
            err
        })
    }
}

fn parse_ps_line(line: &str) -> Option<(u64, &str)> {
    let line = line.trim();
    let (rss, rest) = line.split_once(char::is_whitespace)?;
    let rss = rss.parse().ok()?;
    let rest = rest.trim_start();
    let (_, cmd) = rest.split_once(char::is_whitespace)?;
    let cmd = cmd.trim();
    if cmd.is_empty() { None } else { Some((rss, cmd)) }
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
        let (rss, cmd) = parse_ps_line("  2048 99 /Applications/Slack.app/Contents/MacOS/Slack").unwrap();
        assert_eq!(rss, 2048);
        assert_eq!(
            app_bundle(cmd).unwrap(),
            PathBuf::from("/Applications/Slack.app")
        );
        assert!(app_bundle("/usr/libexec/trustd").is_none());
    }
}
