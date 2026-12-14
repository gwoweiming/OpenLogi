//! Select only enabled application rules before touching notification text.
use openlogi_core::config::notification_haptics::{
    CODEX_COMPLETE, CODEX_INPUT, CodexSource, Condition, Feedback, NotificationHaptics,
    NotificationRule, is_codex, matches_app, terms,
};
use openlogi_ipc::HapticPattern;
use std::cell::OnceCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Source<'a> {
    Codex { complete: Feedback, input: Feedback },
    Rules(Vec<&'a NotificationRule>),
}

/// A process's displayed application name and AUMID, never the notification title.
pub(super) fn source<'a>(
    id: &str,
    name: &str,
    settings: &'a NotificationHaptics,
) -> Option<Source<'a>> {
    if !settings.windows {
        return None;
    }
    if is_codex(id, name) {
        let complete = settings.feedback(CODEX_COMPLETE);
        let input = settings.feedback(CODEX_INPUT);
        return (settings.codex == CodexSource::Windows
            && (complete != Feedback::Off || input != Feedback::Off))
            .then_some(Source::Codex { complete, input });
    }
    let mut candidates = Vec::new();
    for rule in &settings.rules {
        if rule.feedback == Feedback::Off
            || !matches_app(&rule.app, id, name)
            || rule.problem().is_some()
        {
            continue;
        }
        candidates.push(rule);
        // No later rule can win after an unconditional match.
        if !rule.needs_text() {
            break;
        }
    }
    (!candidates.is_empty()).then_some(Source::Rules(candidates))
}

fn contains_any(text: &str, list: &str) -> bool {
    terms(list).any(|term| text.contains(&term.to_lowercase()))
}

/// A WeCom toast may prefix a message with a badge, or put an explicit
/// group mention in the preview after the sender. Ignore partial handles.
fn mentions_everyone(text: &str) -> bool {
    const LABELS: &[&str] = &[
        "所有人",
        "全体成员",
        "所有成员",
        "全體成員",
        "所有成員",
        "everyone",
        "all",
    ];
    text.match_indices(['@', '＠']).any(|(i, at)| {
        let before = text[..i].trim_end_matches("有人");
        let after = &text[i + at.len()..];
        (before.is_empty()
            || before.ends_with(char::is_whitespace)
            || before.ends_with(['[', '【', '(', '（', ':', '：', ',', '，', '、', '。']))
            && LABELS.iter().any(|label| {
                after.strip_prefix(label).is_some_and(|tail| {
                    tail.is_empty()
                        || tail.starts_with(char::is_whitespace)
                        || tail.starts_with([
                            ']', '】', ')', '）', ':', '：', ',', '，', '、', '。', '.', '!', '！',
                            '?', '？', '…', ';', '；',
                        ])
                })
            })
    })
}

fn chat(text: &str) -> Option<Condition> {
    if mentions_everyone(text) {
        return Some(Condition::Everyone);
    }
    // A name, colon or group sender label cannot prove a direct message.
    // Only explicit badges or notification prefixes are useful evidence.
    for line in text.lines().map(str::trim) {
        if [
            "[有人@我]",
            "【有人@我】",
            "[有人@你]",
            "【有人@你】",
            "[有人＠我]",
            "【有人＠我】",
            "[有人＠你]",
            "【有人＠你】",
            "[@我]",
            "【@我】",
            "[@你]",
            "【@你】",
            "[mentioned you]",
            "[你被提及]",
        ]
        .iter()
        .any(|badge| line.contains(badge))
            || [
                "有人@我",
                "有人@你",
                "有人＠我",
                "有人＠你",
                "you were mentioned",
                "you have been mentioned",
            ]
            .iter()
            .any(|s| {
                line.strip_prefix(s).is_some_and(|tail| {
                    tail.is_empty()
                        || tail.starts_with([' ', '\t', '，', ',', ':', '：', '。', '!', '！', '…'])
                })
            })
            || line.ends_with(" mentioned you")
            || line.ends_with("在群聊中@了你")
        {
            return Some(Condition::Mention);
        }
    }
    if text.lines().map(str::trim).any(|line| {
        matches!(
            line,
            "私聊" | "单聊" | "單聊" | "private message" | "direct message"
        ) || [
            "[私聊]",
            "【私聊】",
            "私聊：",
            "私聊:",
            "[单聊]",
            "【单聊】",
            "[單聊]",
            "【單聊】",
            "单聊：",
            "单聊:",
            "[direct message]",
            "direct message from ",
            "private message from ",
            "[private message]",
        ]
        .iter()
        .any(|prefix| line.starts_with(prefix))
    }) {
        Some(Condition::Direct)
    } else {
        None
    }
}

fn accepts(rule: &NotificationRule, text: &str, badge: &OnceCell<Option<Condition>>) -> bool {
    if contains_any(text, &rule.exclude)
        || (!rule.include.trim().is_empty() && !contains_any(text, &rule.include))
    {
        return false;
    }
    match rule.condition {
        Condition::Any => true,
        Condition::Meeting => contains_any(
            text,
            "meeting reminder,meeting starts,join meeting,会议提醒,会议即将开始,加入会议,會議提醒,加入會議",
        ),
        condition => {
            let kind = *badge.get_or_init(|| chat(text));
            kind == Some(condition)
                || (condition == Condition::DirectOrMention
                    && matches!(kind, Some(Condition::Direct | Condition::Mention)))
        }
    }
}

impl Source<'_> {
    pub(super) fn needs_text(&self) -> bool {
        match self {
            Self::Rules(rules) => rules.first().is_some_and(|r| r.needs_text()),
            Self::Codex { .. } => true,
        }
    }

    pub(super) fn pattern(&self, text: &str) -> Option<HapticPattern> {
        let text = text.to_lowercase();
        let mode = match self {
            Self::Rules(rules) => {
                let badge = OnceCell::new();
                rules
                    .iter()
                    .find(|rule| accepts(rule, &text, &badge))?
                    .feedback
            }
            Self::Codex { complete, input } => {
                if contains_any(&text, "automatic approval,auto-approved,自动审批,自动批准")
                {
                    Feedback::Off
                } else if contains_any(
                    &text,
                    "approval required,needs your approval,needs your input,waiting for your input,question for you,需要你确认,等待你确认,需要你的批准,需要你的输入,需要你回答,等待审批,请求批准",
                ) {
                    *input
                } else if contains_any(
                    &text,
                    "task complete,turn complete,finished working,任务完成,任务已完成,已完成任务,已完成回复",
                ) {
                    *complete
                } else {
                    Feedback::Off
                }
            }
        };
        super::haptic_notification::pattern(mode)
    }
}

/// The cooldown stores application identities and monotonic times only.
#[derive(Default)]
pub(super) struct Cooldown(HashMap<String, Instant>);
impl Cooldown {
    pub(super) fn admit(&mut self, key: String, now: Instant) -> bool {
        self.0
            .retain(|_, t| now.saturating_duration_since(*t) < Duration::from_secs(5));
        if self.0.contains_key(&key) {
            return false;
        }
        self.0.insert(key, now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use HapticPattern::{Double, Single};
    fn rules() -> NotificationHaptics {
        use openlogi_core::config::notification_haptics::{BROWSERS, WECOM};
        let mut direct = NotificationRule::new("direct", WECOM, Feedback::Double);
        direct.condition = Condition::Direct;
        let mut mention = NotificationRule::new("mention", WECOM, Feedback::Double);
        mention.condition = Condition::Mention;
        let mut everyone = NotificationRule::new("all", WECOM, Feedback::Off);
        everyone.condition = Condition::Everyone;
        NotificationHaptics {
            windows: true,
            rules: vec![
                NotificationRule::new("browser", BROWSERS, Feedback::Single),
                direct,
                mention,
                everyone,
            ],
            ..Default::default()
        }
    }
    #[test]
    fn only_the_selected_channel_can_report_codex() {
        let mut r = rules();
        let id = "OpenAI.Codex_example!App";
        r.rules
            .push(NotificationRule::new("duplicate", id, Feedback::Double));
        assert_eq!(source(id, "ChatGPT", &r), None);
        r.codex = CodexSource::Windows;
        let c = source(id, "ChatGPT", &r).unwrap();
        assert_eq!(c.pattern("任务已完成"), Some(Single));
        assert_eq!(c.pattern("Needs your input"), Some(Double));
        assert_eq!(c.pattern("自动审批"), None);
        assert_eq!(c.pattern("Hello"), None);
        r.codex_complete = Some(Feedback::Off);
        r.codex_input = Some(Feedback::Single);
        let c = source(id, "ChatGPT", &r).unwrap();
        assert_eq!(c.pattern("任务已完成"), None);
        assert_eq!(c.pattern("Needs your input"), Some(Single));
        r.codex = CodexSource::Off;
        assert_eq!(source(id, "ChatGPT", &r), None);
    }
    #[test]
    fn explicit_wecom_only() {
        let mut r = rules();
        let c = source("wxwork", "企业微信", &r).unwrap();
        assert_eq!(
            source(r"{apps}\WXWork\WXWork.exe", "", &r),
            Some(source("WXWork", "企业微信", &r).unwrap())
        );
        for msg in [
            "[私聊] 张三",
            "Design\n[有人@我] Lee: ok",
            "【单聊】李四",
            "有人@你：新需求",
            "【有人＠我】设计组",
            "[@我] 新需求",
            "Direct message from Pat",
        ] {
            assert_eq!(c.pattern(msg), Some(Double), "{msg}");
        }
        for msg in [
            "群聊\nBob: @所有人",
            "有人@我们所有人",
            "有人@你们了吗",
            "有人@所有人",
            "群聊\n[有人@所有人] 项目",
            "收到一条新消息",
            "A: 去私聊",
            "Alice\nhello",
            "@某某",
            "群聊通知",
            "项目组: 企业微信",
        ] {
            assert_eq!(c.pattern(msg), None, "{msg}");
        }
        r.rules[2].feedback = Feedback::Off;
        let c = source("wxwork", "企业微信", &r).unwrap();
        assert_eq!(c.pattern("[有人@我] abc"), None);
        assert_eq!(source("x", "微信", &r), None);
        assert_eq!(source("x", "Outlook", &r), None);
    }
    #[test]
    fn group_mentions_have_their_own_wecom_setting() {
        let mut r = rules();
        r.rules[2].feedback = Feedback::Off;
        r.rules[3].feedback = Feedback::Double;
        let c = source("WXWork", "企业微信", &r).unwrap();
        for msg in [
            "项目群\n王：@所有人 开会",
            "【有人＠所有人】通知",
            "[有人@所有人] 新任务",
            "@全体成员：更新",
            "@所有成员",
            "[@全體成員]",
            "Lee: @Everyone lunch",
            "@ALL!",
        ] {
            assert_eq!(c.pattern(msg), Some(Double), "{msg}");
        }
        for msg in [
            "普通群消息",
            "Alice: @所有人的朋友",
            "不想@所有人",
            "@allison",
            "bob@everyone.org",
            "[有人@我]",
        ] {
            assert_eq!(c.pattern(msg), None, "{msg}");
        }
        r.rules[2].feedback = Feedback::Single;
        let c = source("WXWork", "企业微信", &r).unwrap();
        assert_eq!(c.pattern("[有人@我] Hello"), Some(Single));
        assert_eq!(c.pattern("[有人@我] @所有人 Hello"), Some(Double));
        r.rules[3].feedback = Feedback::Off;
        let c = source("WXWork", "企业微信", &r).unwrap();
        assert_eq!(c.pattern("@所有人 Hello"), None);
    }

    #[test]
    fn browser_allow_list_keyword_and_unrecognized_sources() {
        let mut r = rules();
        assert_eq!(source("foo", "Chrome Help", &r), None);
        let b = source("Chrome", "Google Chrome", &r).unwrap();
        assert_eq!(
            source("MSEdge", "", &r),
            Some(source("Chrome", "Google Chrome", &r).unwrap())
        );
        assert!(!b.needs_text());
        assert_eq!(b.pattern(""), Some(Single));
        r.rules[0].include = "download complete，下载完成".into();
        let b = source("Chrome", "Google Chrome", &r).unwrap();
        assert!(b.needs_text());
        assert_eq!(b.pattern("Download Complete"), Some(Single));
        assert_eq!(b.pattern("unrelated"), None);
        r.windows = false;
        assert_eq!(source("Chrome", "Google Chrome", &r), None);
    }
    #[test]
    fn cooldown_is_per_app_and_does_not_extend_on_suppression() {
        let mut gate = Cooldown::default();
        let t = Instant::now();
        assert!(gate.admit("edge".to_owned(), t));
        assert!(gate.admit("chrome".to_owned(), t));
        assert!(!gate.admit("edge".to_owned(), t + Duration::from_secs(4)));
        assert!(gate.admit("edge".to_owned(), t + Duration::from_secs(5)));
    }
    #[test]
    fn additional_apps_share_conditions_without_a_source_enum() {
        let mut settings = NotificationHaptics {
            windows: true,
            ..Default::default()
        };
        let mut important = NotificationRule::new("one", "Build App", Feedback::Double);
        important.include = "failed，超时;阻塞".into();
        important.exclude = "test;演习".into();
        let fallback = NotificationRule::new("two", "Example.Package!App", Feedback::Single);
        let mut chat = NotificationRule::new("three", "Team Chat", Feedback::Double);
        chat.condition = Condition::Mention;
        settings.rules = vec![important, fallback, chat];
        assert_eq!(source("unknown", "Build App Helper", &settings), None);
        let build = source("example.package!app", "BUILD APP", &settings).unwrap();
        assert!(build.needs_text());
        assert_eq!(build.pattern("build FAILED"), Some(Double));
        assert_eq!(build.pattern("任务\n超时"), Some(Double));
        assert_eq!(build.pattern("FAILED test"), Some(Single));
        assert_eq!(build.pattern("ok"), Some(Single));
        let other = source("other", "Team Chat", &settings).unwrap();
        assert_eq!(other.pattern("有人@我：review"), Some(Double));
        assert_eq!(other.pattern("unimportant"), None);
        settings.rules.swap(0, 1);
        let build = source("Example.Package!App", "Build App", &settings).unwrap();
        assert!(!build.needs_text());
        assert_eq!(build.pattern("FAILED"), Some(Single));
        settings.rules[0].feedback = Feedback::Off;
        let build = source("Example.Package!App", "Build App", &settings).unwrap();
        assert!(build.needs_text());
        assert_eq!(build.pattern("演习 超时"), None);
        settings.rules[1].feedback = Feedback::Off;
        assert_eq!(source("Example.Package!App", "Build App", &settings), None);
    }

    #[test]
    fn meetings_and_direct_messages_are_reusable_filters() {
        let mut rules = rules();
        let mut meeting = NotificationRule::new("a", "Example", Feedback::Double);
        meeting.condition = Condition::Meeting;
        let mut direct = NotificationRule::new("b", "Example", Feedback::Single);
        direct.condition = Condition::DirectOrMention;
        rules.rules = vec![meeting, direct];
        let app = source("app", "Example", &rules).unwrap();
        assert_eq!(app.pattern("加入会议"), Some(Double));
        assert_eq!(app.pattern("[私聊] hi"), Some(Single));
        assert_eq!(app.pattern("[有人@我] hi"), Some(Single));
        assert_eq!(app.pattern("Alice: update"), None);
    }
}
