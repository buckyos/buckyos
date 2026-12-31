//! The Loader's part of `agent.toml`. Everything else in that file belongs
//! to `libopendan` (`[session.<class>]` templates) or to the agent package.
//! A wrong configuration is reported at start-up; the Loader never starts
//! with a configuration it only half understands.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use libopendan::protocol::SessionKind;
use libopendan::{InputChannel, SessionTemplate};
use serde::Deserialize;
use serde_json::Value;

pub const ON_MSG_CHAT: &str = "msg.chat";
pub const ON_MSG_GROUP: &str = "msg.group";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UiRule {
    /// `msg.chat` | `msg.group`.
    pub on: String,
    pub session_class: String,
    /// `per_peer` | `per_group`: one session per inbox either way; the name
    /// documents which inboxes the rule is meant for.
    #[serde(default)]
    pub sid_strategy: Option<String>,
    #[serde(default)]
    pub idle_unload_secs: Option<u64>,
}

/// `[loader.goals]`: the agent's Goals are hosted (their Goal Sessions,
/// scheduled run opportunities). On by default: without a Goal it costs
/// nothing.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoalsSwitch {
    #[serde(default = "yes")]
    pub enabled: bool,
}

impl Default for GoalsSwitch {
    fn default() -> Self {
        Self { enabled: true }
    }
}

/// `[loader.browser]`: the agent's browser (`crate::browser`). On by
/// default: it is started on demand, and a node without `chromium` only
/// reports it unavailable.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrowserSection {
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Nobody watching and no lease for this long: the browser is stopped.
    #[serde(default = "default_browser_idle")]
    pub idle_stop_secs: u64,
    /// Limit of the tabs of all groups together.
    #[serde(default = "default_max_tabs")]
    pub max_tabs: usize,
    /// How the browser is shown: `virtual` (headed on a virtual display,
    /// Linux), `headless`, or `auto` (the platform's).
    #[serde(default)]
    pub display: crate::browser::display::DisplayMode,
    /// Device pixels per CSS pixel of the virtual display.
    #[serde(default = "default_device_scale_factor")]
    pub device_scale_factor: f64,
    /// Whether what the owner looks at in the browser is recorded
    /// (`browser.visits`), until the owner switches it themselves.
    #[serde(default = "yes")]
    pub visits: bool,
    /// A browser started for a background run only is stopped this long
    /// after the last one, when nothing else uses it.
    #[serde(default = "default_browser_background_idle")]
    pub background_idle_stop_secs: u64,
}

fn default_device_scale_factor() -> f64 {
    2.0
}

fn default_browser_idle() -> u64 {
    600
}

fn default_browser_background_idle() -> u64 {
    60
}

fn default_max_tabs() -> usize {
    12
}

impl Default for BrowserSection {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_stop_secs: default_browser_idle(),
            max_tabs: default_max_tabs(),
            display: Default::default(),
            device_scale_factor: default_device_scale_factor(),
            visits: true,
            background_idle_stop_secs: default_browser_background_idle(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoaderSection {
    #[serde(default = "yes")]
    pub agent_state_service: bool,
    #[serde(default = "yes")]
    pub webui: bool,
    /// Idle unload of hosted sessions without a rule of their own.
    #[serde(default = "default_idle")]
    pub idle_unload_secs: u64,
    #[serde(default)]
    pub ui: Vec<UiRule>,
    /// How long a Turn answering a message stays open before its
    /// placeholder is sent (default: the runner's).
    #[serde(default)]
    pub placeholder_delay_ms: Option<u64>,
    #[serde(default)]
    pub goals: GoalsSwitch,
    #[serde(default)]
    pub browser: BrowserSection,
}

fn yes() -> bool {
    true
}

fn default_idle() -> u64 {
    900
}

impl Default for LoaderSection {
    fn default() -> Self {
        Self {
            agent_state_service: true,
            webui: true,
            idle_unload_secs: default_idle(),
            ui: Vec::new(),
            placeholder_delay_ms: None,
            goals: GoalsSwitch::default(),
            browser: BrowserSection::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
struct RuntimeSection {
    #[serde(default)]
    language: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct AgentToml {
    #[serde(default)]
    loader: LoaderSection,
    /// Base `.llm_context` of the sessions the Loader creates (provider,
    /// model, tools, runtime), in its TOML form.
    #[serde(default)]
    llm_context: Option<toml::Table>,
    #[serde(default)]
    runtime: RuntimeSection,
}

#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub loader: LoaderSection,
    pub llm_context: Value,
    /// `[runtime] language`: the language of the texts the runtime itself
    /// sends, when it is not to follow the owner's.
    pub language: Option<String>,
}

impl AgentConfig {
    /// Read and check `<agent_root>/agent.toml`. A missing file is a
    /// package without Loader modules.
    pub fn load(agent_root: &Path) -> Result<Self> {
        let path = agent_root.join("agent.toml");
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        };
        let toml: AgentToml =
            toml::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        let llm_context = match toml.llm_context {
            Some(t) => serde_json::to_value(t).context("[llm_context]")?,
            None => serde_json::json!({ "tools": { "enabled": true } }),
        };
        let cfg = Self {
            loader: toml.loader,
            llm_context,
            language: toml.runtime.language.filter(|l| !l.trim().is_empty()),
        };
        cfg.check(agent_root)
            .with_context(|| format!("{}", path.display()))?;
        Ok(cfg)
    }

    fn check(&self, agent_root: &Path) -> Result<()> {
        let mut seen = Vec::new();
        for (i, rule) in self.loader.ui.iter().enumerate() {
            let at = format!("[[loader.ui]] #{}", i + 1);
            if !matches!(rule.on.as_str(), ON_MSG_CHAT | ON_MSG_GROUP) {
                bail!("{at}: on = \"{}\" (expected msg.chat | msg.group)", rule.on);
            }
            if seen.contains(&rule.on) {
                bail!("{at}: a second rule for {}", rule.on);
            }
            seen.push(rule.on.clone());
            if let Some(s) = &rule.sid_strategy {
                if !matches!(s.as_str(), "per_peer" | "per_group") {
                    bail!("{at}: sid_strategy = \"{s}\" (expected per_peer | per_group)");
                }
            }
            let template = SessionTemplate::load(&rule.session_class, Some(agent_root))
                .map_err(|e| anyhow!("{at}: {e}"))?;
            if template.kind != SessionKind::Ui {
                bail!(
                    "{at}: session class `{}` is a {} session; a ui entry needs a class based on `ui` ([session.{}] base = \"ui\")",
                    rule.session_class,
                    template.kind.as_str(),
                    rule.session_class
                );
            }
            if template.input != InputChannel::Queue {
                bail!("{at}: session class `{}` takes no user messages (input = \"queue\")", rule.session_class);
            }
        }
        if self.loader.goals.enabled {
            let template = SessionTemplate::load(libopendan::goal::GOAL_CLASS, Some(agent_root))
                .map_err(|e| anyhow!("[session.goal]: {e}"))?;
            if template.kind != SessionKind::Goal {
                bail!("[session.goal]: goal sessions need a class based on `goal`");
            }
        }
        Ok(())
    }

    pub fn ui_rule(&self, on: &str) -> Option<&UiRule> {
        self.loader.ui.iter().find(|r| r.on == on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Result<AgentConfig> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("agent.toml"), text).unwrap();
        AgentConfig::load(dir.path())
    }

    #[test]
    fn a_package_without_agent_toml_has_no_modules() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = AgentConfig::load(dir.path()).unwrap();
        assert!(cfg.loader.ui.is_empty() && cfg.loader.agent_state_service);
        assert!(cfg.loader.goals.enabled);
        let browser = &cfg.loader.browser;
        assert_eq!((browser.enabled, browser.idle_stop_secs, browser.max_tabs), (true, 600, 12));
        assert_eq!((browser.visits, browser.background_idle_stop_secs), (true, 60));
    }

    #[test]
    fn the_browser_section_is_parsed() {
        let cfg = load("[loader.browser]\nenabled = false\nidle_stop_secs = 30\n").unwrap();
        let browser = &cfg.loader.browser;
        assert_eq!((browser.enabled, browser.idle_stop_secs, browser.max_tabs), (false, 30, 12));
        assert_eq!((browser.visits, browser.background_idle_stop_secs), (true, 60));
        assert_eq!(load("[loader.browser]\nmax_tabs = 3\n").unwrap().loader.browser.max_tabs, 3);
        let browser = load("[loader.browser]\nvisits = false\nbackground_idle_stop_secs = 5\n").unwrap().loader.browser;
        assert_eq!((browser.visits, browser.background_idle_stop_secs), (false, 5));
        assert!(format!("{:#}", load("[loader.browser]\nmax_tab = 3\n").unwrap_err()).contains("unknown field"));
    }

    #[test]
    fn goal_defaults_come_from_session_goal() {
        let cfg = load(
            r#"
[loader.goals]
enabled = true

[session.goal]
default_behavior = "goal"
min_interval_secs = 120
[session.goal.budget.activation]
max_total_tokens = 1000
"#,
        )
        .unwrap();
        assert!(cfg.loader.goals.enabled);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("agent.toml"),
            "[session.goal]\nmin_interval_secs = 120\n[session.goal.budget.activation]\nmax_total_tokens = 1000\n",
        )
        .unwrap();
        let d = libopendan::goal::defaults(Some(dir.path()), "goal");
        assert_eq!(d.min_interval_secs, 120);
        assert_eq!(d.budget.activation.max_total_tokens, Some(1000));
        assert_eq!(d.budget.activation.max_runs, Some(8), "built-in default kept");
        assert!(!d.self_improve.enabled, "the built-in goal is opt-in per template");
        assert!(load("[session.goal.budget]\nnope = 1\n").is_err());
        std::fs::write(
            dir.path().join("agent.toml"),
            "[session.goal.self_improve]\nenabled = true\n",
        )
        .unwrap();
        let d = libopendan::goal::defaults(Some(dir.path()), "goal");
        assert!(d.self_improve.enabled);
        assert_eq!(d.context, libopendan::protocol::GoalContext::Fresh);
        assert!(load("[session.goal]\ncontext = \"all\"\n").is_err());
        assert!(load("[session.goal.self_improve]\nbehavior = \"x\"\n").is_err(), "it has the standard one");
    }

    #[test]
    fn loader_sections_are_parsed() {
        let cfg = load(
            r#"
[runtime]
language = "zh"

[llm_context]
model = "llm.default"
[llm_context.provider]
type = "buckyos"

[loader]
webui = false

[[loader.ui]]
on = "msg.chat"
session_class = "ui"
sid_strategy = "per_peer"
idle_unload_secs = 60

[[loader.ui]]
on = "msg.group"
session_class = "group"
sid_strategy = "per_group"

[session.ui]
default_behavior = "chat_route"

[session.group]
base = "ui"
default_behavior = "groupchat_route"
"#,
        )
        .unwrap();
        assert_eq!(cfg.language.as_deref(), Some("zh"));
        assert!(!cfg.loader.webui);
        assert_eq!(cfg.llm_context["provider"]["type"], "buckyos");
        assert_eq!(cfg.ui_rule(ON_MSG_CHAT).unwrap().idle_unload_secs, Some(60));
        assert_eq!(cfg.ui_rule(ON_MSG_GROUP).unwrap().session_class, "group");
    }

    #[test]
    fn wrong_configuration_is_refused() {
        for (text, needle) in [
            ("[[loader.ui]]\non = \"timer\"\nsession_class = \"ui\"\n", "expected msg.chat"),
            ("[[loader.ui]]\non = \"msg.chat\"\nsession_class = \"work\"\n", "based on `ui`"),
            ("[[loader.ui]]\non = \"msg.chat\"\nsession_class = \"nope\"\n", "unknown session class"),
            ("[loader]\nwebiu = true\n", "unknown field"),
            ("[[channel]]\ntype = \"msg_center\"\n[loader]\n[[loader.ui]]\non = \"msg.chat\"\nsession_class = \"ui\"\n[[loader.ui]]\non = \"msg.chat\"\nsession_class = \"ui\"\n", "second rule"),
        ] {
            let err = format!("{:#}", load(text).unwrap_err());
            assert!(err.contains(needle), "{text}: {err}");
        }
    }
}
