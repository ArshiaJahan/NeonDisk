// NEONDISK — neon disk usage summary. Part of NeonTools.
// SPDX-License-Identifier: GPL-3.0-or-later

mod neondock;
mod apps;
mod scan;

use parking_lot::Mutex;
use scan::{Progress, ScanResult, CAT_NAMES, NCAT};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

// ───────────────────────── state ─────────────────────────

struct State {
    scans: HashMap<String, Arc<ScanResult>>,
    running: Option<(String, Arc<Progress>)>,
}

fn st() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(State { scans: HashMap::new(), running: None }))
}

fn cache_dir() -> PathBuf {
    let d = dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("NeonDisk").join("scans");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn cache_file(root: &str) -> PathBuf {
    let safe: String = root.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    cache_dir().join(format!("{safe}.json"))
}

fn key(root: &str) -> String {
    root.to_ascii_lowercase()
}

fn load_cached(root: &str) -> Option<Arc<ScanResult>> {
    if let Some(s) = st().lock().scans.get(&key(root)) {
        return Some(s.clone());
    }
    let txt = std::fs::read_to_string(cache_file(root)).ok()?;
    let s: ScanResult = serde_json::from_str(&txt).ok()?;
    let s = Arc::new(s);
    st().lock().scans.insert(key(root), s.clone());
    Some(s)
}

// ───────────────────────── drives ─────────────────────────

#[derive(Serialize, Clone)]
struct Drive {
    name: String,
    mount: String,
    total: u64,
    free: u64,
    used: u64,
    kind: String,
    fs: String,
    removable: bool,
    system: bool,
    scanned_at: Option<i64>,
}

#[tauri::command(async)]
fn drives() -> Vec<Drive> {
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return vec![] };
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "/".into()).to_ascii_lowercase();
    let mut out: Vec<Drive> = vec![];
    for d in disks.iter() {
        let mount = d.mount_point().to_string_lossy().into_owned();
        if out.iter().any(|x| x.mount == mount) || d.total_space() == 0 {
            continue;
        }
        // macOS lists many system volumes; keep "/" and real external volumes
        if cfg!(target_os = "macos") && mount != "/" && !mount.starts_with("/Volumes/") {
            continue;
        }
        let kind = match d.kind() {
            sysinfo::DiskKind::SSD => "SSD",
            sysinfo::DiskKind::HDD => "HDD",
            _ => {
                if d.is_removable() { "USB" } else { "Disk" }
            }
        };
        let total = d.total_space();
        let free = d.available_space();
        let scanned_at = load_cached(&mount).map(|s| s.scanned_at);
        let norm = |s: &str| s.to_ascii_lowercase().trim_end_matches(['\\', '/']).to_string();
        out.push(Drive {
            name: d.name().to_string_lossy().into_owned(),
            system: norm(&mount) == norm(&sys_drive) || mount == "/",
            mount,
            total,
            free,
            used: total.saturating_sub(free),
            kind: kind.into(),
            fs: d.file_system().to_string_lossy().into_owned(),
            removable: d.is_removable(),
            scanned_at,
        });
    }
    out.sort_by(|a, b| b.system.cmp(&a.system).then(a.mount.cmp(&b.mount)));
    out
}

// ───────────────────────── scanning ─────────────────────────

#[derive(Serialize, Clone)]
struct ProgressMsg {
    root: String,
    files: u64,
    dirs: u64,
    bytes: u64,
    current: String,
    done: bool,
}

fn scan_pool() -> &'static rayon::ThreadPool {
    static P: OnceLock<rayon::ThreadPool> = OnceLock::new();
    P.get_or_init(|| {
        let n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(8).clamp(4, 32);
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .stack_size(16 << 20) // deep folder trees recurse
            .thread_name(|i| format!("scan-{i}"))
            .build()
            .expect("scan pool")
    })
}

#[tauri::command(async)]
fn start_scan(app: AppHandle, root: String) -> Result<(), String> {
    let prog = Progress::new();
    {
        let mut s = st().lock();
        if let Some((_, p)) = &s.running {
            p.cancel.store(true, Ordering::SeqCst);
        }
        s.running = Some((root.clone(), prog.clone()));
    }
    let is_current = |p: &Arc<Progress>| st().lock().running.as_ref().map(|(_, q)| Arc::ptr_eq(p, q)).unwrap_or(false);
    // progress ticker
    {
        let (app, prog, root) = (app.clone(), prog.clone(), root.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(150));
            if !is_current(&prog) {
                break;
            }
            let _ = app.emit(
                "scan-progress",
                ProgressMsg {
                    root: root.clone(),
                    files: prog.files.load(Ordering::Relaxed),
                    dirs: prog.dirs.load(Ordering::Relaxed),
                    bytes: prog.bytes.load(Ordering::Relaxed),
                    current: prog.current.lock().clone(),
                    done: false,
                },
            );
        });
    }
    std::thread::spawn(move || {
        let r = scan_pool().install(|| scan::scan(Path::new(&root), &prog));
        let cancelled = prog.cancel.load(Ordering::SeqCst);
        if is_current(&prog) {
            st().lock().running = None;
        }
        if cancelled {
            return;
        }
        let r = Arc::new(r);
        if let Ok(txt) = serde_json::to_string(&*r) {
            let _ = std::fs::write(cache_file(&root), txt);
        }
        st().lock().scans.insert(key(&root), r.clone());
        let _ = app.emit(
            "scan-progress",
            ProgressMsg { root: root.clone(), files: r.files, dirs: r.dirs, bytes: r.total, current: String::new(), done: true },
        );
    });
    Ok(())
}

#[tauri::command(async)]
fn cancel_scan() {
    if let Some((_, p)) = st().lock().running.take() {
        p.cancel.store(true, Ordering::SeqCst);
    }
}

// ───────────────────────── queries ─────────────────────────

#[derive(Serialize)]
struct CatTotal {
    id: u8,
    name: &'static str,
    bytes: u64,
}

#[derive(Serialize)]
struct Summary {
    root: String,
    total: u64,
    files: u64,
    dirs: u64,
    denied: u64,
    scanned_at: i64,
    seconds: f64,
    cats: Vec<CatTotal>,
    big_files: Vec<scan::BigFile>,
}

#[tauri::command(async)]
fn summary(root: String) -> Option<Summary> {
    let s = load_cached(&root)?;
    let mut cats: Vec<CatTotal> = (0..NCAT).map(|i| CatTotal { id: i as u8, name: CAT_NAMES[i], bytes: s.cats[i] }).collect();
    cats.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    Some(Summary {
        root: s.root.clone(),
        total: s.total,
        files: s.files,
        dirs: s.dirs,
        denied: s.denied,
        scanned_at: s.scanned_at,
        seconds: s.seconds,
        cats,
        big_files: s.big_files.iter().take(50).cloned().collect(),
    })
}

#[derive(Serialize)]
struct TreeNode {
    id: u32,
    name: String,
    size: u64,
    files: u64,
    cat: u8,
    /// Loose files + folders too small to keep as nodes, shown as one "files" slice
    own: u64,
    /// Children too small to show individually at this zoom, merged
    rest: u64,
    children: Vec<TreeNode>,
}

fn build(s: &ScanResult, id: u32, depth: u32, min: u64) -> TreeNode {
    let n = &s.nodes[id as usize];
    let mut children = vec![];
    let mut rest = 0;
    if depth > 0 {
        for &c in &n.children {
            let cn = &s.nodes[c as usize];
            if cn.size >= min && children.len() < 60 {
                children.push(build(s, c, depth - 1, min));
            } else {
                rest += cn.size;
            }
        }
    } else {
        rest = n.children.iter().map(|&c| s.nodes[c as usize].size).sum();
    }
    TreeNode { id, name: n.name.clone(), size: n.size, files: n.files, cat: n.cat, own: n.own, rest, children }
}

#[derive(Serialize)]
struct Crumb {
    id: u32,
    name: String,
}

#[derive(Serialize)]
struct SubTree {
    path: String,
    crumbs: Vec<Crumb>,
    tree: TreeNode,
}

/// Subtree for the sunburst: `depth` rings below `id`; slices under 0.4% of the view are merged.
#[tauri::command(async)]
fn subtree(root: String, id: u32, depth: u32) -> Option<SubTree> {
    let s = load_cached(&root)?;
    if id as usize >= s.nodes.len() {
        return None;
    }
    let min = (s.nodes[id as usize].size / 250).max(1);
    let mut crumbs = vec![];
    let mut cur = id;
    while cur != u32::MAX {
        crumbs.push(Crumb { id: cur, name: s.nodes[cur as usize].name.clone() });
        cur = s.nodes[cur as usize].parent;
    }
    crumbs.reverse();
    Some(SubTree { path: s.path_of(id).to_string_lossy().into_owned(), crumbs, tree: build(&s, id, depth.min(6), min) })
}

#[tauri::command(async)]
fn installed_apps() -> Vec<apps::App> {
    let scans: Vec<Arc<ScanResult>> = st().lock().scans.values().cloned().collect();
    let refs: Vec<&ScanResult> = scans.iter().map(|a| a.as_ref()).collect();
    apps::list(&refs)
}

#[tauri::command(async)]
fn node_path(root: String, id: u32) -> Option<String> {
    let s = load_cached(&root)?;
    Some(s.path_of(id).to_string_lossy().into_owned())
}

// ───────────────────────── shell ─────────────────────────

#[tauri::command(async)]
fn reveal(path: String, select: Option<bool>) {
    // select = true: open the parent folder with this item highlighted ("Show in Explorer").
    let select = select.unwrap_or(false);
    #[cfg(windows)]
    {
        if Path::new(&path).is_dir() && !select {
            let _ = std::process::Command::new("explorer").arg(&path).spawn();
        } else {
            let _ = std::process::Command::new("explorer").arg(format!("/select,{path}")).spawn();
        }
    }
    #[cfg(target_os = "macos")]
    {
        if Path::new(&path).is_dir() && !select {
            let _ = std::process::Command::new("open").arg(&path).spawn();
        } else {
            let _ = std::process::Command::new("open").args(["-R", &path]).spawn();
        }
    }
}

/// Opens the OS's own uninstall UI — NeonDisk never removes anything itself.
#[tauri::command(async)]
fn open_uninstall() {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg("ms-settings:appsfeatures").spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("/Applications").spawn();
    }
}

/// Maximize button: fills the screen minus any docked Neon panels (NeonDock).
#[tauri::command(async)]
fn toggle_max(app: tauri::AppHandle) {
    use tauri::Manager;
    if let Some(w) = app.get_webview_window("main") {
        neondock::toggle_max(&w);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            neondock::start(app.handle(), "neondisk", "main", neondock::Kind::Window, None, None);
            // Dev/CI aid: NEONDISK_TEST=rescan clicks Rescan in the real window and reports.
            if std::env::var("NEONDISK_TEST").as_deref() == Ok("rescan") {
                use tauri::Manager;
                let h = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(3));
                    let t0 = std::time::Instant::now();
                    if let Some(w) = h.get_webview_window("main") {
                        let _ = w.eval("document.getElementById('rescan').click()");
                    }
                    std::thread::sleep(Duration::from_millis(500));
                    let started = st().lock().running.is_some();
                    while st().lock().running.is_some() && t0.elapsed() < Duration::from_secs(300) {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    let s = st().lock().scans.values().next().map(|s| (s.root.clone(), s.files, s.total, s.scanned_at));
                    println!("NEONDISK-TEST started={started} took={:.1}s result={s:?}", t0.elapsed().as_secs_f64());
                    std::thread::sleep(Duration::from_secs(2));
                    h.exit(0);
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            toggle_max,
            drives,
            start_scan,
            cancel_scan,
            summary,
            subtree,
            installed_apps,
            node_path,
            reveal,
            open_uninstall
        ])
        .run(tauri::generate_context!())
        .expect("error while running NEONDISK");
}

/// Headless check: `neondisk --scan <path>` prints timing, categories and top items.
pub fn cli_scan(path: &str) {
    let prog = Progress::new();
    let r = scan_pool().install(|| scan::scan(Path::new(path), &prog));
    println!(
        "root {}  total {:.2} GB  files {}  dirs {}  denied {}  nodes {}  in {:.1}s",
        r.root, r.total as f64 / 1e9, r.files, r.dirs, r.denied, r.nodes.len(), r.seconds
    );
    for (i, c) in r.cats.iter().enumerate() {
        println!("  {:<14} {:>8.2} GB", CAT_NAMES[i], *c as f64 / 1e9);
    }
    println!("top folders:");
    for &k in r.nodes[0].children.iter().take(10) {
        let n = &r.nodes[k as usize];
        println!("  {:<40} {:>8.2} GB  [{}]", n.name, n.size as f64 / 1e9, CAT_NAMES[n.cat as usize]);
    }
    println!("biggest files:");
    for f in r.big_files.iter().take(5) {
        println!("  {:>8.2} GB  {}", f.size as f64 / 1e9, f.path);
    }
    let json = serde_json::to_string(&r).unwrap_or_default();
    println!("cache json {:.1} MB", json.len() as f64 / 1e6);
    let _ = std::fs::write(cache_file(path), json);
    st().lock().scans.insert(key(path), Arc::new(r));
    let apps = installed_apps();
    println!("apps: {} (top 10)", apps.len());
    for a in apps.iter().take(10) {
        println!("  {:<44} {:>8.2} GB  {} ({})", a.name, a.size as f64 / 1e9, a.kind, a.source);
    }
}

/// Dev aid: `neondisk --dump <root> <dir>` writes the UI's query results as JSON, so the
/// window can be rendered headlessly (docs screenshots, visual checks) from cached data.
pub fn cli_dump(root: &str, dir: &str) {
    let d = Path::new(dir);
    let _ = std::fs::create_dir_all(d);
    let w = |name: &str, v: serde_json::Value| {
        let _ = std::fs::write(d.join(name), serde_json::to_string(&v).unwrap_or_default());
    };
    w("drives.json", serde_json::to_value(drives()).unwrap());
    w("summary.json", serde_json::to_value(summary(root.into())).unwrap());
    w("subtree.json", serde_json::to_value(subtree(root.into(), 0, 4)).unwrap());
    w("apps.json", serde_json::to_value(installed_apps()).unwrap());
    println!("dumped to {dir}");
}
