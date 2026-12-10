//! "Biggest apps": installed programs and games, sized by their real folder on disk.
//!
//! Windows: the Uninstall registry keys (HKLM 64/32-bit + HKCU) give name, publisher and
//! install folder; if that folder was scanned we use the measured size, otherwise the
//! registry's EstimatedSize. Game library folders found by the scan (Steam, Epic, GOG, Xbox…)
//! are added as games. macOS: bundles under /Applications from the scan.

use crate::scan::{Cat, ScanResult};
use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct App {
    pub name: String,
    pub publisher: String,
    pub size: u64,
    /// "measured" (from the scan) or "estimate" (from the installer's registry entry)
    pub source: String,
    pub kind: String,
    pub location: Option<String>,
    pub cat: u8,
}

#[cfg(windows)]
fn registry_apps() -> Vec<(String, String, Option<PathBuf>, u64)> {
    use winreg::enums::*;
    use winreg::RegKey;
    let mut out = vec![];
    let roots = [
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall"),
        (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
    ];
    for (hive, path) in roots {
        let Ok(key) = RegKey::predef(hive).open_subkey_with_flags(path, KEY_READ) else { continue };
        for sub in key.enum_keys().flatten() {
            let Ok(k) = key.open_subkey_with_flags(&sub, KEY_READ) else { continue };
            let name: String = match k.get_value("DisplayName") {
                Ok(n) => n,
                Err(_) => continue,
            };
            if k.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 || k.get_value::<String, _>("ParentKeyName").is_ok() {
                continue; // hidden components and updates
            }
            let publisher: String = k.get_value("Publisher").unwrap_or_default();
            let est_kb: u32 = k.get_value("EstimatedSize").unwrap_or(0);
            let loc: Option<PathBuf> = k
                .get_value::<String, _>("InstallLocation")
                .ok()
                .map(|s| s.trim().trim_matches('"').trim_end_matches('\\').to_string())
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            out.push((name, publisher, loc, est_kb as u64 * 1024));
        }
    }
    out
}

#[cfg(not(windows))]
fn registry_apps() -> Vec<(String, String, Option<PathBuf>, u64)> {
    vec![]
}

/// Folders that hold many programs / user data, never a single app's install folder.
fn is_shared_folder(p: &Path) -> bool {
    let comps: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    let shared_top = ["program files", "program files (x86)", "programdata", "users", "windows", "games", "steam", "steamlibrary"];
    match comps.len() {
        0 => true, // drive root
        1 => shared_top.contains(&comps[0].as_str()) || comps[0] == "applications",
        2 => comps[0] == "users",
        3 => comps[0] == "users" && matches!(comps[2].as_str(), "appdata" | "documents" | "downloads" | "desktop"),
        4 => comps[0] == "users" && comps[2] == "appdata" && matches!(comps[3].as_str(), "local" | "roaming" | "locallow"),
        5 => comps[0] == "users" && comps[2] == "appdata" && comps[3] == "local" && comps[4] == "programs",
        _ => false,
    }
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().to_ascii_lowercase().trim_end_matches(['\\', '/']).to_string()
}

/// Game folders: direct children of known library folders found in the scan.
fn game_dirs(scans: &[&ScanResult]) -> Vec<(String, PathBuf, u64, String)> {
    let libs: [(&[&str], &str); 6] = [
        (&["steamapps", "common"], "Steam"),
        (&["epic games"], "Epic"),
        (&["gog games"], "GOG"),
        (&["xboxgames"], "Xbox"),
        (&["riot games"], "Riot"),
        (&["ea games"], "EA"),
    ];
    let mut out = vec![];
    for s in scans {
        for (i, n) in s.nodes.iter().enumerate() {
            let lname = n.name.to_ascii_lowercase();
            for (chain, store) in libs.iter() {
                if lname != *chain.last().unwrap() {
                    continue;
                }
                // verify the chain upwards (steamapps\common)
                let mut ok = true;
                let mut cur = n.parent;
                for want in chain.iter().rev().skip(1) {
                    if cur == u32::MAX || s.nodes[cur as usize].name.to_ascii_lowercase() != *want {
                        ok = false;
                        break;
                    }
                    cur = s.nodes[cur as usize].parent;
                }
                if !ok {
                    continue;
                }
                for &c in &n.children {
                    let g = &s.nodes[c as usize];
                    out.push((g.name.clone(), s.path_of(c), g.size, store.to_string()));
                }
                let _ = i;
            }
        }
    }
    out
}

pub fn list(scans: &[&ScanResult]) -> Vec<App> {
    let mut apps: Vec<App> = vec![];
    let mut seen: HashSet<String> = HashSet::new();

    // Games first: they are usually the biggest and the registry often lacks their size.
    for (name, path, size, store) in game_dirs(scans) {
        seen.insert(norm(&path));
        apps.push(App {
            name,
            publisher: String::new(),
            size,
            source: "measured".into(),
            kind: format!("Game · {store}"),
            location: Some(path.to_string_lossy().into_owned()),
            cat: Cat::Games as u8,
        });
    }

    for (name, publisher, mut loc, est) in registry_apps() {
        // Some installers register a shared folder (C:\Program Files, AppData\Local…) as
        // their location; measuring that would credit them with every other program.
        if loc.as_deref().map(is_shared_folder).unwrap_or(false) {
            loc = None;
        }
        let measured = loc.as_ref().and_then(|p| {
            scans.iter().find_map(|s| s.find(p).map(|id| s.nodes[id as usize].size))
        });
        if let Some(p) = &loc {
            let key = norm(p);
            if seen.contains(&key) {
                // same folder as a detected game: keep one entry, with the proper display name
                if let Some(a) = apps.iter_mut().find(|a| a.location.as_deref().map(|l| norm(Path::new(l))) == Some(key.clone())) {
                    a.name = name.clone();
                }
                continue;
            }
            seen.insert(key);
        }
        let (size, source) = match measured {
            Some(s) if s > 0 => (s, "measured"),
            _ => (est, "estimate"),
        };
        if size == 0 {
            continue;
        }
        apps.push(App {
            name,
            publisher,
            size,
            source: source.into(),
            kind: "App".into(),
            location: loc.map(|p| p.to_string_lossy().into_owned()),
            cat: Cat::Apps as u8,
        });
    }

    // macOS: .app bundles under /Applications
    for s in scans {
        if let Some(apps_dir) = s.find(Path::new("/Applications")) {
            for &c in &s.nodes[apps_dir as usize].children {
                let n = &s.nodes[c as usize];
                if n.name.ends_with(".app") {
                    apps.push(App {
                        name: n.name.trim_end_matches(".app").to_string(),
                        publisher: String::new(),
                        size: n.size,
                        source: "measured".into(),
                        kind: "App".into(),
                        location: Some(s.path_of(c).to_string_lossy().into_owned()),
                        cat: Cat::Apps as u8,
                    });
                }
            }
        }
    }

    apps.sort_by(|a, b| b.size.cmp(&a.size));
    apps.truncate(200);
    apps
}
