<p align="center">
  <img src="art/logo_wordmark.png" alt="NEONDISK" width="520" />
</p>

<p align="center"><b>See what's eating your disk at a glance: biggest folders, apps, games and files, colour-coded.</b><br/>
Part of <b>NeonTools</b>. Windows and macOS (Apple Silicon).</p>

<p align="center"><img src="docs/img/neondisk-window.png" alt="NEONDISK window" width="900" /></p>
<p align="center"><sub>Shown with demo data.</sub></p>

---

## Quick start

1. **Download** from [Releases](../../releases/latest):
   - **Windows:** run `NEONDISK_<version>_x64-setup.exe`.
   - **macOS:** open `NEONDISK_<version>_aarch64.dmg` and drag NEONDISK to Applications.
2. **Open NEONDISK.** It scans your system drive straight away. A full drive usually takes 10–60 seconds, with live progress, and the result is cached so reopening is instant.
3. **Click any slice** of the sunburst to dive into that folder. Click the centre to go back up.

<p align="center"><img src="docs/img/neondisk-guide.png" alt="What each part of the window does" width="900" /></p>

### What's in the window

| Part | What it shows |
|---|---|
| **Drives** | Every drive with used and free space, type (SSD/HDD/USB) and when it was last scanned. The bar is **cyan** under 70% full, **amber** at 70–90% and **magenta** above 90%. Click a drive to view or scan it. |
| **Biggest folders** | A sunburst of the selected folder, four levels deep, sized by space and coloured by what's inside. Hover a slice for details; click to drill in. **Shift-click** a slice to show that folder in Explorer (Finder on Mac), or right-click it for **Show in Explorer**. |
| **Inside** | The folder's contents ranked by size, with **Open** to show any folder in Explorer or Finder. Shift-click or right-click a row to show it in Explorer or Finder. |
| **Biggest apps** | Installed programs and games ranked by their real size on disk (*measured*), or the installer's own estimate when the folder wasn't scanned. Steam, Epic, GOG, Xbox and Riot libraries are detected. **Uninstall…** opens Windows' Installed apps page. |
| **Space by type** | How the drive splits across categories, as one bar plus a list. |
| **Biggest files** | The 50 largest files, with **Open** to find each one. |
| **Rescan** | Scans the selected drive again. |

### Colour code

| | Category | Examples |
|---|---|---|
| <img src="docs/img/swatch-0.png" width="14" /> | System | `Windows`, pagefile, hibernation file |
| <img src="docs/img/swatch-1.png" width="14" /> | Apps | `Program Files`, app data |
| <img src="docs/img/swatch-2.png" width="14" /> | Games | Steam, Epic, GOG, Xbox, Riot libraries |
| <img src="docs/img/swatch-3.png" width="14" /> | Video | mp4, mkv, mov … |
| <img src="docs/img/swatch-4.png" width="14" /> | Images | jpg, png, raw, psd … |
| <img src="docs/img/swatch-5.png" width="14" /> | Audio | mp3, wav, flac … |
| <img src="docs/img/swatch-6.png" width="14" /> | Documents | pdf, docx, xlsx … |
| <img src="docs/img/swatch-7.png" width="14" /> | Archives | zip, 7z, iso, disk images … |
| <img src="docs/img/swatch-8.png" width="14" /> | Code & dev | source code, `node_modules`, `.git`, AI models |
| <img src="docs/img/swatch-9.png" width="14" /> | Temp & cache | temp folders, browser and app caches, logs |
| <img src="docs/img/swatch-10.png" width="14" /> | Other | everything else |

### Safe by design
NEONDISK is **read-only**. It never deletes, moves or changes anything. Every action only opens a location in Explorer or Finder, or opens the system's own uninstall page.

## How it works
- **Scanner:** a multi-threaded Rust folder walk (rayon) that needs no admin rights. On a 2 TB test drive it read 2.9 million files and 410k folders in 16 s, accounting for 98.6% of the used space; the rest is protected system folders.
- **Accurate sizes:**
  - Cloud-only OneDrive placeholders count as 0 bytes, because they aren't on the disk.
  - Symlinks and junctions are skipped, so nothing is counted twice.
- **Compact results:** folders under 1 MB are folded into their parent, so a full-drive scan caches as a few MB of JSON (`%LOCALAPPDATA%\NeonDisk\scans`).
- **Built with:** Tauri v2 (Rust + HTML/CSS/SVG), in the same neon techno/industrial style as NEONCAP.

## Works with the other Neon apps

The NeonTools apps can see each other's windows and arrange themselves so they never overlap. Nothing needs setting up.

- **NEONREMEMBER** and **NEONCAP** sit in the **bottom-right corner, right above the taskbar**, stacked on top of each other. Whichever you opened first sits at the bottom. Close one and the others slide down. If the screen is too short for both, the newer one gets a little shorter, or moves into a second column.
- **NEONCLIPBOARD** docks to its edge right beside that corner stack.
- **Big windows** (NEONTASKS, NEONWORKSPACE, NEONDISK) keep out of the space those panels use. The maximize button fills only the free area, and a window that had to shrink grows back when a panel closes. Drop one next to another Neon window and it snaps alongside.
- If you have Windows' **Text size** setting enlarged, the narrow panels zoom their contents to fit instead of cutting text off.

<p align="center"><img src="docs/img/neon-docking.png" alt="Neon apps docked together: corner stack, clipboard beside it, big window making room" width="980" /></p>

## NeonTools plugin
NEONDISK is a standalone app and also a **NeonTools** plugin. [`neontools.json`](neontools.json) tells the NeonTools sidebar how to install and launch it from this repo's releases.

## Build from source
You need Rust (stable), Node 18+ and, on Windows, Visual Studio Build Tools (C++).

```powershell
npm install
npm run tauri dev               # run
npm run tauri build             # installer → src-tauri/target/release/bundle
```

Developer helpers:
- `neondisk --scan C:\` scans from the command line and prints totals, categories, top folders, biggest files and apps.
- `NEONDISK_TEST=rescan` clicks Rescan in the real window and reports the result.

### Releasing
Push a `vX.Y.Z` tag. The **Release** workflow builds the Windows `.exe` and the macOS `.dmg` and attaches both to the release. Bump the version in `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json` first. macOS signing works the same way as in NEONCAP: add the Apple secrets to the repo, and without them the DMG is ad-hoc signed.

## License
GPL-3.0-or-later. Art generated locally with ComfyUI (FLUX).
