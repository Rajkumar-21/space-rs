//! space-rs — a Space Sniffer–style disk usage explorer.
//!
//! Scan a directory tree, print file/folder sizes, and drill down interactively.
//! Auto-detects the OS (Windows / macOS / Linux) and handles each gracefully.

use clap::{CommandFactory, Parser};
use humansize::{format_size as hs_format_size, BINARY};
use std::cmp::Reverse;
use std::fs;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    })
}

fn main() {
    let cli = if std::env::args().len() <= 1 {
        match interactive_cli() {
            Some(c) => c,
            None => return,
        }
    } else {
        Cli::parse()
    };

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
                        eprintln!("report written → {}", report_path.display());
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
                eprintln!(
                    "\nTotal: {}  ({} bytes)",
                    format_size(root.size, cli.bytes),
                    root.size
                );
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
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
#[derive(Clone, Debug)]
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

fn report_name(fmt: ExportFormat) -> String {
    let ext = match fmt {
        ExportFormat::Txt => "txt",
        ExportFormat::Csv => "csv",
        ExportFormat::Html => "html",
    };
    format!("space-rs-report-{}.{}", timestamp(), ext)
}

fn ensure_dir(dir: &Path) -> io::Result<()> {
    if !dir.exists() {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

fn export_txt(rows: &[ReportRow], total_size: u64, dir: &Path) -> io::Result<PathBuf> {
    let name = report_name(ExportFormat::Txt);
    let path = dir.join(&name);
    let mut out = String::new();
    out.push_str("space-rs Disk Usage Report\n");
    out.push_str("============================\n\n");
    out.push_str(&format!("Total size: {}\n\n", format_size(total_size, false)));
    out.push_str(&format!(
        "{:<6} {:<10} {:<6} {}\n",
        "Depth", "Size", "Type", "Path"
    ));
    out.push_str(&format!("{:<6} {:<10} {:<6} {}\n", "-".repeat(6), "-".repeat(10), "-".repeat(4), "-".repeat(4)));
    for r in rows {
        let kind = if r.kind == NodeKind::Dir { "[D]" } else { "[F]" };
        let sym = if r.symlink { " (symlink)" } else { "" };
        let err = r.error.as_ref().map(|e| format!(" [ERROR: {e}]")).unwrap_or_default();
        out.push_str(&format!(
            "{:<6} {:<10} {:<6} {}{}{}{}\n",
            r.depth,
            format_size(r.size, false),
            kind,
            "    ".repeat(r.depth),
            r.name,
            sym,
            err
        ));
    }
    fs::write(&path, out)?;
    Ok(path)
}

fn export_csv(rows: &[ReportRow], total_size: u64, dir: &Path) -> io::Result<PathBuf> {
    let name = report_name(ExportFormat::Csv);
    let path = dir.join(&name);
    let mut out = String::new();
    out.push_str("depth,parent,name,path,type,size_bytes,size_human,symlink,error\n");
    for r in rows {
        let kind = if r.kind == NodeKind::Dir { "Dir" } else { "File" };
        let sym = if r.symlink { "yes" } else { "no" };
        let err = r.error.as_ref().map(|e| format!("\"{}\"", e.replace('"', "\"\""))).unwrap_or_default();
        let path_esc = format!("\"{}\"", r.path.replace('"', "\"\""));
        let name_esc = format!("\"{}\"", r.name.replace('"', "\"\""));
        let parent_esc = format!("\"{}\"", r.parent.replace('"', "\"\""));
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\n",
            r.depth, parent_esc, name_esc, path_esc, kind, r.size,
            format_size(r.size, false), sym, err
        ));
    }
    out.push_str(&format!(
        "\nTOTAL,,,,, {}, {},,\n",
        total_size,
        format_size(total_size, false)
    ));
    fs::write(&path, out)?;
    Ok(path)
}

fn export_html(rows: &[ReportRow], total_size: u64, dir: &Path) -> io::Result<PathBuf> {
    let name = report_name(ExportFormat::Html);
    let path = dir.join(&name);

    let mut body = String::new();
    let mut file_count = 0usize;
    let mut dir_count = 0usize;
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
        body.push_str(&format!(
            "<tr class='{row_class}'>
                <td class='depth' style='padding-left:{indent}px'>{icon}</td>
                <td class='kind'>{kind}</td>
                <td class='size'>{}</td>
                <td class='bytes'>{}</td>
                <td class='depth'>{}</td>
                <td class='parent'>{}</td>
                <td class='path'>{}{}{}</td>
            </tr>",
            format_size(r.size, false),
            r.size,
            r.depth,
            r.parent,
            r.name,
            sym,
            err
        ));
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
        --bg: #f5f5f7;
        --card: #ffffff;
        --text: #1d1d1f;
        --muted: #86868b;
        --dir: #007aff;
        --file: #8e8e93;
        --border: #d2d2d7;
        --err: #ff3b30;
    }}
    @media (prefers-color-scheme: dark) {{
        :root {{ --bg: #1c1c1e; --card: #2c2c2e; --text: #f5f5f7; --muted: #a1a1a6; --dir: #0a84ff; --file: #8e8e93; --border: #3a3a3c; }}
    }}
    * {{ box-sizing: border-box; }}
    body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif; background: var(--bg); color: var(--text); margin: 0; padding: 24px; }}
    h1 {{ font-size: 24px; margin: 0 0 8px 0; }}
    .subtitle {{ color: var(--muted); font-size: 14px; margin-bottom: 24px; }}
    .summary {{ display: flex; gap: 16px; margin-bottom: 24px; flex-wrap: wrap; }}
    .stat {{ background: var(--card); border: 1px solid var(--border); border-radius: 12px; padding: 16px 20px; min-width: 150px; box-shadow: 0 1px 3px rgba(0,0,0,0.06); }}
    .stat .label {{ font-size: 12px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.5px; }}
    .stat .value {{ font-size: 28px; font-weight: 700; margin-top: 6px; }}
    table {{ width: 100%; border-collapse: collapse; background: var(--card); border: 1px solid var(--border); border-radius: 12px; overflow: hidden; }}
    th {{ text-align: left; font-size: 12px; color: var(--muted); text-transform: uppercase; letter-spacing: 0.5px; padding: 12px 16px; border-bottom: 1px solid var(--border); background: #f2f2f7; }}
    @media (prefers-color-scheme: dark) {{ th {{ background: #3a3a3c; }} }}
    td {{ padding: 10px 16px; border-bottom: 1px solid var(--border); font-size: 14px; }}
    tr:last-child td {{ border-bottom: none; }}
    tr.dir .kind {{ color: var(--dir); font-weight: 600; }}
    tr.file .kind {{ color: var(--file); }}
    td.size {{ font-weight: 600; white-space: nowrap; }}
    td.bytes {{ color: var(--muted); font-size: 12px; font-family: monospace; white-space: nowrap; }}
    td.depth {{ width: 44px; }}
    td.kind {{ width: 70px; }}
    td.path {{ overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
    .sym {{ color: var(--muted); font-size: 12px; }}
    .err {{ color: var(--err); font-size: 12px; font-weight: 600; }}
    .note {{ margin-top: 20px; font-size: 13px; color: var(--muted); }}
    .note b {{ color: var(--text); }}
</style>
</head>
<body>
<h1>💾 space-rs — Disk Usage Report</h1>
<p class="subtitle">Generated by space-rs • scanned "{root_name}" • total size {total_size}</p>
<div class="summary">
    <div class="stat"><div class="label">Total size</div><div class="value">{total_human}</div></div>
    <div class="stat"><div class="label">Folders</div><div class="value">{dir_count}</div></div>
    <div class="stat"><div class="label">Files</div><div class="value">{file_count}</div></div>
</div>
<table>
<thead><tr>
    <th style="width:44px">Item</th>
    <th style="width:70px">Type</th>
    <th style="width:140px">Size</th>
    <th style="width:120px">Size (bytes)</th>
    <th style="width:60px">Depth</th>
    <th>Parent</th>
    <th>Path</th>
</tr></thead>
<tbody>{body}</tbody>
</table>
<p class="note"><b>Tip:</b> Open this file in any browser, then use <b>Print → Save as PDF</b> to create a PDF report. Open the <code>.csv</code> version in Excel and use <b>Save As → Excel Workbook (.xlsx)</b>.</p>
</body>
</html>"#,
        root_name = "root",
        total_size = format_size(total_size, false),
        total_human = format_size(total_size, false),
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
    }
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
