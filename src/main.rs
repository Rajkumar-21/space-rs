//! space-rs — a Space Sniffer–style disk usage explorer.
//!
//! Scan a directory tree, print file/folder sizes, and drill down interactively.
//! Auto-detects the OS (Windows / macOS / Linux) and handles each gracefully.

use axum::{
    body::Body,
    extract::{Json, Query},
    http::{header, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    serve, Router,
};
use clap::{CommandFactory, Parser};
use humansize::{format_size as hs_format_size, BINARY};
use rust_xlsxwriter::{Chart, ChartType, Workbook};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::TcpListener;

#[derive(Parser, Debug)]
#[command(
    name = "space-rs",
    author,
    version,
    about = "Disk usage explorer — list file/folder sizes and drill down (Space Sniffer style).",
    long_about = "Recursively scan a directory and show the size of every file and folder.\n\
                  Works on Windows, macOS and Linux. Use -i/--interactive to drill down \
                  through the tree in a terminal UI."
)]
struct Cli {
    /// Directory to scan (defaults to the current directory)
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Show hidden files (dotfiles on Unix, FILE_ATTRIBUTE_HIDDEN on Windows)
    #[arg(short = 'a', long = "all")]
    all: bool,

    /// Maximum recursion depth (unlimited by default)
    #[arg(short = 'd', long = "max-depth")]
    max_depth: Option<usize>,

    /// Show only the top N entries per directory, sorted by size
    #[arg(short = 't', long = "top")]
    top: Option<usize>,

    /// Interactive drill-down mode (TUI): Enter to descend, Backspace to go up, q to quit
    #[arg(short = 'i', long = "interactive")]
    interactive: bool,

    /// Launch a local web UI in the browser to pick a folder, scan it visually, and export results.
    #[arg(short = 'u', long = "ui")]
    ui: bool,

    /// Print sizes in bytes instead of human-readable form
    #[arg(long = "bytes")]
    bytes: bool,

    /// Export a detailed report to a file: txt, csv or html (default: txt).
    /// csv opens in Excel (Save As → .xlsx); html prints to PDF from any browser.
    #[arg(long = "export", value_name = "FORMAT")]
    export: Option<ExportFormat>,

    /// Directory to write the exported report into (default: current directory).
    #[arg(long = "export-dir", value_name = "DIR", default_value = ".")]
    export_dir: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
enum NodeKind {
    File,
    Dir,
}

/// Report formats the scan can be exported to.
/// txt / csv / html are generated natively. Open csv in Excel and "Save As" for .xlsx;
/// open html in a browser and "Print → Save as PDF" for .pdf — no extra Rust deps needed.
#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
enum ExportFormat {
    #[default]
    Txt,
    Csv,
    Html,
    /// Real Excel workbook (.xlsx) with summary sheets and charts.
    Xlsx,
}

/// Embedded single-file web UI served in `--ui` mode.
const UI_HTML: &str = include_str!("ui.html");

/// Request body for POST /api/scan.
#[derive(Deserialize)]
struct ScanRequest {
    path: String,
    #[serde(default)]
    include_hidden: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
struct Node {
    path: PathBuf,
    name: String,
    kind: NodeKind,
    size: u64,
    symlink: bool,
    children: Vec<Node>,
    error: Option<String>,
}

impl Node {
    fn new(path: PathBuf) -> io::Result<Self> {
        let os_path = to_os_path(&path);
        let metadata = fs::symlink_metadata(&os_path).map_err(|e| {
            io::Error::other(
                format!("{}: {}", path.display(), e),
            )
        })?;

        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());

        let symlink = metadata.file_type().is_symlink();
        let kind = if symlink || metadata.is_file() {
            NodeKind::File
        } else {
            NodeKind::Dir
        };

        Ok(Self {
            path,
            name,
            kind,
            size: metadata.len(),
            symlink,
            children: Vec::new(),
            error: None,
        })
    }
}

/// Recursively scan `path`, computing the total size of every directory.
/// Symlinks are not followed (avoids double counting and cycles).
/// Sizes are always fully recursive; display depth is handled separately.
fn scan(path: &Path, include_hidden: bool) -> io::Result<Node> {
    let mut node = Node::new(path.to_path_buf())?;

    if node.kind == NodeKind::Dir {
        match fs::read_dir(to_os_path(path)) {
            Ok(entries) => {
                let mut children = Vec::new();
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !include_hidden && is_hidden(&p) {
                        continue;
                    }
                    match scan(&p, include_hidden) {
                        Ok(child) => {
                            node.size += child.size;
                            children.push(child);
                        }
                        Err(e) => {
                            // Unreadable entry (permissions, etc.): record it and keep going.
                            let child_name = p
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            children.push(Node {
                                path: p,
                                name: child_name,
                                kind: NodeKind::File,
                                size: 0,
                                symlink: false,
                                children: Vec::new(),
                                error: Some(e.to_string()),
                            });
                        }
                    }
                }
                children.sort_by_key(|a| Reverse(a.size));
                node.children = children;
            }
            Err(e) => node.error = Some(format!("cannot read directory: {e}")),
        }
    }

    Ok(node)
}

/// On Windows, prefix absolute paths with `\\?\` to bypass the ~260 char MAX_PATH limit.
/// No-op on other platforms.
fn to_os_path(path: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if path.is_absolute() {
            let s = path.to_string_lossy();
            if !s.starts_with(r"\\?\") && s.len() > 240 {
                return PathBuf::from(format!("\\\\?\\{}", s));
            }
        }
    }
    path.to_path_buf()
}

/// True when the entry should be hidden by default.
fn is_hidden(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if name.starts_with('.') {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(m) = fs::symlink_metadata(path) {
            return m.file_attributes() & 0x2 != 0; // FILE_ATTRIBUTE_HIDDEN
        }
    }
    false
}

fn format_size(size: u64, bytes: bool) -> String {
    if bytes {
        return format!("{} B", size);
    }
    hs_format_size(size, BINARY)
}

fn kind_symbol(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Dir => "[D]",
        NodeKind::File => "[F]",
    }
}

/// Print the scan tree to stdout (non-interactive mode).
fn print_tree(
    node: &Node,
    prefix: &str,
    is_last: bool,
    remaining_depth: Option<usize>,
    top: Option<usize>,
    bytes: bool,
) {
    let connector = if is_last { "└── " } else { "├── " };
    let link = if node.symlink { " ->" } else { "" };
    let err = node
        .error
        .as_ref()
        .map(|e| format!("  [ERROR: {e}]"))
        .unwrap_or_default();

    println!(
        "{}{}{} {} {}{}{}",
        prefix,
        connector,
        kind_symbol(node.kind),
        format_size(node.size, bytes),
        node.name,
        link,
        err
    );

    let show_children = remaining_depth.is_none_or(|d| d > 0);
    let child_depth = remaining_depth.map(|d| d.saturating_sub(1));

    if show_children && !node.children.is_empty() {
        let children: &[Node] = match top {
            Some(n) => &node.children[..n.min(node.children.len())],
            None => &node.children,
        };

        let last_idx = children.len().saturating_sub(1);
        for (i, child) in children.iter().enumerate() {
            let child_is_last = i == last_idx;
            let child_prefix = format!(
                "{}{}",
                prefix,
                if is_last { "    " } else { "│   " }
            );
            print_tree(child, &child_prefix, child_is_last, child_depth, top, bytes);
        }

        if top.is_some_and(|n| node.children.len() > n) {
            let more = node.children.len() - top.unwrap();
            let prefix = format!("{}{}", prefix, if is_last { "    " } else { "│   " });
            println!("{}{} … {} more entries not shown", prefix, kind_symbol(NodeKind::Dir), more);
        }
    }
}

// ---------------------------------------------------------------------------
// Interactive terminal UI (ratatui + crossterm)
// ---------------------------------------------------------------------------

mod tui {
    use super::{format_size, kind_symbol, Node, NodeKind};
    use crossterm::event::{self, Event, KeyCode, KeyEventKind};
    use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
    use crossterm::{execute, ExecutableCommand};
    use ratatui::backend::CrosstermBackend;
    use ratatui::layout::{Constraint, Direction, Layout};
    use ratatui::style::{Color, Modifier, Style};
    use ratatui::widgets::{Block, Borders, List, ListItem, ListState, Paragraph};
    use ratatui::Terminal;
    use std::io;

    /// Restores the terminal on drop.
    struct TerminalGuard;

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            let _ = terminal::disable_raw_mode();
            let _ = io::stdout().execute(LeaveAlternateScreen);
            let _ = io::stdout().execute(crossterm::cursor::Show);
        }
    }

    pub struct App {
        /// Stack of nodes from the root down to the currently viewed directory.
        stack: Vec<Node>,
        /// Selected row index within the current node's children.
        selected: usize,
        /// Scroll offset of the list.
        scroll: usize,
    }

    impl App {
        pub fn new(root: Node) -> Self {
            Self {
                stack: vec![root],
                selected: 0,
                scroll: 0,
            }
        }

        pub fn current(&self) -> &Node {
            self.stack.last().expect("stack always has at least one node")
        }

        pub fn children(&self) -> &[Node] {
            &self.current().children
        }

        pub fn path_label(&self) -> String {
            self.stack
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
                .join(" > ")
        }

        pub fn can_go_up(&self) -> bool {
            self.stack.len() > 1
        }

        pub fn go_up(&mut self) {
            if self.can_go_up() {
                self.stack.pop();
                self.selected = 0;
                self.scroll = 0;
            }
        }

        pub fn descend(&mut self) -> bool {
            let children = self.children();
            if children.is_empty() || self.selected >= children.len() {
                return false;
            }
            let child = children[self.selected].clone();
            if child.kind != NodeKind::Dir {
                return false;
            }
            self.selected = 0;
            self.scroll = 0;
            self.stack.push(child);
            true
        }

        pub fn move_down(&mut self) {
            let children = self.children();
            if children.is_empty() {
                return;
            }
            self.selected = (self.selected + 1).min(children.len() - 1);
            if self.selected >= self.scroll + viewport_hint() {
                self.scroll = self.selected.saturating_sub(viewport_hint() - 1);
            }
        }

        pub fn move_up(&mut self) {
            if self.selected > 0 {
                self.selected -= 1;
                if self.selected < self.scroll {
                    self.scroll = self.selected;
                }
            }
        }
    }

    fn viewport_hint() -> usize {
        10
    }

    pub fn run(mut app: App) -> io::Result<()> {
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen)?;
        terminal::enable_raw_mode()?;
        let _guard = TerminalGuard {};

        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::new(backend)?;

        loop {
            terminal.draw(|f| ui(f, &app))?;

            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Char('j') | KeyCode::Down => app.move_down(),
                        KeyCode::Char('k') | KeyCode::Up => app.move_up(),
                        KeyCode::Char('\n') | KeyCode::Char('\r') | KeyCode::Enter => {
                            app.descend();
                        }
                        KeyCode::Char('\u{8}') | KeyCode::Backspace | KeyCode::Left => {
                            app.go_up();
                        }
                        KeyCode::Char('g') => {
                            app.selected = 0;
                            app.scroll = 0;
                        }
                        KeyCode::Char('G') => {
                            let n = app.children().len().saturating_sub(1);
                            app.selected = n;
                            app.scroll = n.saturating_sub(viewport_hint() - 1);
                        }
                        _ => {}
                    }
                }
            }
        }

        Ok(())
    }

    fn ui(f: &mut ratatui::Frame, app: &App) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .margin(1)
            .constraints([Constraint::Length(3), Constraint::Min(0)])
            .split(f.area());

        let path = app.path_label();
        let title = format!(
            " space-rs  |  {}  |  {} items  |  ↑/↓ move  Enter drill down  Backspace up  q quit ",
            path,
            app.children().len()
        );
        let header = Paragraph::new(title)
            .block(Block::default().borders(Borders::ALL).title("Current directory"))
            .style(Style::default().add_modifier(Modifier::BOLD));
        f.render_widget(header, chunks[0]);

        let items: Vec<ListItem> = app
            .children()
            .iter()
            .enumerate()
            .skip(app.scroll)
            .take(viewport_hint())
            .map(|(i, node)| {
                let selected = i == app.selected;
                let sym = kind_symbol(node.kind);
                let size = format_size(node.size, false);
                let link = if node.symlink { "  (symlink)" } else { "" };
                let err = node
                    .error
                    .as_ref()
                    .map(|e| format!("  [ERROR: {e}]"))
                    .unwrap_or_default();
                let style = if selected {
                    Style::default()
                        .bg(Color::Blue)
                        .fg(Color::White)
                        .add_modifier(Modifier::BOLD)
                } else if node.kind == NodeKind::Dir {
                    Style::default().fg(Color::Cyan)
                } else {
                    Style::default()
                };
                ListItem::new(format!(
                    "{:>2}  {}  {}  {:>10}{}{}",
                    i + 1 + app.scroll,
                    sym,
                    size,
                    node.name,
                    link,
                    err
                ))
                .style(style)
            })
            .collect();

        let list = List::new(items)
            .block(Block::default().borders(Borders::ALL).title("Entries (sorted by size)"))
            .highlight_style(
                Style::default()
                    .bg(Color::Blue)
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            )
            .highlight_symbol("▶ ");

        let mut state = ListState::default();
        state.select(Some(
            app.selected
                .checked_sub(app.scroll)
                .filter(|&i| i < viewport_hint())
                .unwrap_or(0),
        ));
        f.render_stateful_widget(list, chunks[1], &mut state);
    }
}

fn read_line(prompt: &str) -> io::Result<String> {
    print!("{}", prompt);
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// When no CLI arguments are passed, show help and prompt the user for the
/// scan settings interactively. Returns `None` if the user cancels (EOF/error).
fn interactive_cli() -> Option<Cli> {
    println!("{}", Cli::command().render_help());
    println!();

    let path = match read_line("Directory path to scan [.]: ") {
        Ok(p) if p.is_empty() => ".".to_string(),
        Ok(p) => p,
        Err(_) => return None,
    };

    let max_depth = match read_line("Max depth (enter for unlimited): ") {
        Ok(s) if s.is_empty() => None,
        Ok(s) => s.parse::<usize>().ok(),
        Err(_) => return None,
    };

    let top = match read_line("Show top N entries per folder (enter for all): ") {
        Ok(s) if s.is_empty() => None,
        Ok(s) => s.parse::<usize>().ok(),
        Err(_) => return None,
    };

    let all = match read_line("Include hidden files? (y/n) [n]: ") {
        Ok(s) => s.eq_ignore_ascii_case("y") || s.eq_ignore_ascii_case("yes"),
        Err(_) => return None,
    };

    let export = match read_line("Export report? (txt/csv/html/none) [none]: ") {
        Ok(s) => match s.to_lowercase().as_str() {
            "txt" => Some(ExportFormat::Txt),
            "csv" => Some(ExportFormat::Csv),
            "html" => Some(ExportFormat::Html),
            _ => None,
        },
        Err(_) => return None,
    };

    let bytes = match read_line("Print sizes in bytes? (y/n) [n]: ") {
        Ok(s) => s.eq_ignore_ascii_case("y") || s.eq_ignore_ascii_case("yes"),
        Err(_) => return None,
    };

    let interactive = match read_line("Open interactive TUI? (y/n) [n]: ") {
        Ok(s) => s.eq_ignore_ascii_case("y") || s.eq_ignore_ascii_case("yes"),
        Err(_) => return None,
    };

    Some(Cli {
        path: PathBuf::from(path),
        all,
        max_depth,
        top,
        interactive,
        bytes,
        export,
        export_dir: PathBuf::from("."),
        ui: false,
    })
}

/// Check if any positional (non-flag) argument was passed on the command line.
fn has_positional_arg() -> bool {
    for arg in std::env::args().skip(1) {
        if !arg.starts_with('-') {
            return true;
        }
    }
    false
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let want_ui = args.iter().any(|a| a == "--ui");
    // Launched from a desktop shortcut / bundled app (no args, not attached to a TTY)
    // → open the desktop (browser) app instead of prompting in a terminal.
    let desktop_launch = args.len() <= 1 && !io::stdin().is_terminal();

    let cli = if want_ui || desktop_launch {
        // Explicit --ui, or launched from desktop with no args → desktop app (browser UI).
        match Cli::try_parse_from(args.iter().cloned()) {
            Ok(c) => c,
            Err(e) => {
                e.print().ok();
                std::process::exit(2);
            }
        }
    } else if args.len() <= 1 {
        // No arguments at all → full interactive mode (terminal)
        match interactive_cli() {
            Some(c) => c,
            None => return,
        }
    } else if !has_positional_arg() {
        // Flags only (e.g. --export txt) but no path → prompt for path interactively
        match interactive_cli_with_defaults() {
            Some(c) => c,
            None => return,
        }
    } else {
        Cli::parse()
    };

    if want_ui || desktop_launch {
        if let Err(e) = ui_mode(&cli) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        return;
    }

    // OS auto-detect, reported to stderr so it never pollutes parseable stdout.
    eprintln!("space-rs: scanning on {} → {}", os_label(), cli.path.display());

    if !cli.path.exists() {
        eprintln!("error: path does not exist: {}", cli.path.display());
        std::process::exit(1);
    }

    match scan(&cli.path, cli.all) {
        Ok(root) => {
            if let Some(fmt) = cli.export {
                match export_report(&root, fmt, &cli.export_dir) {
                    Ok(report_path) => {
                        // Show the absolute file location so the result report can be opened.
                        let abs_path = std::fs::canonicalize(&report_path)
                            .unwrap_or_else(|_| report_path.clone());
                        eprintln!();
                        eprintln!("┌──────────────────────────────────────────────────────────────┐");
                        eprintln!("│ Report written → {} │", abs_path.display());
                        eprintln!("│ Open this file to view the full scan result.                 │");
                        eprintln!("└──────────────────────────────────────────────────────────────┘");
                    }
                    Err(e) => {
                        eprintln!("error: failed to write report: {e}");
                        std::process::exit(1);
                    }
                }
            }

            if cli.interactive {
                if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
                    eprintln!("error: interactive mode requires a real terminal (stdin and stdout must be a TTY)");
                    std::process::exit(1);
                }
                let app = tui::App::new(root);
                if let Err(e) = tui::run(app) {
                    eprintln!("error: terminal UI failed: {e}");
                    std::process::exit(1);
                }
            } else {
                print_tree(&root, "", true, cli.max_depth, cli.top, cli.bytes);
                eprintln!();
                eprintln!("═════════════════════════════════════════════════════════════════");
                eprintln!(
                    "│ Scan complete: {}                                   │",
                    cli.path.display()
                );
                eprintln!(
                    "│ Total size: {}  ({} bytes)                              │",
                    format_size(root.size, cli.bytes),
                    root.size
                );
                eprintln!("═════════════════════════════════════════════════════════════════");
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

// ---------------------------------------------------------------------------
// Web UI mode (--ui)
// ---------------------------------------------------------------------------

/// Launch the axum web server on a free localhost port, open the system browser,
/// and run until Ctrl+C.
fn ui_mode(cli: &Cli) -> io::Result<()> {
    let rt = tokio::runtime::Runtime::new()
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
    rt.block_on(async_ui_mode(cli))
}

async fn async_ui_mode(cli: &Cli) -> io::Result<()> {
    let _ = cli; // the path pre-fills the UI input; the browser drives the rest.
    let app = Router::new()
        .route("/", get(serve_ui))
        .route("/api/pick-folder", post(pick_folder))
        .route("/api/scan", post(scan_handler))
        .route("/api/export", get(export_handler));

    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::AddrNotAvailable, e.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?
        .port();

    let _ = open_browser(&format!("http://127.0.0.1:{port}"));
    eprintln!("space-rs UI: http://127.0.0.1:{port}  (press Ctrl+C to stop)");

    let server = serve(listener, app).with_graceful_shutdown(async {
        tokio::signal::ctrl_c().await.ok();
    });
    server
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string()))?;
    Ok(())
}

/// Open the default system browser to `url`.
fn open_browser(url: &str) {
    let (cmd, args) = if cfg!(target_os = "windows") {
        ("cmd", vec!["/c", "start", url])
    } else if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else {
        ("xdg-open", vec![url])
    };
    let _ = std::process::Command::new(cmd).args(args).spawn();
}

/// Serve the embedded single-page web UI.
async fn serve_ui() -> Html<&'static str> {
    Html(UI_HTML)
}

/// POST /api/pick-folder — open a native desktop folder picker dialog.
async fn pick_folder() -> Json<serde_json::Value> {
    let path = tokio::task::spawn_blocking(|| {
        rfd::FileDialog::new().pick_folder()
    })
    .await
    .ok()
    .flatten()
    .map(|p| p.display().to_string())
    .unwrap_or_default();
    Json(json!({ "path": path }))
}

/// POST /api/scan — scan a directory and return JSON results.
async fn scan_handler(Json(req): Json<ScanRequest>) -> Response {
    let path = PathBuf::from(req.path);
    let scan_path = path.clone();
    let result = tokio::task::spawn_blocking(move || scan(&scan_path, req.include_hidden)).await;
    match result {
        Ok(Ok(root)) => {
            let mut rows = Vec::new();
            flatten(&root, 0, "", &mut rows);
            let stats = compute_stats(&rows, root.size);
            Json(json!({
                "path": path.display().to_string(),
                "total_size": root.size,
                "file_count": stats.file_count,
                "dir_count": stats.dir_count,
                "error_count": stats.error_count,
                "rows": rows,
                "largest_dirs": stats.largest_dirs,
                "largest_files": stats.largest_files,
            }))
            .into_response()
        }
        Ok(Err(e)) => err_response(e),
        Err(e) => err_response(io::Error::new(io::ErrorKind::Other, e.to_string())),
    }
}

/// GET /api/export — scan and return a downloadable report file.
async fn export_handler(Query(params): Query<HashMap<String, String>>) -> Response {
    let fmt = params.get("format").map(|s| s.as_str()).unwrap_or("txt");
    let path = PathBuf::from(
        params
            .get("path")
            .cloned()
            .unwrap_or_else(|| ".".to_string()),
    );
    let include_hidden = params.get("include_hidden").map(|s| s == "true").unwrap_or(false);

    let scan_path = path.clone();
    let root = match tokio::task::spawn_blocking(move || scan(&scan_path, include_hidden)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return err_response(e),
        Err(e) => return err_response(io::Error::new(io::ErrorKind::Other, e.to_string())),
    };

    match fmt {
        "csv" => export_as_response(&root, ExportFormat::Csv, "text/csv", "space-rs-report.csv"),
        "html" => {
            export_as_response(&root, ExportFormat::Html, "text/html", "space-rs-report.html")
        }
        "json" => {
            let mut rows = Vec::new();
            flatten(&root, 0, "", &mut rows);
            let payload = json!({
                "path": path.display().to_string(),
                "total_size": root.size,
                "rows": rows,
            });
            match serde_json::to_vec_pretty(&payload) {
                Ok(bytes) => response_with(bytes, "application/json", "space-rs-report.json"),
                Err(e) => err_response(io::Error::new(io::ErrorKind::Other, e.to_string())),
            }
        }
        "xlsx" => export_as_response(
            &root,
            ExportFormat::Xlsx,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            "space-rs-report.xlsx",
        ),
        _ => export_as_response(&root, ExportFormat::Txt, "text/plain", "space-rs-report.txt"),
    }
}

/// Render `root` to `fmt` in a temp directory and return the file bytes.
fn export_bytes(root: &Node, fmt: ExportFormat) -> io::Result<Vec<u8>> {
    let tmp_dir = std::env::temp_dir().join(format!(
        "space-rs-export-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&tmp_dir)?;
    let report_path = export_report(root, fmt, &tmp_dir)?;
    let bytes = fs::read(&report_path)?;
    let _ = fs::remove_file(&report_path);
    let _ = fs::remove_dir(&tmp_dir);
    Ok(bytes)
}

/// Build a downloadable HTTP response for a rendered report.
fn export_as_response(
    root: &Node,
    fmt: ExportFormat,
    content_type: &'static str,
    filename: &str,
) -> Response {
    match export_bytes(root, fmt) {
        Ok(bytes) => response_with(bytes, content_type, filename),
        Err(e) => err_response(e),
    }
}

/// Build an HTTP response with a file body and download headers.
fn response_with(bytes: Vec<u8>, content_type: &'static str, filename: &str) -> Response {
    let mut response = Response::new(Body::from(bytes));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_str(content_type).unwrap());
    response.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!("attachment; filename=\"{filename}\"")).unwrap(),
    );
    response
}

/// Build a 500 JSON error response.
fn err_response(e: io::Error) -> Response {
    let body = serde_json::to_string(&json!({ "error": e.to_string() })).unwrap();
    let mut response = Response::new(Body::from(body));
    response
        .headers_mut()
        .insert(header::CONTENT_TYPE, HeaderValue::from_str("application/json").unwrap());
    *response.status_mut() = StatusCode::INTERNAL_SERVER_ERROR;
    response
}

/// Interactive CLI when flags are passed but no path — skips already-specified
/// options and only prompts for the missing path (plus optional overrides).
fn interactive_cli_with_defaults() -> Option<Cli> {
    let parsed = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            // clap returns DisplayVersion/DisplayHelp for --version/--help;
            // print it and exit, matching Cli::parse() behavior.
            let _ = e.print();
            std::process::exit(e.exit_code());
        }
    };

    let path = match read_line(&format!(
        "Directory path to scan [{}]: ",
        parsed.path.display()
    )) {
        Ok(p) if p.is_empty() => parsed.path,
        Ok(p) => PathBuf::from(p),
        Err(_) => return None,
    };

    if !path.exists() {
        eprintln!("error: path does not exist: {}", path.display());
        return None;
    }

    Some(Cli {
        path,
        all: parsed.all,
        max_depth: parsed.max_depth,
        top: parsed.top,
        interactive: parsed.interactive,
        bytes: parsed.bytes,
        export: parsed.export,
        export_dir: parsed.export_dir,
        ui: parsed.ui,
    })
}

fn os_label() -> &'static str {
    match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    }
}

fn timestamp() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "now".to_string())
}

/// One flattened row of the scan tree, suitable for a report.
#[derive(Clone, Debug, Serialize)]
struct ReportRow {
    path: String,
    name: String,
    kind: NodeKind,
    size: u64,
    depth: usize,
    parent: String,
    symlink: bool,
    error: Option<String>,
}

/// Walk the scanned tree and emit one row per entry (fully recursive).
fn flatten(node: &Node, depth: usize, parent: &str, rows: &mut Vec<ReportRow>) {
    rows.push(ReportRow {
        path: node.path.display().to_string(),
        name: node.name.clone(),
        kind: node.kind,
        size: node.size,
        depth,
        parent: parent.to_string(),
        symlink: node.symlink,
        error: node.error.clone(),
    });
    for child in &node.children {
        flatten(child, depth + 1, &node.name, rows);
    }
}

/// Computed scan statistics for summary / visualization sections.
#[derive(Clone, Debug, Default, Serialize)]
#[allow(dead_code)]
struct ScanStats {
    total_size: u64,
    file_count: usize,
    dir_count: usize,
    error_count: usize,
    largest_files: Vec<ReportRow>,
    largest_dirs: Vec<ReportRow>,
    by_depth: Vec<(usize, u64)>, // (depth, total_size_at_depth)
}

/// Compute summary statistics from flattened report rows.
fn compute_stats(rows: &[ReportRow], total_size: u64) -> ScanStats {
    let mut stats = ScanStats {
        total_size,
        ..Default::default()
    };

    let mut files: Vec<&ReportRow> = Vec::new();
    let mut dirs: Vec<&ReportRow> = Vec::new();
    let mut depth_sizes: std::collections::BTreeMap<usize, u64> = std::collections::BTreeMap::new();

    for r in rows {
        match r.kind {
            NodeKind::File => {
                stats.file_count += 1;
                files.push(r);
            }
            NodeKind::Dir => {
                stats.dir_count += 1;
                dirs.push(r);
            }
        }
        if r.error.is_some() {
            stats.error_count += 1;
        }
        *depth_sizes.entry(r.depth).or_insert(0) += r.size;
    }

    files.sort_by_key(|a| std::cmp::Reverse(a.size));
    dirs.sort_by_key(|a| std::cmp::Reverse(a.size));

    stats.largest_files = files.into_iter().take(10).map(|r| (*r).clone()).collect();
    stats.largest_dirs = dirs.into_iter().take(10).map(|r| (*r).clone()).collect();

    for (d, s) in depth_sizes {
        stats.by_depth.push((d, s));
    }
    stats.by_depth.sort_by_key(|(d, _)| *d);

    stats
}

fn report_name(fmt: ExportFormat) -> String {
    let ext = match fmt {
        ExportFormat::Txt => "txt",
        ExportFormat::Csv => "csv",
        ExportFormat::Html => "html",
        ExportFormat::Xlsx => "xlsx",
    };
    format!("space-rs-report-{}.{}", timestamp(), ext)
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// ASCII bar for visualization (max 40 chars wide).
fn bar(size: u64, total: u64) -> String {
    if total == 0 || size == 0 {
        return String::new();
    }
    let width: usize = 40;
    let len = ((size as f64 / total as f64) * width as f64).round() as usize;
    let filled = "█".repeat(len.max(1));
    let empty = "░".repeat(width.saturating_sub(len));
    format!("{filled}{empty}")
}

fn percent(size: u64, total: u64) -> String {
    if total == 0 {
        return " 0.0%".to_string();
    }
    format!("{:>5.1}%", (size as f64 / total as f64) * 100.0)
}

fn export_txt(rows: &[ReportRow], total_size: u64, dir: &Path) -> io::Result<PathBuf> {
    let name = report_name(ExportFormat::Txt);
    let path = dir.join(&name);
    let stats = compute_stats(rows, total_size);
    let mut out = String::new();

    // ── Header ──
    out.push_str("╔════════════════════════════════════════════════════════════════╗\n");
    out.push_str("║           space-rs — Disk Usage Report                        ║\n");
    out.push_str("╚════════════════════════════════════════════════════════════════╝\n\n");

    // ── Summary ──
    out.push_str("┌──────────────────────────────────────────────────────────────┐\n");
    out.push_str("│ SUMMARY                                                      │\n");
    out.push_str("├──────────────────────────────────────────────────────────────┤\n");
    out.push_str(&format!(
        "│ Total size      : {:<42}│\n",
        format_size(total_size, false)
    ));
    out.push_str(&format!(
        "│ Folders         : {:<42}│\n",
        stats.dir_count
    ));
    out.push_str(&format!(
        "│ Files           : {:<42}│\n",
        stats.file_count
    ));
    if stats.error_count > 0 {
        out.push_str(&format!(
            "│ Errors          : {:<42}│\n",
            stats.error_count
        ));
    }
    out.push_str("└──────────────────────────────────────────────────────────────┘\n\n");

    // ── Top Largest Folders ──
    if !stats.largest_dirs.is_empty() {
        out.push_str("┌──────────────────────────────────────────────────────────────┐\n");
        out.push_str("│ TOP LARGEST FOLDERS                                          │\n");
        out.push_str("├──────────────────────────────────────────────────────────────┤\n");
        out.push_str("│ Size          %   Folder                                     │\n");
        out.push_str("├──────────────────────────────────────────────────────────────┤\n");
        for r in &stats.largest_dirs {
            out.push_str(&format!(
                "│ {:<12} {} {} {}{}\n",
                format_size(r.size, false),
                percent(r.size, total_size),
                bar(r.size, total_size),
                r.name,
                if r.symlink { " (symlink)" } else { "" }
            ));
        }
        out.push_str("└──────────────────────────────────────────────────────────────┘\n\n");
    }

    // ── Top Largest Files ──
    if !stats.largest_files.is_empty() {
        out.push_str("┌──────────────────────────────────────────────────────────────┐\n");
        out.push_str("│ TOP LARGEST FILES                                            │\n");
        out.push_str("├──────────────────────────────────────────────────────────────┤\n");
        out.push_str("│ Size          %   File                                       │\n");
        out.push_str("├──────────────────────────────────────────────────────────────┤\n");
        for r in &stats.largest_files {
            out.push_str(&format!(
                "│ {:<12} {} {} {}{}\n",
                format_size(r.size, false),
                percent(r.size, total_size),
                bar(r.size, total_size),
                r.name,
                if r.symlink { " (symlink)" } else { "" }
            ));
        }
        out.push_str("└──────────────────────────────────────────────────────────────┘\n\n");
    }

    // ── Full Tree ──
    out.push_str("┌──────────────────────────────────────────────────────────────┐\n");
    out.push_str("│ FULL SCAN TREE                                               │\n");
    out.push_str("├──────────────────────────────────────────────────────────────┤\n");
    out.push_str(&format!(
        "│ {:<6} {:<12} {:<6} {:<4} {}\n",
        "Depth", "Size", "Type", " ", "Path"
    ));
    out.push_str("├──────────────────────────────────────────────────────────────┤\n");
    for r in rows {
        let kind = if r.kind == NodeKind::Dir { "[D]" } else { "[F]" };
        let sym = if r.symlink { " ↪" } else { "" };
        let err = r.error.as_ref().map(|e| format!(" [ERROR: {e}]")).unwrap_or_default();
        out.push_str(&format!(
            "│ {:<6} {:<12} {:<6} {}{}{}{}\n",
            r.depth,
            format_size(r.size, false),
            kind,
            "    ".repeat(r.depth),
            r.name,
            sym,
            err
        ));
    }
    out.push_str("└──────────────────────────────────────────────────────────────┘\n");

    fs::write(&path, out)?;
    Ok(path)
}

fn export_csv(rows: &[ReportRow], total_size: u64, dir: &Path) -> io::Result<PathBuf> {
    let name = report_name(ExportFormat::Csv);
    let path = dir.join(&name);
    let stats = compute_stats(rows, total_size);
    let mut out = String::new();

    // ── Summary block ──
    out.push_str("# space-rs Disk Usage Report\n");
    out.push_str(&format!("# Total size,{}\n", format_size(total_size, false)));
    out.push_str(&format!("# Folders,{}\n", stats.dir_count));
    out.push_str(&format!("# Files,{}\n", stats.file_count));
    if stats.error_count > 0 {
        out.push_str(&format!("# Errors,{}\n", stats.error_count));
    }
    out.push_str("#\n");

    // ── Largest folders ──
    if !stats.largest_dirs.is_empty() {
        out.push_str("# TOP LARGEST FOLDERS\n");
        out.push_str("# size_human,size_bytes,name\n");
        for r in &stats.largest_dirs {
            out.push_str(&format!(
                "# {},{},{}\n",
                format_size(r.size, false),
                r.size,
                r.name.replace('"', "\"\"")
            ));
        }
        out.push_str("#\n");
    }

    // ── Largest files ──
    if !stats.largest_files.is_empty() {
        out.push_str("# TOP LARGEST FILES\n");
        out.push_str("# size_human,size_bytes,name\n");
        for r in &stats.largest_files {
            out.push_str(&format!(
                "# {},{},{}\n",
                format_size(r.size, false),
                r.size,
                r.name.replace('"', "\"\"")
            ));
        }
        out.push_str("#\n");
    }

    // ── Detail table ──
    out.push_str("depth,parent,name,path,type,size_bytes,size_human,pct_of_total,symlink,error\n");
    for r in rows {
        let kind = if r.kind == NodeKind::Dir { "Dir" } else { "File" };
        let sym = if r.symlink { "yes" } else { "no" };
        let err = r.error.as_ref().map(|e| format!("\"{}\"", e.replace('"', "\"\""))).unwrap_or_default();
        let path_esc = format!("\"{}\"", r.path.replace('"', "\"\""));
        let name_esc = format!("\"{}\"", r.name.replace('"', "\"\""));
        let parent_esc = format!("\"{}\"", r.parent.replace('"', "\"\""));
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            r.depth, parent_esc, name_esc, path_esc, kind, r.size,
            format_size(r.size, false),
            percent(r.size, total_size),
            sym, err
        ));
    }
    out.push_str(&format!(
        "\nTOTAL,,,,, {}, {},,,\n",
        total_size,
        format_size(total_size, false)
    ));
    fs::write(&path, out)?;
    Ok(path)
}

fn export_html(rows: &[ReportRow], total_size: u64, dir: &Path) -> io::Result<PathBuf> {
    let name = report_name(ExportFormat::Html);
    let path = dir.join(&name);
    let stats = compute_stats(rows, total_size);

    let mut file_count = 0usize;
    let mut dir_count = 0usize;
    let mut body = String::new();
    for r in rows {
        match r.kind {
            NodeKind::Dir => dir_count += 1,
            NodeKind::File => file_count += 1,
        }
        let (row_class, icon, kind) = match r.kind {
            NodeKind::Dir => ("dir", "📁", "Folder"),
            NodeKind::File => ("file", "📄", "File"),
        };
        let sym = if r.symlink { " <span class='sym'>↪ symlink</span>" } else { "" };
        let err = r
            .error
            .as_ref()
            .map(|e| format!(" <span class='err'>[ERROR: {e}]</span>"))
            .unwrap_or_default();
        let indent = r.depth * 24;
        let pct = percent(r.size, total_size);
        let bar_width = if total_size == 0 { 0 } else {
            ((r.size as f64 / total_size as f64) * 200.0).round() as usize
        };
        let bar_html = if bar_width > 0 {
            format!(
                "<div class='bar-container'><div class='bar {}' style='width:{}px'></div></div>",
                if r.kind == NodeKind::Dir { "dir-bar" } else { "file-bar" },
                bar_width.clamp(1, 200)
            )
        } else {
            String::new()
        };
        body.push_str(&format!(
            "<tr class='{row_class}'>
                <td class='depth' style='padding-left:{indent}px'>{icon}</td>
                <td class='kind'>{kind}</td>
                <td class='size'><div class='size-wrap'><span class='size-val'>{}</span> <span class='size-pct'>{}</span></div>{}</td>
                <td class='bytes'>{}</td>
                <td class='depth'>{}</td>
                <td class='parent'>{}</td>
                <td class='path' title='{}'>{}{}{}</td>
            </tr>",
            format_size(r.size, false),
            pct,
            bar_html,
            r.size,
            r.depth,
            r.parent,
            r.path,      // title: full path of the file/folder
            r.path,      // full path (not just the name)
            sym,
            err
        ));
    }

    // ── Top folders HTML ──
    let mut top_dirs_html = String::new();
    if !stats.largest_dirs.is_empty() {
        top_dirs_html.push_str("<div class='top-section'>");
        top_dirs_html.push_str("<h2>📁 Top Largest Folders</h2>");
        top_dirs_html.push_str("<table class='top-table'><thead><tr><th>Size</th><th>%</th><th>Folder</th><th>Visual</th></tr></thead><tbody>");
        for r in &stats.largest_dirs {
            let pct = percent(r.size, total_size);
            let bar_width = if total_size == 0 { 0 } else {
                ((r.size as f64 / total_size as f64) * 200.0).round() as usize
            };
            top_dirs_html.push_str(&format!(
                "<tr><td class='size-val'>{}</td><td class='size-pct'>{}</td><td>{}</td><td><div class='bar-container'><div class='bar dir-bar' style='width:{}px'></div></div></td></tr>",
                format_size(r.size, false),
                pct,
                r.name,
                bar_width.clamp(1, 200)
            ));
        }
        top_dirs_html.push_str("</tbody></table></div>");
    }

    // ── Top files HTML ──
    let mut top_files_html = String::new();
    if !stats.largest_files.is_empty() {
        top_files_html.push_str("<div class='top-section'>");
        top_files_html.push_str("<h2>📄 Top Largest Files</h2>");
        top_files_html.push_str("<table class='top-table'><thead><tr><th>Size</th><th>%</th><th>File</th><th>Visual</th></tr></thead><tbody>");
        for r in &stats.largest_files {
            let pct = percent(r.size, total_size);
            let bar_width = if total_size == 0 { 0 } else {
                ((r.size as f64 / total_size as f64) * 200.0).round() as usize
            };
            top_files_html.push_str(&format!(
                "<tr><td class='size-val'>{}</td><td class='size-pct'>{}</td><td>{}</td><td><div class='bar-container'><div class='bar file-bar' style='width:{}px'></div></div></td></tr>",
                format_size(r.size, false),
                pct,
                r.name,
                bar_width.clamp(1, 200)
            ));
        }
        top_files_html.push_str("</tbody></table></div>");
    }

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8">
<meta name="viewport" content="width=device-width, initial-scale=1.0">
<title>space-rs Disk Usage Report</title>
<style>
    :root {{
        --bg: #f8f9fa;
        --card: #ffffff;
        --text: #1a1a2e;
        --muted: #6c757d;
        --dir: #4a90d9;
        --file: #9aa5b1;
        --border: #e1e4e8;
        --err: #e74c3c;
        --accent: #2ecc71;
    }}
    @media (prefers-color-scheme: dark) {{
        :root {{ --bg: #0f172a; --card: #1e293b; --text: #f8fafc; --muted: #94a3b8; --dir: #3b82f6; --file: #64748b; --border: #334155; --err: #ef4444; --accent: #10b981; }}
    }}
    * {{ box-sizing: border-box; }}
    body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif; background: var(--bg); color: var(--text); margin: 0; padding: 32px; line-height: 1.6; }}
    h1 {{ font-size: 32px; margin: 0 0 8px 0; font-weight: 700; letter-spacing: -0.5px; }}
    .subtitle {{ color: var(--muted); font-size: 16px; margin-bottom: 32px; }}
    .header {{ display: flex; justify-content: space-between; align-items: flex-start; margin-bottom: 32px; flex-wrap: wrap; gap: 20px; }}
    .header h1 {{ margin: 0; }}
    .scan-info {{ color: var(--muted); font-size: 14px; }}
    .summary {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 16px; margin-bottom: 32px; }}
    .stat {{ background: var(--card); border: 1px solid var(--border); border-radius: 16px; padding: 24px; box-shadow: 0 4px 6px -1px rgba(0,0,0,0.05), 0 2px 4px -1px rgba(0,0,0,0.03); }}
    .stat .label {{ font-size: 11px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.8px; margin-bottom: 8px; font-weight: 600; }}
    .stat .value {{ font-size: 34px; font-weight: 800; margin: 0; letter-spacing: -1px; }}
    .stat .value.files {{ color: var(--dir); }}
    .stat .value.dirs {{ color: var(--accent); }}
    .stat .value.errors {{ color: var(--err); }}
    h2 {{ font-size: 20px; margin: 0 0 16px 0; color: var(--text); border-left: 4px solid var(--dir); padding-left: 12px; }}
    table {{ width: 100%; border-collapse: collapse; background: var(--card); border: 1px solid var(--border); border-radius: 16px; overflow: hidden; box-shadow: 0 4px 6px -1px rgba(0,0,0,0.05); }}
    th {{ text-align: left; font-size: 11px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.8px; padding: 16px 20px; border-bottom: 1px solid var(--border); background: #fafafa; font-weight: 600; }}
    @media (prefers-color-scheme: dark) {{ th {{ background: #2d3748; }} }}
    td {{ padding: 14px 20px; border-bottom: 1px solid var(--border); font-size: 14px; }}
    tr:last-child td {{ border-bottom: none; }}
    tr:hover {{ background: #f8fafc; }}
    @media (prefers-color-scheme: dark) {{ tr:hover {{ background: #334155; }} }}
    tr.dir .kind {{ color: var(--dir); font-weight: 700; }}
    tr.file .kind {{ color: var(--file); }}
    td.size {{ font-weight: 700; white-space: nowrap; }}
    td.size-val {{ font-size: 16px; font-weight: 800; white-space: nowrap; }}
    td.size-pct {{ font-size: 12px; color: var(--muted); white-space: nowrap; }}
    td.bytes {{ color: var(--muted); font-size: 11px; font-family: monospace; white-space: nowrap; }}
    td.depth {{ width: 48px; color: var(--muted); }}
    td.kind {{ width: 72px; }}
    td.path {{ overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
    .sym {{ color: var(--muted); font-size: 12px; }}
    .err {{ color: var(--err); font-size: 12px; font-weight: 700; }}
    .bar-container {{ height: 16px; background: rgba(0,0,0,0.08); border-radius: 8px; overflow: hidden; width: 200px; }}
    .bar {{ height: 100%; border-radius: 8px; transition: width 0.3s ease; }}
    .bar.dir-bar {{ background: linear-gradient(90deg, var(--dir), #6fb4e8); }}
    .bar.file-bar {{ background: linear-gradient(90deg, var(--accent), #5ed9a8); }}
    @media (prefers-color-scheme: dark) {{
        .bar-container {{ background: rgba(255,255,255,0.08); }}
        .bar.dir-bar {{ background: linear-gradient(90deg, #3b82f6, #60a5fa); }}
        .bar.file-bar {{ background: linear-gradient(90deg, #10b981, #34d399); }}
    }}
    .top-section {{ background: var(--card); border: 1px solid var(--border); border-radius: 16px; padding: 24px; margin-bottom: 24px; box-shadow: 0 4px 6px -1px rgba(0,0,0,0.05); }}
    .top-table {{ width: 100%; border: none; box-shadow: none; }}
    .top-table th {{ background: transparent; border-bottom: 2px solid var(--border); }}
    .top-table td {{ font-size: 14px; padding: 12px 16px; }}
    .top-table tr:hover {{ background: transparent; }}
    .top-table tr.selected {{ background: #e3f2fd; }}
    @media (prefers-color-scheme: dark) {{ .top-table tr.selected {{ background: #1e3a8a; }} }}
    .top-table .size-val {{ font-size: 15px; }}
    .top-table .size-pct {{ font-size: 11px; }}
    .note {{ margin-top: 32px; padding: 20px; background: var(--card); border: 1px solid var(--border); border-radius: 12px; color: var(--muted); font-size: 13px; }}
    .note b {{ color: var(--text); }}
    .section-title {{ font-size: 16px; font-weight: 700; margin: 32px 0 16px 0; color: var(--text); display: flex; align-items: center; gap: 8px; }}
    .section-title .count {{ color: var(--muted); font-weight: 400; font-size: 13px; }}
    @media (max-width: 768px) {{
        body {{ padding: 16px; }}
        h1 {{ font-size: 24px; }}
        .summary {{ grid-template-columns: 1fr; }}
        .stat .value {{ font-size: 24px; }}
    }}
</style>
</head>
<body>
<div class="header">
    <div>
        <h1>💾 space-rs — Disk Usage Report</h1>
        <p class="subtitle">Generated by space-rs • scanned path • total size {total_size}</p>
    </div>
    <div class="scan-info">
        <p><b>Format:</b> HTML</p>
        <p><b>OS:</b> {os_label}</p>
    </div>
</div>

<div class="summary">
    <div class="stat"><div class="label">Total size</div><div class="value">{total_human}</div></div>
    <div class="stat"><div class="label">Folders</div><div class="value dirs">{dir_count}</div></div>
    <div class="stat"><div class="label">Files</div><div class="value files">{file_count}</div></div>
    <div class="stat"><div class="label">Errors</div><div class="value errors">{error_count}</div></div>
</div>

{top_dirs_html}
{top_files_html}

<h2 class="section-title">📊 Full Scan Tree <span class="count">({row_count} entries)</span></h2>
<table>
<thead><tr>
    <th style="width:48px">Item</th>
    <th style="width:72px">Type</th>
    <th style="width:160px">Size</th>
    <th style="width:100px">% of Total</th>
    <th style="width:100px">Size (bytes)</th>
    <th style="width:60px">Depth</th>
    <th>Parent</th>
    <th>Path</th>
</tr></thead>
<tbody>{body}</tbody>
</table>

<p class="note"><b>Tip:</b> Open this file in any browser, then use <b>Print → Save as PDF</b> to create a PDF report. Open the <code>.csv</code> version in Excel and use <b>Save As → Excel Workbook (.xlsx)</b>.</p>
</body>
</html>"#,
        total_size = format_size(total_size, false),
        total_human = format_size(total_size, false),
        os_label = os_label(),
        error_count = stats.error_count,
        row_count = rows.len(),
    );

    fs::write(&path, html)?;
    Ok(path)
}

fn export_report(
    root: &Node,
    fmt: ExportFormat,
    dir: &Path,
) -> io::Result<PathBuf> {
    ensure_dir(dir)?;
    let mut rows = Vec::new();
    flatten(root, 0, "", &mut rows);
    let total_size = root.size;
    match fmt {
        ExportFormat::Txt => export_txt(&rows, total_size, dir),
        ExportFormat::Csv => export_csv(&rows, total_size, dir),
        ExportFormat::Html => export_html(&rows, total_size, dir),
        ExportFormat::Xlsx => export_xlsx(root, total_size, dir)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e.to_string())),
    }
}

/// Real Excel workbook (.xlsx) with summary, largest folders/files and a full tree sheet,
/// including bar charts for visualisation.
fn export_xlsx(
    root: &Node,
    total_size: u64,
    dir: &Path,
) -> Result<PathBuf, rust_xlsxwriter::XlsxError> {
    let name = report_name(ExportFormat::Xlsx);
    let path = dir.join(&name);

    let mut rows = Vec::new();
    flatten(root, 0, "", &mut rows);
    let stats = compute_stats(&rows, total_size);

    let mut workbook = Workbook::new();

    // ---- Summary sheet ----
    {
        let sheet = workbook.add_worksheet();
        sheet.set_name("Summary")?;
        sheet.write_string(0, 0, "space-rs — Disk Usage Report")?;
        sheet.write_string(1, 0, "Scanned path")?;
        sheet.write_string(1, 1, &root.path.display().to_string())?;
        sheet.write_string(2, 0, "Total size")?;
        sheet.write_string(2, 1, &format_size(total_size, false))?;
        sheet.write_number(2, 2, total_size as f64)?;
        sheet.write_string(3, 0, "Folders")?;
        sheet.write_number(3, 1, stats.dir_count as f64)?;
        sheet.write_string(4, 0, "Files")?;
        sheet.write_number(4, 1, stats.file_count as f64)?;
        if stats.error_count > 0 {
            sheet.write_string(5, 0, "Errors")?;
            sheet.write_number(5, 1, stats.error_count as f64)?;
        }
        sheet.write_string(6, 0, "Generated")?;
        sheet.write_string(6, 1, &timestamp())?;
        sheet.set_column_width(0, 22)?;
        sheet.set_column_width(1, 60)?;
    }

    // ---- Largest Folders sheet with chart ----
    let dir_count = stats.largest_dirs.len();
    {
        let sheet = workbook.add_worksheet();
        sheet.set_name("Largest Folders")?;
        sheet.write_string(0, 0, "Folder")?;
        sheet.write_string(0, 1, "Size (bytes)")?;
        sheet.write_string(0, 2, "Size")?;
        sheet.write_string(0, 3, "% of Total")?;
        sheet.write_string(0, 4, "Full Path")?;
        let mut r: u32 = 1;
        for entry in &stats.largest_dirs {
            sheet.write_string(r, 0, &entry.name)?;
            sheet.write_number(r, 1, entry.size as f64)?;
            sheet.write_string(r, 2, &format_size(entry.size, false))?;
            sheet.write_string(r, 3, &percent(entry.size, total_size))?;
            sheet.write_string(r, 4, &entry.path)?;
            r += 1;
        }
        if dir_count > 0 {
            let mut chart = Chart::new(ChartType::Bar);
            let last = dir_count as u32; // data rows 1..=dir_count
            chart
                .add_series()
                .set_categories(("Largest Folders", 1u32, 0u16, last, 0u16))
                .set_values(("Largest Folders", 1u32, 1u16, last, 1u16));
            chart.title().set_name("Largest Folders by Size");
            sheet.insert_chart(2, 6, &chart)?;
        }
        sheet.set_column_width(0, 30)?;
        sheet.set_column_width(4, 60)?;
    }

    // ---- Largest Files sheet with chart ----
    let file_count = stats.largest_files.len();
    {
        let sheet = workbook.add_worksheet();
        sheet.set_name("Largest Files")?;
        sheet.write_string(0, 0, "File")?;
        sheet.write_string(0, 1, "Size (bytes)")?;
        sheet.write_string(0, 2, "Size")?;
        sheet.write_string(0, 3, "% of Total")?;
        sheet.write_string(0, 4, "Full Path")?;
        let mut r: u32 = 1;
        for entry in &stats.largest_files {
            sheet.write_string(r, 0, &entry.name)?;
            sheet.write_number(r, 1, entry.size as f64)?;
            sheet.write_string(r, 2, &format_size(entry.size, false))?;
            sheet.write_string(r, 3, &percent(entry.size, total_size))?;
            sheet.write_string(r, 4, &entry.path)?;
            r += 1;
        }
        if file_count > 0 {
            let mut chart = Chart::new(ChartType::Bar);
            let last = file_count as u32;
            chart
                .add_series()
                .set_categories(("Largest Files", 1u32, 0u16, last, 0u16))
                .set_values(("Largest Files", 1u32, 1u16, last, 1u16));
            chart.title().set_name("Largest Files by Size");
            sheet.insert_chart(2, 6, &chart)?;
        }
        sheet.set_column_width(0, 30)?;
        sheet.set_column_width(4, 60)?;
    }

    // ---- Full Tree sheet ----
    {
        let sheet = workbook.add_worksheet();
        sheet.set_name("Full Tree")?;
        sheet.write_string(0, 0, "Depth")?;
        sheet.write_string(0, 1, "Type")?;
        sheet.write_string(0, 2, "Size (bytes)")?;
        sheet.write_string(0, 3, "Size")?;
        sheet.write_string(0, 4, "% of Total")?;
        sheet.write_string(0, 5, "Name")?;
        sheet.write_string(0, 6, "Full Path")?;
        let mut r: u32 = 1;
        for entry in &rows {
            sheet.write_number(r, 0, entry.depth as f64)?;
            sheet.write_string(
                r,
                1,
                if entry.kind == NodeKind::Dir { "Dir" } else { "File" },
            )?;
            sheet.write_number(r, 2, entry.size as f64)?;
            sheet.write_string(r, 3, &format_size(entry.size, false))?;
            sheet.write_string(r, 4, &percent(entry.size, total_size))?;
            sheet.write_string(r, 5, &entry.name)?;
            sheet.write_string(r, 6, &entry.path)?;
            r += 1;
        }
        sheet.set_column_width(6, 80)?;
    }

    workbook.save(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("space-rs-test-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(dir: &Path, name: &str, bytes: u64) -> io::Result<PathBuf> {
        let p = dir.join(name);
        fs::write(&p, vec![0u8; bytes as usize])?;
        Ok(p)
    }

    #[test]
    fn scan_computes_recursive_sizes_and_sorts() {
        let dir = test_dir("sizes");
        write_file(&dir, "a.txt", 100).unwrap();
        let sub = dir.join("sub");
        fs::create_dir(&sub).unwrap();
        write_file(&sub, "b.txt", 200).unwrap();
        write_file(&sub, "c.txt", 300).unwrap();

        let root = scan(&dir, false).unwrap();
        // directory metadata size is included on top of the children's bytes
        assert!(root.size >= 600);
        assert_eq!(root.kind, NodeKind::Dir);
        assert_eq!(root.children.len(), 2);
        // sorted by size descending: sub (500) first, then a.txt (100)
        assert_eq!(root.children[0].name, "sub");
        assert!(root.children[0].size >= 500);
        assert_eq!(root.children[1].name, "a.txt");
        assert_eq!(root.children[1].size, 100);

        assert_eq!(root.children[0].children.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hidden_files_are_skipped_by_default() {
        let dir = test_dir("hidden");
        write_file(&dir, "visible.txt", 50).unwrap();
        write_file(&dir, ".hidden", 999).unwrap();

        let root = scan(&dir, false).unwrap();
        assert!(root.size >= 50);
        assert_eq!(root.children.len(), 1);
        assert_eq!(root.children[0].name, "visible.txt");

        let root = scan(&dir, true).unwrap();
        assert!(root.size >= 1049);
        assert_eq!(root.children.len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_path_scanned_directly() {
        let dir = test_dir("single");
        let f = write_file(&dir, "single.bin", 42).unwrap();

        let node = scan(&f, false).unwrap();
        assert_eq!(node.kind, NodeKind::File);
        assert_eq!(node.size, 42);
        assert!(node.children.is_empty());
        drop(f);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_bytes_and_human() {
        assert_eq!(format_size(0, true), "0 B");
        assert_eq!(format_size(1024, true), "1024 B");
        assert!(format_size(1024, false).contains("KiB"));
    }
}
