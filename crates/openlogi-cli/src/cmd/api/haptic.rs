//! One-shot notification requests. Only the pulse pattern crosses IPC.

use std::io::{self, BufReader, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use clap::Args;
use openlogi_ipc::{AgentClient, HapticNotificationError, HapticPattern};
use serde::Deserialize;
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
    #[arg(long, value_parser = parse_pattern, required_unless_present = "codex_hook",
        conflicts_with_all = ["codex_hook", "save"])]
    pub(super) count: Option<HapticPattern>,
    /// Read a Codex completion, approval or question event and return no decision.
    #[arg(long, conflicts_with = "save")]
    pub(super) codex_hook: bool,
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

#[derive(Deserialize)]
struct Event {
    hook_event_name: String,
    #[serde(default)]
    stop_hook_active: bool,
    agent_id: Option<String>,
    session_id: Option<String>,
    turn_id: Option<String>,
    transcript_path: Option<String>,
    tool_name: Option<String>,
    tool_input: Option<Value>,
}

// A card can contain multiple questions. Ask once at dispatch time, including
// free-text cards, and never infer a question from ordinary chat punctuation.
fn question_card(event: &Event) -> bool {
    let Some(questions) = event
        .tool_input
        .as_ref()
        .and_then(|input| input.get("questions"))
        .and_then(Value::as_array)
        .filter(|questions| !questions.is_empty())
    else {
        return false;
    };
    let filled = |value: &Value| value.as_str().is_some_and(|s| !s.trim().is_empty());
    match event.tool_name.as_deref() {
        Some("request_user_input_async") => questions.iter().all(|q| {
            filled(&q["title"])
                && q.get("options").is_none_or(|options| {
                    options.is_null()
                        || options.as_array().is_some_and(|choices| {
                            !choices.is_empty() && choices.iter().all(filled)
                        })
                })
        }),
        Some("request_user_input") => questions.iter().all(|q| filled(&q["question"])),
        _ => false,
    }
}

fn event_count(reader: impl io::Read, home: Option<&Path>) -> Option<HapticPattern> {
    let event: Event =
        serde_json::from_reader(BufReader::new(reader.take(8 * 1024 * 1024))).ok()?;
    if event.agent_id.is_some() {
        return None;
    }
    match event.hook_event_name.as_str() {
        "Stop" if !event.stop_hook_active => Some(HapticPattern::Single),
        "PreToolUse" if question_card(&event) => Some(HapticPattern::Double),
        "PermissionRequest" if review::matches_turn(&event, home?)? => Some(HapticPattern::Double),
        _ => None,
    }
}

/// A hook must never grant permission, block a turn or request continuation.
/// Decode only the fields we need before opening the agent connection.
pub(super) async fn hook() -> anyhow::Result<ExitCode> {
    if let Some(pattern) = event_count(io::stdin().lock(), review::codex_home().as_deref()) {
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            if let Ok(client) = agent::connect().await {
                let _ = agent::call(client.notify_codex(context::current(), pattern)).await;
            }
        })
        .await;
    }
    writeln!(io::stdout().lock(), "{{}}")?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser as _;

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
            "",
        ] {
            let args = ["openlogi", "api", "haptic"]
                .into_iter()
                .chain(flags.split_whitespace());
            crate::Cli::try_parse_from(args).expect_err("invalid notification arguments");
        }
        for flags in ["--count 1", "--count 2", "--codex-hook"] {
            let args = ["openlogi", "api", "haptic"]
                .into_iter()
                .chain(flags.split_whitespace());
            crate::Cli::try_parse_from(args).expect("valid haptic command");
        }
    }
}
