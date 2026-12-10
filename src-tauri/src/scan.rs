//! Parallel folder scanner.
//!
//! Walks a root with rayon (one task per directory), building a size tree bottom-up.
//! - Every file is classified into a [`Cat`] using its folder context (Windows dir →
//!   System, Program Files → Apps, steamapps → Games, Temp/caches → Temp, node_modules/.git
//!   → Dev) and otherwise its extension.
//! - Cloud-only placeholders (OneDrive "files on demand") count as 0 bytes, and
//!   symlinks/junctions are skipped, so nothing is double-counted through links.
//! - Hard links (e.g. Windows\WinSxS) are counted once per link, like Explorer does.

use parking_lot::Mutex;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BinaryHeap;
use std::cmp::Reverse;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

pub const NCAT: usize = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Cat {
    System = 0,
    Apps = 1,
    Games = 2,
    Video = 3,
    Images = 4,
    Audio = 5,
    Documents = 6,
    Archives = 7,
    Dev = 8,
    Temp = 9,
    Other = 10,
}

pub const CAT_NAMES: [&str; NCAT] = [
    "System", "Apps", "Games", "Video", "Images", "Audio", "Documents", "Archives", "Code & dev", "Temp & cache", "Other",
];

fn ext_cat(name: &str) -> Cat {
    let ext = match name.rsplit_once('.') {
        Some((_, e)) => e.to_ascii_lowercase(),
        None => return Cat::Other,
    };
    match ext.as_str() {
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "flv" | "mpg" | "mpeg" | "ts" | "m2ts" | "3gp" => Cat::Video,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "heic" | "heif" | "raw" | "cr2" | "cr3" | "nef"
        | "arw" | "dng" | "psd" | "kra" | "svg" | "ico" | "exr" | "hdr" | "tga" => Cat::Images,
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "opus" | "m4a" | "wma" | "aiff" | "aif" | "mid" | "midi" | "als" | "nki"
        | "ncw" => Cat::Audio,
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp" | "txt" | "md" | "rtf" | "csv"
        | "epub" | "pages" | "numbers" | "key" | "one" | "pst" | "ost" => Cat::Documents,
        "zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "img" | "dmg" | "cab" | "msi" | "vhd"
        | "vhdx" | "vmdk" | "qcow2" => Cat::Archives,
        "rs" | "js" | "tsx" | "jsx" | "py" | "c" | "cc" | "cpp" | "h" | "hpp" | "cs" | "java" | "kt" | "go" | "rb"
        | "php" | "swift" | "lua" | "pdb" | "obj" | "o" | "lib" | "a" | "rlib" | "rmeta" | "class" | "jar" | "wasm"
        | "pyc" | "ipynb" | "safetensors" | "ckpt" | "gguf" | "onnx" | "pt" | "pth" | "bin" => Cat::Dev,
        "exe" | "dll" | "sys" | "msix" | "appx" | "app" | "so" | "dylib" | "pak" => Cat::Apps,
        "tmp" | "temp" | "log" | "dmp" | "etl" | "bak" | "old" | "crdownload" | "part" => Cat::Temp,
        _ => Cat::Other,
    }
}

/// Folder-name context that overrides extension-based classification for everything below it.
fn dir_ctx(name: &str, depth: usize, parent: Option<Cat>) -> Option<Cat> {
    let n = name.to_ascii_lowercase();
    // Temp/cache wins everywhere (cache inside an app folder is still reclaimable)
    if matches!(
        n.as_str(),
        "temp" | "tmp" | "cache" | "caches" | "cache2" | "code cache" | "gpucache" | "shadercache" | "dxcache"
            | "inetcache" | "crashdumps" | "crashpad" | "$recycle.bin" | "logs" | "windows.old"
            | "softwaredistribution" | "delivery optimization" | "__pycache__" | ".cache"
    ) {
        return Some(Cat::Temp);
    }
    if let Some(p) = parent {
        if p == Cat::Temp || p == Cat::Games || p == Cat::System {
            return Some(p);
        }
    }
    if matches!(n.as_str(), "steamapps" | "epic games" | "gog games" | "xboxgames" | "riot games" | "ea games" | "ubisoft game launcher" | "battle.net" | "games") {
        return Some(Cat::Games);
    }
    if depth == 1 && n == "windows" {
        return Some(Cat::System);
    }
    if matches!(n.as_str(), "node_modules" | ".git" | ".cargo" | ".rustup" | ".gradle" | ".m2" | ".nuget" | "venv" | ".venv" | "site-packages") {
        return Some(Cat::Dev);
    }
    if parent == Some(Cat::Dev) {
        return parent;
    }
    if depth == 1 && matches!(n.as_str(), "program files" | "program files (x86)" | "programdata") {
        return Some(Cat::Apps);
    }
    if n == "applications" && depth <= 2 {
        return Some(Cat::Apps);
    }
    parent
}

fn file_cat(name: &str, ctx: Option<Cat>, depth: usize) -> Cat {
    if depth == 1 {
        let n = name.to_ascii_lowercase();
        if matches!(n.as_str(), "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log.tmp") {
            return Cat::System;
        }
    }
    match ctx {
        Some(Cat::Apps) => match ext_cat(name) {
            Cat::Temp => Cat::Temp,
            _ => Cat::Apps,
        },
        Some(c) => c,
        None => ext_cat(name),
    }
}

// ───────────────────────── tree ─────────────────────────

/// Flat node, children referenced by index.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub name: String,
    pub size: u64,
    pub files: u64,
    /// Dominant category (largest share of this folder's bytes)
    pub cat: u8,
    pub parent: u32,
    pub children: Vec<u32>,
    /// Bytes directly in this folder (files) plus folders too small to keep as nodes
    pub own: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BigFile {
    pub path: String,
    pub size: u64,
    pub cat: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub root: String,
    pub total: u64,
    pub files: u64,
    pub dirs: u64,
    pub denied: u64,
    pub cats: [u64; NCAT],
    pub nodes: Vec<Node>,
    pub big_files: Vec<BigFile>,
    pub scanned_at: i64,
    pub seconds: f64,
}

/// Temporary recursive node while scanning.
struct Tmp {
    name: String,
    size: u64,
    files: u64,
    cats: [u64; NCAT],
    own: u64,
    kids: Vec<Tmp>,
}

pub struct Progress {
    pub files: AtomicU64,
    pub bytes: AtomicU64,
    pub dirs: AtomicU64,
    pub denied: AtomicU64,
    pub current: Mutex<String>,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn new() -> Arc<Progress> {
        Arc::new(Progress {
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            dirs: AtomicU64::new(0),
            denied: AtomicU64::new(0),
            current: Mutex::new(String::new()),
            cancel: AtomicBool::new(false),
        })
    }
}

const TOP_FILES: usize = 100;
/// Folders smaller than this are folded into their parent to keep the tree compact.
const MIN_NODE: u64 = 1 << 20;

struct Ctx<'a> {
    prog: &'a Progress,
    top: Mutex<BinaryHeap<Reverse<(u64, String, u8)>>>,
    top_min: AtomicU64,
}

#[cfg(windows)]
fn on_disk_len(md: &std::fs::Metadata) -> u64 {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x40000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x400000;
    if md.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0 {
        0 // cloud-only placeholder: no local bytes
    } else {
        md.len()
    }
}
#[cfg(not(windows))]
fn on_disk_len(md: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    // allocated blocks (sparse / APFS clones aside) — never more than the logical size
    md.blocks() * 512
}

fn scan_dir(path: &Path, name: String, depth: usize, ctx_cat: Option<Cat>, cx: &Ctx) -> Tmp {
    let mut node = Tmp { name, size: 0, files: 0, cats: [0; NCAT], own: 0, kids: vec![] };
    if cx.prog.cancel.load(Ordering::Relaxed) {
        return node;
    }
    cx.prog.dirs.fetch_add(1, Ordering::Relaxed);
    let rd = match std::fs::read_dir(path) {
        Ok(rd) => rd,
        Err(_) => {
            cx.prog.denied.fetch_add(1, Ordering::Relaxed);
            return node;
        }
    };
    if depth <= 3 {
        *cx.prog.current.lock() = path.to_string_lossy().into_owned();
    }
    let mut subdirs: Vec<(PathBuf, String, Option<Cat>)> = vec![];
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue; // symlinks + junctions: don't follow, don't count
        }
        let fname = e.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            let c = dir_ctx(&fname, depth + 1, ctx_cat);
            subdirs.push((e.path(), fname, c));
        } else {
            let Ok(md) = e.metadata() else { continue };
            let len = on_disk_len(&md);
            let cat = file_cat(&fname, ctx_cat, depth + 1) as usize;
            node.cats[cat] += len;
            node.size += len;
            node.own += len;
            node.files += 1;
            cx.prog.files.fetch_add(1, Ordering::Relaxed);
            cx.prog.bytes.fetch_add(len, Ordering::Relaxed);
            if len > cx.top_min.load(Ordering::Relaxed) {
                let mut h = cx.top.lock();
                h.push(Reverse((len, e.path().to_string_lossy().into_owned(), cat as u8)));
                if h.len() > TOP_FILES {
                    h.pop();
                }
                if h.len() == TOP_FILES {
                    cx.top_min.store(h.peek().map(|r| r.0 .0).unwrap_or(0), Ordering::Relaxed);
                }
            }
        }
    }
    let kids: Vec<Tmp> = subdirs
        .into_par_iter()
        .map(|(p, n, c)| scan_dir(&p, n, depth + 1, c, cx))
        .collect();
    for k in kids {
        node.size += k.size;
        node.files += k.files;
        for i in 0..NCAT {
            node.cats[i] += k.cats[i];
        }
        if k.size >= MIN_NODE {
            node.kids.push(k);
        } else {
            node.own += k.size;
        }
    }
    node.kids.sort_by(|a, b| b.size.cmp(&a.size));
    node
}

fn dominant(c: &[u64; NCAT]) -> u8 {
    c.iter().enumerate().max_by_key(|(_, v)| **v).map(|(i, _)| i as u8).unwrap_or(Cat::Other as u8)
}

fn flatten(t: Tmp, parent: u32, out: &mut Vec<Node>) -> u32 {
    let id = out.len() as u32;
    out.push(Node { name: t.name, size: t.size, files: t.files, cat: dominant(&t.cats), parent, children: vec![], own: t.own });
    let mut ids = Vec::with_capacity(t.kids.len());
    for k in t.kids {
        ids.push(flatten(k, id, out));
    }
    out[id as usize].children = ids;
    id
}

pub fn scan(root: &Path, prog: &Progress) -> ScanResult {
    let t0 = std::time::Instant::now();
    let cx = Ctx { prog, top: Mutex::new(BinaryHeap::new()), top_min: AtomicU64::new(0) };
    let label = root.to_string_lossy().into_owned();
    let tree = scan_dir(root, label.clone(), 0, None, &cx);
    let cats = tree.cats;
    let (total, files) = (tree.size, tree.files);
    let mut nodes = Vec::new();
    flatten(tree, u32::MAX, &mut nodes);
    let mut big: Vec<BigFile> = cx
        .top
        .into_inner()
        .into_iter()
        .map(|Reverse((size, path, cat))| BigFile { path, size, cat })
        .collect();
    big.sort_by(|a, b| b.size.cmp(&a.size));
    ScanResult {
        root: label,
        total,
        files,
        dirs: prog.dirs.load(Ordering::Relaxed),
        denied: prog.denied.load(Ordering::Relaxed),
        cats,
        nodes,
        big_files: big,
        scanned_at: chrono::Local::now().timestamp(),
        seconds: t0.elapsed().as_secs_f64(),
    }
}

impl ScanResult {
    /// Absolute path of a node.
    pub fn path_of(&self, mut id: u32) -> PathBuf {
        let mut parts = vec![];
        while id != u32::MAX {
            let n = &self.nodes[id as usize];
            parts.push(n.name.clone());
            id = n.parent;
        }
        parts.reverse();
        let mut p = PathBuf::from(&parts[0]);
        for s in &parts[1..] {
            p.push(s);
        }
        p
    }

    /// Find the node for an absolute path inside this scan.
    pub fn find(&self, path: &Path) -> Option<u32> {
        let rel = path.strip_prefix(&self.root).ok()?;
        let mut id = 0u32;
        for comp in rel.components() {
            let want = comp.as_os_str().to_string_lossy().to_ascii_lowercase();
            id = *self.nodes[id as usize]
                .children
                .iter()
                .find(|&&c| self.nodes[c as usize].name.to_ascii_lowercase() == want)?;
        }
        Some(id)
    }
}
