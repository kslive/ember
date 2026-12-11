//! `ember-mcp` — MCP stdio server for AI agents (Claude Code, Codex, Cursor, …) over the
//! user's Ember meetings. Read-only, local, no network.
//!
//!   ember-mcp [--db PATH]
//!
//! Register it with an agent, e.g. `claude mcp add -s user ember -- "<Ember.app>/Contents/MacOS/ember-mcp"`.

use std::io::IsTerminal;
use std::path::PathBuf;

use ember_mcp::db::Db;
use ember_mcp::server::Server;

const USAGE: &str = "ember-mcp — read-only MCP server (stdio) over your Ember meetings.

Usage: ember-mcp [--db PATH]

  --db PATH     meeting database (default: the app's ember.sqlite)
  --version     print the version
  -h, --help    this help

Add it to an agent, for example:
  claude mcp add -s user ember -- <path-to>/ember-mcp
  codex mcp add ember -- <path-to>/ember-mcp
Agents can read meetings only while Ember → Settings → Integrations → “Agent access to meetings” is on.";

fn main() {
    let mut db: Option<PathBuf> = None;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--db") => match args.next() {
                Some(p) => db = Some(PathBuf::from(p)),
                None => fail("--db needs a path"),
            },
            Some("--version") => {
                println!("ember-mcp {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return;
            }
            _ => fail(&format!("unknown argument {a:?}")),
        }
    }
    let id = ember_mcp::identity();
    let db = db.unwrap_or_else(|| ember_mcp::default_db_path(id));
    let domain = ember_mcp::prefs_domain(id);
    if std::io::stdin().is_terminal() {
        eprintln!("ember-mcp: MCP stdio server for {} ({}). Waiting for JSON-RPC on stdin; Ctrl-D to quit.", id.app_name, db.display());
    }
    let mut server = Server::new(Db::new(db), Box::new(move || ember_mcp::access_enabled(&domain)));
    let stdin = std::io::stdin().lock();
    let stdout = std::io::stdout().lock();
    if let Err(e) = server.run(stdin, stdout) {
        // Broken pipe = the client went away: a normal shutdown.
        if e.kind() != std::io::ErrorKind::BrokenPipe {
            eprintln!("ember-mcp: {e}");
            std::process::exit(1);
        }
    }
}

fn fail(msg: &str) -> ! {
    eprintln!("ember-mcp: {msg}\n\n{USAGE}");
    std::process::exit(2);
}
