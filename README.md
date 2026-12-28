# space-rs

A small, cross-platform disk-usage explorer in the style of **Space Sniffer**:
scan a folder, see the size of every file and subdirectory, **drill down**
interactively, and export a detailed, non-technical-friendly report.

Auto-detects the OS (Windows / macOS / Linux) and handles each correctly —
including Windows long paths (`\\?\` prefix) and hidden files
(dotfiles on Unix; `FILE_ATTRIBUTE_HIDDEN` on Windows).

```text
space-rs: scanning on macOS → .
└── [D] 111.87 MiB .
    ├── [D] 111.84 MiB target
    │   ├── [D] 111.84 MiB release
    │   └── [F] 177 B     CACHEDIR.TAG
    ├── [F] 19.46 KiB Cargo.lock
    ├── [D] 16.25 KiB src
    │   └── [F] 16.16 KiB main.rs
    └── [F] 372 B         Cargo.toml

Total: 111.87 MiB  (117305168 bytes)
```

## Build

```bash
cargo build --release
./target/release/space-rs [PATH]
```

Or install into `~/.cargo/bin`:

```bash
cargo install --path .
```

## Usage

```bash
space-rs                                   # no args → shows help & prompts interactively
space-rs [PATH]                            # scan PATH (default: current directory)
space-rs ~/Downloads -d 1                  # max display depth 1 (sizes stay fully recursive)
space-rs . -a -t 10                        # include hidden files, top 10 entries per folder
space-rs . -i                              # interactive drill-down (TUI)
space-rs . --bytes                         # print sizes in bytes
space-rs . --export html                   # export a detailed report (txt / csv / html)
space-rs . --export csv --export-dir ./reports
```

### No-args interactive mode

Run `space-rs` with **no arguments** and it prints the help/options then prompts you for each setting:

```
Directory path to scan [.]:
Max depth (enter for unlimited):
Show top N entries per folder (enter for all):
Include hidden files? (y/n) [n]:
Export report? (txt/csv/html/none) [none]:
Print sizes in bytes? (y/n) [n]:
Open interactive TUI? (y/n) [n]:
```

Press Enter to accept the defaults. Choose `y` for "Open interactive TUI?" to enter the drill-down terminal UI after scanning.

| Option | Meaning |
| ------ | ------- |
| `PATH` | Directory to scan (default: `.`) |
| `-a, --all` | Show hidden files |
| `-d, --max-depth N` | Show at most N levels of the tree |
| `-t, --top N` | Show only the N largest entries per directory |
| `-i, --interactive` | Terminal UI: descend into folders and climb back out |
| `--bytes` | Print sizes in bytes instead of human-readable form |
| `--export FORMAT` | Export a report: `txt`, `csv`, or `html` |
| `--export-dir DIR` | Where to write the report (default: `.`) |

### Exporting a report (for non-technical recipients)

The exported report lists every file and folder with size, depth, parent path,
and any errors — ideal for sharing disk-usage details.

- **txt** — plain, readable report.
- **csv** — opens directly in Excel; use **Save As → Excel Workbook (.xlsx)**.
- **html** — a styled, printable page; open in a browser and use **Print → Save as PDF**.

PDF and XLSX are produced this way (browser print-to-PDF, Excel Save-As) so no
extra Rust dependencies are needed and the report stays lightweight.

## Interactive mode (`-i`)

Requires a real terminal (stdin and stdout must be a TTY).

| Key | Action |
| --- | ------ |
| `↑`/`↓` or `j`/`k` | Move selection |
| `Enter` | Drill down into the selected folder |
| `Backspace` / `←` | Go back to the parent folder |
| `g` / `G` | Jump to top / bottom of the list |
| `q` / `Esc` | Quit |

Entries are sorted by size; directories marked `[D]` and files `[F]`; symlinks
are shown but never followed (prevents double counting and cycles). Unreadable
items show an `[ERROR: …]` note instead of aborting the scan.

## OS behavior

The OS is detected at startup via `std::env::consts::OS` and reported on stderr:

- **Windows**: long paths handled via `\\?\` prefix; hidden attribute honored with
  `-a`; reparse points/symlinks reported but not followed.
- **macOS / Linux**: names starting with `.` hidden unless `-a`; symlinks not followed.

## Installing on any machine (no Rust needed)

The install script detects your OS, installs Rust if missing, builds `space-rs`
from source natively, and installs it — all in one command. No pre-built
binaries required.

### Linux / macOS (bash)

```bash
curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.sh | bash
```

Install a specific version:

```bash
curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/download/v0.3.2/install.sh | bash
```

> **Note:** `releases/latest/download` serves the last *published* release, not the newest tag. If you've just pushed a tag and the GitHub Actions build hasn't published the release yet (or you want the script exactly as it is on `master`), pull it straight from the source instead:
> ```bash
> curl -fsSL https://raw.githubusercontent.com/Rajkumar-21/space-rs/master/scripts/install.sh | bash
> ```

### Windows (PowerShell)

```powershell
iwr -useb https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.ps1 | iex
```

Install a specific version:

```powershell
iwr -useb https://github.com/Rajkumar-21/space-rs/releases/download/v0.3.2/install.ps1 | iex
```

> **Note:** `releases/latest/download` serves the last *published* release, not the newest tag. If you've just pushed a tag and the GitHub Actions build hasn't published the release yet (or you want the script exactly as it is on `master`), pull it straight from the source instead:
> ```powershell
> iwr -useb https://raw.githubusercontent.com/Rajkumar-21/space-rs/master/scripts/install.ps1 | iex
> ```

### What the installer does

1. **Detects OS** (Linux, macOS, Windows) and architecture
2. **Installs Rust** via rustup if `cargo` is not already on the system
3. **Downloads source** from GitHub (git clone or source archive)
4. **Builds release** with `cargo build --release` — compiles natively for your OS/arch
5. **Installs binary** to a system directory (`/usr/local/bin` or `C:\Program Files\space-rs`)
6. **Adds to PATH** so you can run `space-rs` from any terminal
7. **Verifies** by running `space-rs --version`

After installation, restart your terminal and run:

```bash
space-rs ~/Downloads          # scan a directory
space-rs -i                   # interactive drill-down TUI
space-rs --export html        # export a detailed report
```

### Upgrading an existing installation

Re-running the same install command **automatically upgrades** space-rs:

- If the same version is already installed, it skips the install (no-op).
- If a newer version is available, it backs up the old binary to `space-rs.bak.<timestamp>` (or `.exe` on Windows) before overwriting it with the new version.
- Your PATH is already configured, so the new binary is available immediately after the upgrade completes.

Example:

```bash
# On Linux/macOS
curl -fsSL https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.sh | bash

# On Windows (PowerShell)
iwr -useb https://github.com/Rajkumar-21/space-rs/releases/latest/download/install.ps1 | iex
```

Both scripts detect your OS, install Rust if missing, build from source, and install the binary — all in one command.

## Building packages yourself

If you want to build the packages from source instead of downloading:

```bash
# macOS / Linux
chmod +x scripts/package.sh
./scripts/package.sh          # → dist/space-rs-<version>-macos.tar.gz + .dmg / .deb

# Windows (PowerShell)
.\scripts\package.ps1         # → dist/space-rs-<version>-windows.zip + .msi
```

### Platform-specific installers

| Target | Binary | Installer option |
| ------ | ------ | ---------------- |
| Windows | `space-rs.exe` (cross-compile with `x86_64-pc-windows-gnu`) | `cargo install cargo-wix && cargo wix` → `.msi` |
| macOS | `space-rs` | `cargo install cargo-bundle && cargo bundle` → `.app` / `.dmg` (sign & notarize for Gatekeeper) |
| Linux | `space-rs` | `cargo install cargo-deb && cargo deb` → `.deb` (or ship the tar.gz) |

Cross-compile examples (run on any host with `rustup`):

```bash
rustup target add x86_64-pc-windows-gnu
cargo build --release --target x86_64-pc-windows-gnu   # Windows .exe
rustup target add x86_64-unknown-linux-gnu             # Linux
cargo build --release --target x86_64-unknown-linux-gnu
```

## Notes

- Sizes are **apparent sizes** (sum of file lengths), recursively summed — like a file manager, not disk-block usage. Hard-linked files are counted once per path.
- Symlinks are never followed, so no double counting or cycles, even on Windows server shares.
- Permission errors are reported per entry and the scan continues.

## License

MIT (the tool); matches the `humansize` dependency terms.
