//! Select eligible sources before requesting title or body from Windows.
use openlogi_core::config::notification_haptics::{Fields, NotificationHaptics, NotificationRule};
use openlogi_ipc::HapticPattern;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Source<'a> {
    id: &'a str,
    name: &'a str,
    candidates: Vec<&'a NotificationRule>,
    settings: &'a NotificationHaptics,
}

/// Metadata-only matches are resolved before reading a toast. A catch-all
/// terminates the search, so later rules cannot cause unnecessary text reads.
pub(super) fn source<'a>(
    id: &'a str,
    name: &'a str,
    settings: &'a NotificationHaptics,
) -> Option<Source<'a>> {
    if !settings.windows {
        return None;
    }
    let mut candidates = Vec::new();
    for rule in &settings.rules {
        if rule.is_hook()
            || !settings.selected(rule)
            || !settings.enabled(rule.feedback)
            || !settings.sources.accepts(&rule.app, id, name)
            || rule.problem(&settings.sources).is_some()
        {
            continue;
        }
        if rule.needs_text() {
            candidates.push(rule);
        } else if rule.filter.matches(Fields::Windows { id, name, text: "" }) {
            candidates.push(rule);
            break;
        }
    }
    (!candidates.is_empty()).then_some(Source {
        id,
        name,
        candidates,
        settings,
    })
}

impl Source<'_> {
    pub(super) fn needs_text(&self) -> bool {
        self.candidates.iter().any(|r| r.needs_text())
    }

    pub(super) fn pattern(&self, text: &str) -> Option<HapticPattern> {
        let fields = Fields::Windows {
            id: self.id,
            name: self.name,
            text,
        };
        let rule = self.candidates.iter().find(|r| r.filter.matches(fields))?;
        HapticPattern::resolve(self.settings, rule.feedback)
    }
}

/// The cooldown stores application identities and monotonic times only.
#[derive(Default)]
pub(super) struct Cooldown(HashMap<String, Instant>);
impl Cooldown {
    pub(super) fn admit(&mut self, key: String, now: Instant, seconds: u16) -> bool {
        if seconds == 0 {
            self.0.clear();
            return true;
        }
        let interval = Duration::from_secs(u64::from(seconds));
        self.0
            .retain(|_, t| now.saturating_duration_since(*t) < interval);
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
    use openlogi_core::config::notification_haptics::{
        BROWSERS, Channel, Clause, Feedback, Operator, WECOM, presets,
    };

    fn preset(id: &str) -> NotificationRule {
        let mut r = presets().iter().find(|r| r.id == id).unwrap().clone();
        r.app = WECOM.to_owned();
        r
    }

    fn rules() -> NotificationHaptics {
        let mut everyone = preset("everyone");
        everyone.feedback = Feedback::Off;
        let mut rules = vec![
            NotificationRule::new("browser", BROWSERS, Feedback::Single),
            preset("direct"),
            preset("mention"),
            everyone,
        ];
        rules.extend(NotificationHaptics::default().rules);
        NotificationHaptics {
            windows: true,
            rules,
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
        r.sources.hooks.get_mut("codex").unwrap().channel = Channel::Windows;
        let c = source(id, "ChatGPT", &r).unwrap();
        assert_eq!(c.pattern("任务已完成"), Some(Single));
        assert_eq!(c.pattern("Needs your input"), Some(Double));
        assert_eq!(c.pattern("自动审批"), None);
        assert_eq!(c.pattern("Hello"), None);
        r.rules
            .iter_mut()
            .find(|r| r.id == "toast_complete")
            .unwrap()
            .feedback = Feedback::Off;
        r.rules
            .iter_mut()
            .find(|r| r.id == "toast_input")
            .unwrap()
            .feedback = Feedback::Single;
        let c = source(id, "ChatGPT", &r).unwrap();
        assert_eq!(c.pattern("任务已完成"), None);
        assert_eq!(c.pattern("Needs your input"), Some(Single));
        r.sources.hooks.get_mut("codex").unwrap().channel = Channel::Off;
        assert_eq!(source(id, "ChatGPT", &r), None);
    }
    #[test]
    fn explicit_wecom_only() {
        let mut r = rules();
        let c = source("wxwork", "企业微信", &r).unwrap();
        assert_eq!(
            source(r"{apps}\WXWork\WXWork.exe", "", &r)
                .unwrap()
                .pattern("[私聊] hi"),
            Some(Double)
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
        assert_eq!(source("MSEdge", "", &r).unwrap().pattern(""), Some(Single));
        assert!(!b.needs_text());
        assert_eq!(b.pattern(""), Some(Single));
        r.rules[0].filter.clauses.push(Clause::new(
            "text",
            Operator::Contains,
            "download complete，下载完成",
        ));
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
        assert!(gate.admit("edge".to_owned(), t, 5));
        assert!(gate.admit("chrome".to_owned(), t, 5));
        assert!(!gate.admit("edge".to_owned(), t + Duration::from_secs(4), 5));
        assert!(gate.admit("edge".to_owned(), t + Duration::from_secs(5), 5));
        assert!(!gate.admit("edge".to_owned(), t + Duration::from_secs(11), 9));
        assert!(gate.admit("edge".to_owned(), t + Duration::from_secs(14), 9));
        assert!(gate.admit("edge".to_owned(), t + Duration::from_secs(14), 0));
        assert!(gate.admit("edge".to_owned(), t + Duration::from_secs(14), 0));
    }
    #[test]
    fn additional_apps_share_conditions_without_a_source_enum() {
        let mut settings = NotificationHaptics {
            windows: true,
            ..Default::default()
        };
        let mut important = NotificationRule::new("one", "Build App", Feedback::Double);
        important
            .filter
            .clauses
            .push(Clause::new("text", Operator::Contains, "failed，超时;阻塞"));
        important
            .filter
            .clauses
            .push(Clause::new("text", Operator::Excludes, "test;演习"));
        let fallback = NotificationRule::new("two", "Example.Package!App", Feedback::Single);
        let mut chat = NotificationRule::new("three", "Team Chat", Feedback::Double);
        chat.filter = preset("mention").filter;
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
        meeting.filter = preset("meeting").filter;
        let mut direct = NotificationRule::new("b", "Example", Feedback::Single);
        direct.filter = preset("direct_or_mention").filter;
        rules.rules = vec![meeting, direct];
        let app = source("app", "Example", &rules).unwrap();
        assert_eq!(app.pattern("加入会议"), Some(Double));
        assert_eq!(app.pattern("[私聊] hi"), Some(Single));
        assert_eq!(app.pattern("[有人@我] hi"), Some(Single));
        assert_eq!(app.pattern("Alice: update"), None);
    }

    #[test]
    fn metadata_only_rules_do_not_need_private_text() {
        let mut r = rules();
        r.rules[0]
            .filter
            .clauses
            .push(Clause::new("app_id", Operator::Equals, "Chrome"));
        assert!(source("MSEdge", "", &r).is_none());
        let picked = source("Chrome", "Google Chrome", &r).unwrap();
        assert!(!picked.needs_text());
        assert_eq!(picked.pattern(""), Some(Single));
        r.rules[0]
            .filter
            .clauses
            .push(Clause::new("title", Operator::EndsWith, "failed"));
        let picked = source("Chrome", "Google Chrome", &r).unwrap();
        assert!(picked.needs_text());
        assert_eq!(picked.pattern("build failed\nbody"), Some(Single));
        assert_eq!(picked.pattern("build\nfailed"), None);
    }
    #[test]
    fn a_custom_browser_pattern_needs_no_window_text_or_special_dispatch() {
        use openlogi_core::config::notification_haptics::{
            EffectId, PatternId, PulseSequence, SavedPattern,
        };
        let mut r = rules();
        let id = PatternId::new(9).unwrap();
        let sequence = PulseSequence {
            first: EffectId::try_new(27).unwrap(),
            then: vec![],
        };
        r.rules[0].feedback = Feedback::Pattern(id);
        assert_eq!(source("Chrome", "Google Chrome", &r), None);
        r.patterns.push(SavedPattern {
            id,
            name: "Subtle".into(),
            sequence: sequence.clone(),
        });
        let active = source("Chrome", "Google Chrome", &r).unwrap();
        assert!(!active.needs_text());
        assert_eq!(active.pattern(""), Some(HapticPattern::Custom(sequence)));
    }
}
