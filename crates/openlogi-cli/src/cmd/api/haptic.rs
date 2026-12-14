//! One-shot notification requests. Only rule digests cross IPC for Hook events.

use std::io::{self, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use clap::Args;
use openlogi_core::config::{
    Config,
    notification_haptics::{Adapter, CODEX_HOOK, HookSource, NotificationHaptics, hook_app},
};
use openlogi_ipc::{AgentClient, HapticNotificationError, HapticPattern};
use serde_json::{Value, json};
use tarpc::context;

use super::{ApiError, agent};

mod review;

/// A short haptic signal through the running agent.
#[derive(clap::Subcommand, Debug)]
pub enum HapticCommand {
    /// Play one tick or confirmation on the sole online haptic mouse.
    Play {
        /// The tick is lighter than the default confirmation.
        #[arg(value_enum, default_value = "confirm")]
        pulse: Pulse,
    },
}

/// The two short signals suitable for scripts.
#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum Pulse {
    /// Light collision.
    Tick,
    /// State change.
    Confirm,
}

impl HapticCommand {
    pub(crate) async fn run(self) -> anyhow::Result<()> {
        let Self::Play { pulse } = self;
        let pattern = match pulse {
            Pulse::Tick => HapticPattern::Tick,
            Pulse::Confirm => HapticPattern::Single,
        };
        let client = agent::connect().await?;
        play(&client, pattern)
            .await
            .map_err(|e| anyhow::anyhow!(e.message))
    }
}

/// Choose a fixed count or consume a lifecycle event on stdin.
#[derive(Debug, Args)]
pub struct HapticArgs {
    /// Number of pulses, either 1 or 2.
    #[arg(long, value_parser = parse_pattern, required_unless_present_any = ["codex_hook","hook"],
        conflicts_with_all = ["codex_hook","hook","save","event","dry_run"])]
    pub(super) count: Option<HapticPattern>,
    /// Match a local Codex Hook event against notification rules. Never return a decision.
    #[arg(long, conflicts_with_all=["save","event","dry_run"])]
    pub(super) codex_hook: bool,
    /// Source ID. Read one UTF-8 JSON object or array from standard input.
    #[arg(long,value_name="SOURCE",value_parser=parse_hook,conflicts_with_all=["codex_hook","save"])]
    pub(super) hook: Option<String>,
    /// Send a simple event name instead of reading JSON from stdin.
    #[arg(long,requires="hook",value_name="NAME", value_parser=clap::builder::NonEmptyStringValueParser::new())]
    pub(super) event: Option<String>,
    /// Report the number of matching filters without contacting the agent.
    #[arg(long, requires = "hook")]
    pub(super) dry_run: bool,
}

fn parse_hook(name: &str) -> Result<String, &'static str> {
    hook_app(name).ok_or("use a source ID with 1 to 64 letters, digits, dots, dashes or underscores, starting with a letter or digit")
}

impl HapticArgs {
    pub(super) fn hook_source(&self) -> Option<&str> {
        if self.codex_hook {
            Some(CODEX_HOOK)
        } else {
            self.hook.as_deref()
        }
    }
}

fn parse_pattern(count: &str) -> Result<HapticPattern, &'static str> {
    match count {
        "1" => Ok(HapticPattern::Single),
        "2" => Ok(HapticPattern::Double),
        _ => Err("count must be 1 or 2"),
    }
}

async fn play(client: &AgentClient, pattern: HapticPattern) -> Result<(), ApiError> {
    agent::call(client.notify_haptic(context::current(), pattern))
        .await?
        .map_err(|error| match error {
            HapticNotificationError::Unavailable => {
                ApiError::new("device_unavailable", "no available haptic device")
            }
            HapticNotificationError::Ambiguous => {
                ApiError::new("ambiguous_device", "more than one online haptic device")
            }
            HapticNotificationError::Busy => {
                ApiError::new("device_busy", "haptic feedback is busy")
            }
            HapticNotificationError::Failed => {
                ApiError::new("haptic_failed", "not all pulses could be confirmed")
            }
        })
}

pub(super) async fn execute(client: &AgentClient, options: HapticArgs) -> Result<Value, ApiError> {
    let pattern = options
        .count
        .ok_or_else(|| ApiError::new("invalid_value", "missing pulse count"))?;
    play(client, pattern).await?;
    let count = match pattern {
        HapticPattern::Single | HapticPattern::Tick => 1,
        HapticPattern::Double => 2,
    };
    Ok(json!({ "count": count, "acknowledged": count }))
}

// Bound the one-shot input, including the byte after the budget. A truncated
// packet must never look like a complete event. No tool input, chat text or
// file path leaves this process.
const EVENT_LIMIT: u64 = 8 * 1024 * 1024;

struct Event {
    session_id: Option<String>,
    turn_id: Option<String>,
    transcript_path: Option<String>,
}

fn read_payload(mut reader: impl io::Read) -> Option<Value> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(EVENT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > EVENT_LIMIT {
        return None;
    }
    serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes)).ok()
}

fn event_keys_for(
    source: &str,
    event: &Value,
    home: Option<&Path>,
    settings: &NotificationHaptics,
) -> Vec<[u8; 32]> {
    // Event names live in the rules. Only derive the reviewer for a matching
    // predicate, once per event, and never trust a claim from the input JSON.
    let review = std::cell::OnceCell::new();
    let reviewer = || {
        review
            .get_or_init(|| {
                let field = |key: &str| event.get(key).and_then(Value::as_str).map(str::to_owned);
                let ids = Event {
                    session_id: field("session_id"),
                    turn_id: field("turn_id"),
                    transcript_path: field("transcript_path"),
                };
                home.and_then(|home| review::reviewer(&ids, home))
            })
            .as_deref()
    };
    let Some(profile) = settings.sources.hook(source) else {
        return Vec::new();
    };
    let Some(fields) = profile.fields(event, &reviewer) else {
        return Vec::new();
    };
    // A mouse may override an app-wide Off. The agent owns that decision.
    settings
        .rules
        .iter()
        .filter(|rule| {
            rule.app == source && settings.selected(rule) && profile.matches(&rule.filter, fields)
        })
        .filter_map(|r| r.match_key(&settings.sources))
        .collect()
}

fn payload(profile: &HookSource, simple: Option<&str>, reader: impl io::Read) -> Option<Value> {
    match simple {
        Some(name) => profile.event(name),
        None => read_payload(reader),
    }
}

/// Always return a neutral object on the live path, including malformed input
/// or missing hardware. Do not expose chat contents to other local processes.
pub(super) async fn hook(
    source: &str,
    simple: Option<&str>,
    dry_run: bool,
) -> anyhow::Result<ExitCode> {
    let settings = Config::load_or_default()
        .ok()
        .map(|c| c.app_settings.notification_haptics);
    let profile = settings.as_ref().and_then(|s| s.sources.hook(source));
    let event = profile.and_then(|p| payload(p, simple, io::stdin().lock()));
    let keys = if let (Some(settings), Some(event)) = (settings.as_ref(), event.as_ref()) {
        let home = if profile.is_some_and(|p| p.adapter == Adapter::Codex) {
            review::codex_home()
        } else {
            None
        };
        event_keys_for(source, event, home.as_deref(), settings)
    } else {
        Vec::new()
    };
    if dry_run {
        let report = json!({"valid":event.as_ref().is_some_and(|value|profile.and_then(|p|p.fields(value,&||None)).is_some()),"matches":keys.len()});
        writeln!(io::stdout().lock(), "{report}")?;
        return Ok(ExitCode::SUCCESS);
    }
    if !keys.is_empty() {
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            if let Ok(client) = agent::connect().await {
                let _ = agent::call(client.notify_hook_matches(context::current(), keys)).await;
            }
        })
        .await;
    }
    writeln!(io::stdout().lock(), "{{}}")?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
fn event_keys(
    reader: impl io::Read,
    home: Option<&Path>,
    settings: &NotificationHaptics,
) -> Vec<[u8; 32]> {
    read_payload(reader).map_or_default(|event| event_keys_for(CODEX_HOOK, &event, home, settings))
}

#[cfg(test)]
fn event_count(reader: impl io::Read, home: Option<&Path>) -> Option<HapticPattern> {
    use openlogi_core::config::notification_haptics::Feedback;
    let settings = NotificationHaptics::default();
    let keys = event_keys(reader, home, &settings);
    match settings.hook_feedback(&keys) {
        Feedback::Single => Some(HapticPattern::Single),
        Feedback::Double => Some(HapticPattern::Double),
        Feedback::Off => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;
    use openlogi_core::config::notification_haptics::{Channel, NotificationRule};

    #[test]
    fn one_pair_for_a_whole_question_card_even_without_options() {
        for (tool, questions) in [
            (
                "request_user_input_async",
                json!([{"title":"Which?", "options":["A", "B"]}]),
            ),
            (
                "request_user_input_async",
                json!([{"title":"What do you think?"}]),
            ),
            (
                "request_user_input_async",
                json!([{"title":"One"}, {"title":"Two"}]),
            ),
            (
                "request_user_input",
                json!([{"id":"choice","header":"Choice","question":"Which option?"}]),
            ),
        ] {
            let event = json!({
                "hook_event_name":"PreToolUse", "tool_name":tool,
                "permission_mode":"dontAsk", "tool_input":{"questions":questions}
            });
            assert_eq!(
                event_count(event.to_string().as_bytes(), None),
                Some(HapticPattern::Double)
            );
        }
    }

    #[test]
    fn ignores_unrelated_messages_subagents_and_unusable_questions() {
        for event in [
            json!({"hook_event_name":"PreToolUse","tool_name":"send_message_to_user_async","tool_input":{"message":"What do you think?"}}),
            json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"questions":[{"title":"Example"}]}}),
            json!({"hook_event_name":"PostToolUse","tool_name":"request_user_input_async","tool_input":{"questions":[{"title":"Which?"}]}}),
            json!({"hook_event_name":"PreToolUse","tool_name":"request_user_input_async","agent_id":"child","tool_input":{"questions":[{"title":"Which?"}]}}),
            json!({"hook_event_name":"PreToolUse","tool_name":"request_user_input_async","tool_input":{"questions":[]}}),
            json!({"hook_event_name":"PreToolUse","tool_name":"request_user_input_async","tool_input":{"questions":[{"title":"  "}]}}),
            json!({"hook_event_name":"PreToolUse","tool_name":"request_user_input_async","tool_input":{"questions":[{"title":"Which?", "options":[]}]}}),
            json!({"hook_event_name":"PreToolUse","tool_name":"request_user_input"}),
        ] {
            assert_eq!(event_count(event.to_string().as_bytes(), None), None);
        }
    }

    #[test]
    fn permission_requires_positive_evidence_of_user_review() {
        for input in [
            r#"{"hook_event_name":"PermissionRequest"}"#,
            r#"{"hook_event_name":"PermissionRequest","permission_mode":"default","turn_id":"pending"}"#,
            r#"{"hook_event_name":"PermissionRequest","agent_id":"child"}"#,
            r#"{"hook_event_name":"PermissionRequest","transcript_path":null,"turn_id":"missing"}"#,
        ] {
            assert_eq!(event_count(input.as_bytes(), None), None);
        }
    }

    #[test]
    fn hook_only_responds_to_requested_events() {
        for (input, expected) in [
            (
                r#"{"hook_event_name":"Stop","last_assistant_message":"permission"}"#,
                Some(HapticPattern::Single),
            ),
            (
                r#"{"hook_event_name":"PermissionRequest","tool_input":{"command":"ignored"}}"#,
                None,
            ),
            (
                r#"{"hook_event_name":"Stop","stop_hook_active":true}"#,
                None,
            ),
            (r#"{"hook_event_name":"Stop","agent_id":"child"}"#, None),
            (r#"{"hook_event_name":"SubagentStop"}"#, None),
            (r#"{"hook_event_name":"Interrupt"}"#, None),
            (r#"{"hook_event_name":"PreToolUse"}"#, None),
            ("broken", None),
        ] {
            assert_eq!(event_count(input.as_bytes(), None), expected);
        }
    }

    #[test]
    fn cli_rejects_unbounded_or_persistent_requests() {
        for flags in [
            "--count 0",
            "--count 3",
            "--count -1",
            "--count 2 --save",
            "--codex-hook --count 1",
            "--save --codex-hook",
            "--save --hook ci",
            "--hook ci --count 2",
            "--hook ci --codex-hook",
            "--hook x&cmd",
            "--hook ../ci",
            "--hook @codex",
            "--event failed",
            "--codex-hook --event failed",
            "--dry-run --count 2",
            "--count 2 --event failed",
            "--codex-hook --dry-run",
            "",
        ] {
            let args = ["openlogi", "api", "haptic"]
                .into_iter()
                .chain(flags.split_whitespace());
            crate::Cli::try_parse_from(args).expect_err("invalid notification arguments");
        }
        for flags in [
            "--count 1",
            "--count 2",
            "--codex-hook",
            "--hook ci",
            "--hook CI --event failed --dry-run",
            "--hook 构建.结果",
        ] {
            let args = ["openlogi", "api", "haptic"]
                .into_iter()
                .chain(flags.split_whitespace());
            crate::Cli::try_parse_from(args).expect("valid haptic command");
        }
    }

    #[test]
    fn user_defined_event_fields_match_without_forwarding_the_json() {
        use openlogi_core::config::notification_haptics::{Clause, Feedback, Operator};
        let mut rule = NotificationRule::new("my-id", CODEX_HOOK, Feedback::Single);
        rule.filter.clauses = vec![
            Clause::new("hook_event_name", Operator::Equals, "PostToolUse"),
            Clause::new("tool_name", Operator::Equals, "Build"),
            Clause::new("tool_input.result", Operator::Contains, "failed"),
        ];
        let mut settings = NotificationHaptics {
            rules: vec![rule],
            ..Default::default()
        };
        let input=br#"{"hook_event_name":"PostToolUse","tool_name":"Build","tool_input":{"result":"Failed: a private message"}}"#;
        let keys = event_keys(&input[..], None, &settings);
        assert_eq!(
            keys,
            vec![settings.rules[0].match_key(&settings.sources).unwrap()]
        );
        assert_eq!(settings.hook_feedback(&keys), Feedback::Single);
        settings.rules[0].feedback = Feedback::Double;
        assert_eq!(settings.hook_feedback(&keys), Feedback::Double);
        settings.rules[0].filter.clauses[2].value = "success".into();
        assert_eq!(settings.hook_feedback(&keys), Feedback::Off);
        assert!(event_keys(&input[..], None, &settings).is_empty());
        settings.rules[0].filter.clauses.pop();
        settings.sources.hooks.get_mut("codex").unwrap().channel = Channel::Off;
        assert!(event_keys(&input[..], None, &settings).is_empty());
    }

    #[test]
    fn legacy_counts_do_not_couple_question_and_approval_rules() {
        use openlogi_core::config::notification_haptics::Feedback;
        let mut settings = NotificationHaptics::default();
        settings
            .rules
            .iter_mut()
            .find(|r| r.id == "hook_question")
            .unwrap()
            .feedback = Feedback::Single;
        let card=br#"{"hook_event_name":"PreToolUse","tool_name":"request_user_input_async","tool_input":{"questions":[{"title":"one"}]}}"#;
        let keys = event_keys(&card[..], None, &settings);
        assert_eq!(settings.hook_feedback(&keys), Feedback::Single);
        assert_eq!(settings.feedback("hook_approval"), Feedback::Double);
        let forged=br#"{"hook_event_name":"PermissionRequest","$reviewer":"user","approvals_reviewer":"user"}"#;
        assert!(event_keys(&forged[..], None, &settings).is_empty());
        let mut huge = br#"{"hook_event_name":"Stop"}"#.to_vec();
        huge.resize(8 * 1024 * 1024 + 1, b' ');
        assert!(event_keys(huge.as_slice(), None, &settings).is_empty());
    }

    #[test]
    fn independent_named_hooks_accept_json_or_an_event_and_never_share_rules() {
        use openlogi_core::config::notification_haptics::{Clause, Feedback, Operator};
        let mut settings = NotificationHaptics::default();
        for (name, mode) in [("ci", Feedback::Single), ("runner", Feedback::Double)] {
            let mut rule = NotificationRule::new(name, &parse_hook(name).unwrap(), mode);
            rule.filter
                .clauses
                .push(Clause::new("event", Operator::Equals, "failed"));
            settings.rules.push(rule);
        }
        let ci = parse_hook("Ci").unwrap();
        let runner = parse_hook("Runner").unwrap();
        let sample = payload(
            settings.sources.hook(&ci).unwrap(),
            Some("failed"),
            &b"ignored"[..],
        )
        .unwrap();
        assert_eq!(sample, json!({"event":"failed"}));
        for channel in [Channel::Off, Channel::Hooks, Channel::Windows] {
            settings.sources.hooks.get_mut("codex").unwrap().channel = channel;
            let keys = event_keys_for(&ci, &sample, None, &settings);
            assert_eq!(keys.len(), 1);
            assert_eq!(settings.hook_feedback(&keys), Feedback::Single);
            let keys = event_keys_for(&runner, &sample, None, &settings);
            assert_eq!(settings.hook_feedback(&keys), Feedback::Double);
            assert!(event_keys_for("@hook:unknown", &sample, None, &settings).is_empty());
            assert!(event_keys_for(CODEX_HOOK, &sample, None, &settings).is_empty());
            assert!(
                event_keys_for(
                    &ci,
                    &json!({"hook_event_name":"Stop","source":"runner"}),
                    None,
                    &settings
                )
                .is_empty()
            );
        }
        let generic = read_payload(&br#"{"event":"failed","$reviewer":"raw"}"#[..]).unwrap();
        let user = settings.rules.last_mut().unwrap();
        user.filter
            .clauses
            .push(Clause::new("$reviewer", Operator::Equals, "raw"));
        assert_eq!(event_keys_for(&runner, &generic, None, &settings).len(), 1);
        assert!(event_keys_for(&runner, &sample, None, &settings).is_empty());
        assert!(read_payload(&b"broken"[..]).is_none());
        assert!(event_keys_for(&ci, &json!(null), None, &settings).is_empty());
    }
}
