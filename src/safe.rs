use std::path::{Component, Path, PathBuf};

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn has_parent_dir(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::ParentDir))
}

pub fn junk_roots(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join("Library/Caches"),
        home.join("Library/Logs"),
        home.join(".Trash"),
        home.join("Library/Developer/Xcode/DerivedData"),
        home.join("Library/Developer/Xcode/iOS DeviceSupport"),
        home.join("Library/Developer/CoreSimulator/Caches"),
        home.join(".cargo/registry/cache"),
        home.join(".cargo/git"),
    ]
}

/// Carpetas del usuario donde se buscan archivos grandes.
pub fn large_roots(home: &Path) -> Vec<PathBuf> {
    ["Downloads", "Desktop", "Documents", "Movies"].iter().map(|d| home.join(d)).collect()
}

/// Algo dentro de una de `large_roots`, nunca la raíz misma.
pub fn is_large_file(home: &Path, path: &Path) -> bool {
    path_ok(path) && large_roots(home).iter().any(|root| path != root && path.starts_with(root))
}

/// Un `.plist` directo en `~/Library/LaunchAgents`.
pub fn is_user_agent(home: &Path, path: &Path) -> bool {
    path_ok(path)
        && path.parent() == Some(home.join("Library/LaunchAgents").as_path())
        && path.extension().is_some_and(|e| e == "plist")
}

/// Hijo directo de una raíz de basura, `~/.npm/_cacache`, o `…/Firefox/Profiles/<perfil>/cache2`.
pub fn is_junk_item(home: &Path, path: &Path) -> bool {
    if !path_ok(path) {
        return false;
    }
    if junk_roots(home).iter().any(|root| path.parent() == Some(root.as_path())) {
        return true;
    }
    path == home.join(".npm/_cacache") || is_firefox_cache2(home, path)
}

pub fn is_in_trash(home: &Path, path: &Path) -> bool {
    path.parent() == Some(home.join(".Trash").as_path())
}

/// `.app` en `/Applications`, `~/Applications`, o un subdirectorio de esas dos (no dentro de otro bundle).
pub fn is_user_app(home: &Path, path: &Path) -> bool {
    if !path_ok(path) {
        return false;
    }
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !name.ends_with(".app") {
        return false;
    }
    let Some(parent) = path.parent() else {
        return false;
    };
    let bases = [PathBuf::from("/Applications"), home.join("Applications")];
    bases.iter().any(|base| {
        parent == base
            || (parent.parent() == Some(base.as_path())
                && parent
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|sub| !sub.ends_with(".app") && !sub.starts_with('.')))
    })
}

fn path_ok(path: &Path) -> bool {
    path.is_absolute() && !has_parent_dir(path) && !is_forbidden(path)
}

fn is_forbidden(path: &Path) -> bool {
    path == Path::new("/")
        || ["/System", "/usr", "/bin", "/sbin", "/Library", "/private", "/var"]
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

fn is_firefox_cache2(home: &Path, path: &Path) -> bool {
    let profiles = home.join("Library/Application Support/Firefox/Profiles");
    path.file_name().is_some_and(|n| n == "cache2")
        && path.parent().and_then(|p| p.parent()) == Some(profiles.as_path())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_item_is_only_a_direct_child_of_a_root() {
        let home = Path::new("/Users/test");
        let cache = home.join("Library/Caches/Google");
        assert!(is_junk_item(home, &cache));
        assert!(!is_junk_item(home, &home.join("Library/Caches")));
        assert!(!is_junk_item(home, &home.join("Library/Caches/Google/Default")));
        assert!(!is_junk_item(home, Path::new("/System/Library/Caches/foo")));
        assert!(!is_junk_item(
            home,
            &home.join("Library/Caches/../Secrets")
        ));
        assert!(is_junk_item(home, &home.join(".npm/_cacache")));
        assert!(is_junk_item(home, &home.join("Library/Developer/Xcode/iOS DeviceSupport/17.5 (21F79)")));
        assert!(!is_junk_item(home, &home.join("Library/Developer/Xcode/Archives/2026-01-01")));
        assert!(is_junk_item(
            home,
            &home.join("Library/Application Support/Firefox/Profiles/abc.default/cache2")
        ));
        assert!(!is_junk_item(
            home,
            &home.join("Library/Application Support/Firefox/Profiles/abc.default")
        ));
    }

    #[test]
    fn user_agent_is_only_a_plist_in_launch_agents() {
        let home = Path::new("/Users/test");
        assert!(is_user_agent(home, &home.join("Library/LaunchAgents/com.a.plist")));
        assert!(!is_user_agent(home, &home.join("Library/LaunchAgents/com.a.txt")));
        assert!(!is_user_agent(home, &home.join("Library/LaunchAgents/sub/com.a.plist")));
        assert!(!is_user_agent(home, Path::new("/Library/LaunchDaemons/com.a.plist")));
    }

    #[test]
    fn large_file_stays_inside_user_folders() {
        let home = Path::new("/Users/test");
        assert!(is_large_file(home, &home.join("Downloads/a.dmg")));
        assert!(is_large_file(home, &home.join("Documents/x/y.mov")));
        assert!(!is_large_file(home, &home.join("Documents")));
        assert!(!is_large_file(home, &home.join("Library/Caches/a")));
        assert!(!is_large_file(home, &home.join("Documents/../Library/a")));
    }
}
