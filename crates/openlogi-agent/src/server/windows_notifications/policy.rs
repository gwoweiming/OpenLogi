//! Map Windows sources to allowed local signals before fetching their text.
use openlogi_core::config::notification_haptics::{
    Alert, CodexSource, Feedback, NotificationHaptics,
};
use openlogi_ipc::HapticPattern;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Source {
    Codex,
    Browser,
    WeCom,
    WeChat,
    Outlook,
    Custom,
}

/// A process's displayed application name and AUMID, never the notification title.
pub(super) fn source(id: &str, name: &str, rules: &NotificationHaptics) -> Option<Source> {
    if !rules.listens() {
        return None;
    }
    let id = id.trim().to_ascii_lowercase();
    let name = name.trim().to_ascii_lowercase();
    let any = |values: &[&str]| values.contains(&id.as_str()) || values.contains(&name.as_str());
    // Reserve known identities even when disabled so an additional rule cannot
    // double the Codex hook, or bypass chat privacy settings.
    if any(&["codex", "openai.codex", "chatgpt", "openai.chatgpt"])
        || id.starts_with("openai.codex_")
        || id.starts_with("openai.chatgpt_")
    {
        return (rules.codex == CodexSource::Windows).then_some(Source::Codex);
    }
    if any(&[
        "企业微信",
        "企業微信",
        "wecom",
        "wxwork",
        "wechat work",
        "com.tencent.wxwork",
    ]) || id.ends_with(r"\wxwork\wxwork.exe")
        || id.starts_with("tencent.wxwork")
    {
        return [rules.wecom_direct, rules.wecom_mention, rules.wecom_all]
            .iter()
            .any(|f| *f != Feedback::Off)
            .then_some(Source::WeCom);
    }
    if any(&["微信", "wechat", "weixin", "com.tencent.wechat"]) || id.starts_with("tencent.wechat")
    {
        return (rules.wechat != Feedback::Off).then_some(Source::WeChat);
    }
    if any(&[
        "outlook",
        "outlook (classic)",
        "outlook (new)",
        "microsoft outlook",
        "microsoft.office.outlook.exe.15",
    ]) || id.starts_with("microsoft.outlookforwindows_")
    {
        return (rules.outlook != Feedback::Off).then_some(Source::Outlook);
    }
    if any(&[
        "chrome",
        "google chrome",
        "msedge",
        "microsoft edge",
        "firefox",
        "mozilla firefox",
        "brave",
        "brave browser",
        "vivaldi",
        "opera",
        "opera gx",
        "arc",
        "zen browser",
    ]) || id.starts_with("microsoft.microsoftedge_")
        || id.starts_with("mozillafirefox_")
    {
        return (rules.browser != Feedback::Off).then_some(Source::Browser);
    }
    let custom = rules.app.trim();
    (!custom.is_empty()
        && rules.custom != Feedback::Off
        && (custom.eq_ignore_ascii_case(&id) || custom.eq_ignore_ascii_case(&name)))
    .then_some(Source::Custom)
}

fn keywords(text: &str, terms: &str) -> bool {
    terms.trim().is_empty()
        || terms
            .split([',', '，', ';', '；'])
            .map(str::trim)
            .any(|s| !s.is_empty() && text.contains(&s.to_lowercase()))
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

fn chat(text: &str, direct: Feedback, mention: Feedback) -> Feedback {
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
            return mention;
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
        direct
    } else {
        Feedback::Off
    }
}

impl Source {
    pub(super) fn needs_text(self, r: &NotificationHaptics) -> bool {
        match self {
            Self::Browser => !r.browser_keywords.trim().is_empty(),
            Self::Custom => !r.keywords.trim().is_empty(),
            _ => true,
        }
    }
    pub(super) fn pattern(self, r: &NotificationHaptics, text: &str) -> Option<HapticPattern> {
        let text = text.to_lowercase();
        let f = match self {
            Self::Browser if keywords(&text, &r.browser_keywords) => r.browser,
            Self::WeCom if mentions_everyone(&text) => r.wecom_all,
            Self::WeCom => chat(&text, r.wecom_direct, r.wecom_mention),
            Self::WeChat => chat(&text, r.wechat, r.wechat),
            Self::Outlook
                if keywords(
                    &text,
                    "meeting reminder,meeting starts,join meeting,会议提醒,会议即将开始,加入会议,會議提醒,加入會議",
                ) =>
            {
                r.outlook
            }
            Self::Custom if keywords(&text, &r.keywords) => r.custom,
            Self::Codex if r.codex == CodexSource::Windows => {
                if keywords(&text, "automatic approval,auto-approved,自动审批,自动批准") {
                    Feedback::Off
                } else if keywords(
                    &text,
                    "approval required,needs your approval,needs your input,waiting for your input,question for you,需要你确认,等待你确认,需要你的批准,需要你的输入,需要你回答,等待审批,请求批准",
                ) {
                    r.feedback(Alert::CodexInput)
                } else if keywords(
                    &text,
                    "task complete,turn complete,finished working,任务完成,任务已完成,已完成任务,已完成回复",
                ) {
                    r.feedback(Alert::CodexComplete)
                } else {
                    Feedback::Off
                }
            }
            _ => Feedback::Off,
        };
        super::haptic_notification::pattern(f)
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
        NotificationHaptics {
            windows: true,
            browser: Feedback::Single,
            wecom_direct: Feedback::Double,
            wecom_mention: Feedback::Double,
            ..Default::default()
        }
    }
    #[test]
    fn only_the_selected_channel_can_report_codex() {
        let mut r = rules();
        let id = "OpenAI.Codex_example!App";
        r.app = "ChatGPT".into();
        r.custom = Feedback::Double;
        assert_eq!(source(id, "ChatGPT", &r), None);
        r.codex = CodexSource::Windows;
        let c = source(id, "ChatGPT", &r).unwrap();
        assert_eq!(c.pattern(&r, "任务已完成"), Some(Single));
        assert_eq!(c.pattern(&r, "Needs your input"), Some(Double));
        assert_eq!(c.pattern(&r, "自动审批"), None);
        assert_eq!(c.pattern(&r, "Hello"), None);
        r.codex_complete = Some(Feedback::Off);
        r.codex_input = Some(Feedback::Single);
        assert_eq!(c.pattern(&r, "任务已完成"), None);
        assert_eq!(c.pattern(&r, "Needs your input"), Some(Single));
        r.codex = CodexSource::Off;
        assert_eq!(source(id, "ChatGPT", &r), None);
    }
    #[test]
    fn explicit_wecom_only() {
        let mut r = rules();
        let c = source("wxwork", "企业微信", &r).unwrap();
        assert_eq!(source(r"{apps}\WXWork\WXWork.exe", "", &r), Some(c));
        for msg in [
            "[私聊] 张三",
            "Design\n[有人@我] Lee: ok",
            "【单聊】李四",
            "有人@你：新需求",
            "【有人＠我】设计组",
            "[@我] 新需求",
            "Direct message from Pat",
        ] {
            assert_eq!(c.pattern(&r, msg), Some(Double), "{msg}");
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
            assert_eq!(c.pattern(&r, msg), None, "{msg}");
        }
        r.wecom_mention = Feedback::Off;
        assert_eq!(c.pattern(&r, "[有人@我] abc"), None);
        assert_eq!(source("x", "微信", &r), None);
        assert_eq!(source("x", "Outlook", &r), None);
    }
    #[test]
    fn group_mentions_have_their_own_wecom_setting() {
        let mut r = NotificationHaptics {
            windows: true,
            wecom_all: Feedback::Double,
            ..Default::default()
        };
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
            assert_eq!(c.pattern(&r, msg), Some(Double), "{msg}");
        }
        for msg in [
            "普通群消息",
            "Alice: @所有人的朋友",
            "不想@所有人",
            "@allison",
            "bob@everyone.org",
            "[有人@我]",
        ] {
            assert_eq!(c.pattern(&r, msg), None, "{msg}");
        }
        r.wecom_mention = Feedback::Single;
        assert_eq!(c.pattern(&r, "[有人@我] Hello"), Some(Single));
        assert_eq!(c.pattern(&r, "[有人@我] @所有人 Hello"), Some(Double));
        r.wechat = Feedback::Double;
        assert_eq!(Source::WeChat.pattern(&r, "@所有人 Hello"), None);
        r.wecom_all = Feedback::Off;
        assert_eq!(c.pattern(&r, "@所有人 Hello"), None);
    }

    #[test]
    fn browser_allow_list_keyword_and_unrecognized_sources() {
        let mut r = rules();
        assert_eq!(source("foo", "Chrome Help", &r), None);
        let b = source("Chrome", "Google Chrome", &r).unwrap();
        assert_eq!(source("MSEdge", "", &r), Some(b));
        assert!(!b.needs_text(&r));
        assert_eq!(b.pattern(&r, ""), Some(Single));
        r.browser_keywords = "download complete，下载完成".into();
        assert!(b.needs_text(&r));
        assert_eq!(b.pattern(&r, "Download Complete"), Some(Single));
        assert_eq!(b.pattern(&r, "unrelated"), None);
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
}
