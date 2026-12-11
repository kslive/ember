//! Settings → Integrations → «ИИ-агенты (MCP)»: the opt-in switch of the bundled `ember-mcp`
//! server (`ember.agentAccess`, re-read by the server on every tool call) and ready-to-paste
//! connection snippets for common agents, each with a copy button and «Скопировано» feedback.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use ember_design::prelude::*;
use ember_platform::flavor::{Flavor, identity};
use ember_ui::prelude::*;

use super::components::*;

/// Agents with a ready-made snippet, in picker order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    ClaudeCode,
    Codex,
    Gemini,
    Cursor,
    Json,
}

impl Agent {
    pub const ALL: [Agent; 5] = [Agent::ClaudeCode, Agent::Codex, Agent::Gemini, Agent::Cursor, Agent::Json];

    pub fn label(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Gemini => "Gemini",
            Agent::Cursor => "Cursor",
            Agent::Json => "JSON",
        }
    }

    fn hint_key(self) -> &'static str {
        match self {
            Agent::ClaudeCode | Agent::Codex | Agent::Gemini => "settings2.mcp.hint.cli",
            Agent::Cursor => "settings2.mcp.hint.cursor",
            Agent::Json => "settings2.mcp.hint.json",
        }
    }
}

/// `ember-mcp` next to the running executable when Ember runs from its bundle
/// (`…/Ember.app/Contents/MacOS/ember-mcp`, stable across OTA updates); otherwise the
/// installed location of this flavor.
pub fn server_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && exe.parent().is_some_and(|p| p.ends_with("Contents/MacOS"))
    {
        return exe.with_file_name("ember-mcp");
    }
    match identity().flavor {
        Flavor::Prod => PathBuf::from("/Applications/Ember.app/Contents/MacOS/ember-mcp"),
        Flavor::Dev => std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("Applications/Ember RS.app/Contents/MacOS/ember-mcp"),
    }
}

/// Name of the server entry in the agent's config (`ember`; `ember-rs` for the dev build, so
/// both can be registered side by side).
pub fn server_name() -> &'static str {
    match identity().flavor {
        Flavor::Prod => "ember",
        Flavor::Dev => "ember-rs",
    }
}

/// POSIX single-quoting (paths with spaces: `Ember RS.app`).
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn json_str(s: &str) -> String {
    serde_json::Value::String(s.to_string()).to_string()
}

/// The copyable snippet registering `path` as stdio server `name` with `agent`.
pub fn snippet(agent: Agent, path: &str, name: &str) -> String {
    let q = shell_quote(path);
    match agent {
        Agent::ClaudeCode => format!("claude mcp add -s user {name} -- {q}"),
        Agent::Codex => format!("codex mcp add {name} -- {q}"),
        Agent::Gemini => format!("gemini mcp add -s user {name} {q}"),
        Agent::Cursor => format!(
            "{{\n  \"mcpServers\": {{\n    {}: {{\n      \"command\": {}\n    }}\n  }}\n}}",
            json_str(name),
            json_str(path)
        ),
        Agent::Json => format!("{}: {{\n  \"command\": {},\n  \"args\": []\n}}", json_str(name), json_str(path)),
    }
}

/// The snippet as drawn: Geist Mono fuses `--` into one cell-wide ligature that swallows the
/// space before it (`ember--`), so a zero-width non-joiner separates the hyphens on screen.
/// The copy buttons always copy the plain text.
pub fn display_code(s: &str) -> String {
    s.replace("--", "-\u{200C}-")
}

/// Mono text in an inset field with a copy button that flips to «Скопировано» for a moment.
fn copy_field(cx: &Ctx, text: &str, copied: bool, on_copy: impl Fn() + 'static) -> View {
    let label = if copied { cx.t("settings2.mcp.copied") } else { cx.t("settings2.mcp.copy") };
    HStack::new(views![
        Text::new(display_code(text))
            .font(EmberType::mono(12.0))
            .foreground(EmberColor::TEXT)
            .fixed_size_axes(false, true)
            .frame(FrameSpec::new().max_width(f64::INFINITY).alignment(Alignment::LEADING))
            .padding_edges(Edges::HORIZONTAL, 12.0)
            .padding_edges(Edges::VERTICAL, 9.0)
            .background(EmberColor::SURFACE)
            .overlay(RoundedRectangle::new(9.0).stroke_border(EmberColor::BORDER_STRONG, 1.0))
            .clip_shape(RoundedRectangle::new(9.0)),
        EmberButton::new(label, on_copy).kind(EmberButtonKind::Secondary).height(34.0),
    ])
    .alignment(VAlign::Top)
    .spacing(10.0)
    .into_view()
}

/// The «ИИ-агенты (MCP)» section for the Integrations tab.
pub(crate) fn agents_section(cx: &Ctx) -> View {
    let cx = cx.clone();
    stateful(move |scope| {
        let agent = scope.state(|| Agent::ClaudeCode);
        // Which copy button shows «Скопировано»: 0 = server command, 1 = snippet.
        let copied = scope.state(|| None::<u8>);
        let reset: State<Rc<RefCell<Option<Timer>>>> = scope.state(|| Rc::new(RefCell::new(None)));
        let path = server_path().to_string_lossy().into_owned();
        let current = agent.get();
        let code = snippet(current, &path, server_name());

        let copy = {
            let (backend, copied, reset) = (cx.deps.backend.clone(), copied.clone(), reset.get());
            Rc::new(move |which: u8, text: String| {
                backend.copy_text(&text);
                copied.set(Some(which));
                let done = copied.clone();
                *reset.borrow_mut() = Some(Timer::once(1.6, move || done.set(None)));
            })
        };
        let items: Vec<SegItem> = Agent::ALL
            .iter()
            .map(|&a| {
                let (agent, copied) = (agent.clone(), copied.clone());
                SegItem::new(a.label().to_string(), a == current, move || {
                    agent.set(a);
                    copied.set(None);
                })
            })
            .collect();
        let copy_path = {
            let (copy, path) = (copy.clone(), path.clone());
            move || copy(0, path.clone())
        };
        let copy_code = {
            let (copy, code) = (copy.clone(), code.clone());
            move || copy(1, code.clone())
        };
        let setup = VStack::new(views![
            caption(&cx.t("settings2.mcp.server"), 0.0),
            copy_field(&cx, &path, copied.get() == Some(0), copy_path),
            segmented(&cx, items, "mcp-agent").padding_edges(Edges::TOP, 6.0),
            copy_field(&cx, &code, copied.get() == Some(1), copy_code),
            Text::new(cx.t(current.hint_key())).font(EmberType::regular(12.0)).foreground(EmberColor::TEXT3),
        ])
        .alignment(HAlign::Leading)
        .spacing(8.0);
        section(
            &cx.t("settings2.mcp.group"),
            views![
                row(
                    &cx.t("settings2.mcp.access"),
                    Some(&cx.t("settings2.mcp.access.desc")),
                    ember_toggle(store_bool(&cx, |s| s.agent_access(), |s, v| s.set_agent_access(v))),
                ),
                block_row(&cx.t("settings2.mcp.setup"), Some(&cx.t("settings2.mcp.setup.desc")), setup.into_view()),
            ],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "/Users/me/Applications/Ember RS.app/Contents/MacOS/ember-mcp";

    #[test]
    fn snippets_quote_paths() {
        assert_eq!(
            snippet(Agent::ClaudeCode, P, "ember"),
            "claude mcp add -s user ember -- '/Users/me/Applications/Ember RS.app/Contents/MacOS/ember-mcp'"
        );
        assert_eq!(snippet(Agent::Codex, "/A/it's/x", "ember"), r"codex mcp add ember -- '/A/it'\''s/x'");
        assert!(snippet(Agent::Gemini, P, "ember").starts_with("gemini mcp add -s user ember '"));
        let cursor: serde_json::Value = serde_json::from_str(&snippet(Agent::Cursor, P, "ember")).unwrap();
        assert_eq!(cursor["mcpServers"]["ember"]["command"], P);
        let entry: serde_json::Value = serde_json::from_str(&format!("{{{}}}", snippet(Agent::Json, P, "ember-rs"))).unwrap();
        assert_eq!(entry["ember-rs"]["command"], P);
        assert_eq!(entry["ember-rs"]["args"], serde_json::json!([]));
    }

    #[test]
    fn server_path_ends_with_helper() {
        assert!(server_path().ends_with("Contents/MacOS/ember-mcp"));
    }
}
