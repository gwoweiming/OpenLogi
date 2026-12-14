//! Read the first Windows preview's flat settings without rewriting a file on
//! startup. An explicitly empty list means the user removed the last rule.
use super::{
    BROWSERS, CODEX_COMPLETE, CODEX_INPUT, CodexSource, Condition, Feedback, NotificationHaptics,
    NotificationRule, OUTLOOK, WECHAT, WECOM, is_codex, matches_app,
};
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Stored {
    windows: bool,
    codex: CodexSource,
    codex_complete: Option<Feedback>,
    codex_input: Option<Feedback>,
    rules: Option<Vec<NotificationRule>>,
    browser: Option<Feedback>,
    browser_keywords: String,
    wecom_direct: Option<Feedback>,
    wecom_mention: Option<Feedback>,
    wecom_all: Option<Feedback>,
    wechat: Feedback,
    outlook: Feedback,
    app: String,
    custom: Feedback,
    keywords: String,
}

impl Stored {
    fn migrate(self) -> Vec<NotificationRule> {
        let mut rules = Vec::new();
        if self.browser.is_some() || !self.browser_keywords.is_empty() {
            let mut browser =
                NotificationRule::new("browser", BROWSERS, self.browser.unwrap_or_default());
            browser.include = self.browser_keywords;
            rules.push(browser);
        }
        for (id, app, condition, mode) in [
            ("wecom_direct", WECOM, Condition::Direct, self.wecom_direct),
            (
                "wecom_mention",
                WECOM,
                Condition::Mention,
                self.wecom_mention,
            ),
            ("wecom_all", WECOM, Condition::Everyone, self.wecom_all),
            (
                "wechat",
                WECHAT,
                Condition::DirectOrMention,
                (self.wechat != Feedback::Off).then_some(self.wechat),
            ),
            (
                "outlook",
                OUTLOOK,
                Condition::Meeting,
                (self.outlook != Feedback::Off).then_some(self.outlook),
            ),
        ] {
            if let Some(mode) = mode {
                let mut rule = NotificationRule::new(id, app, mode);
                rule.condition = condition;
                rules.push(rule);
            }
        }
        let app = self.app.trim();
        if !app.is_empty() && !is_codex(app, app) {
            // A shadowed extra rule was never allowed to bypass an old
            // built-in filter. Keep its text for editing, but leave it off.
            let masked = [WECOM, WECHAT, OUTLOOK, BROWSERS]
                .iter()
                .any(|group| *group == app || matches_app(group, app, app));
            let mut rule = NotificationRule::new(
                "custom",
                app,
                if masked { Feedback::Off } else { self.custom },
            );
            rule.include = self.keywords;
            rules.push(rule);
        }
        rules
    }
}

impl TryFrom<Stored> for NotificationHaptics {
    type Error = &'static str;

    fn try_from(mut value: Stored) -> Result<Self, Self::Error> {
        let mut settings = Self {
            windows: value.windows,
            codex: value.codex,
            codex_complete: value.codex_complete,
            codex_input: value.codex_input,
            rules: vec![],
        };
        let rules = value.rules.take().unwrap_or_else(|| value.migrate());
        let mut ids = HashSet::new();
        for rule in &rules {
            let id = rule.id.as_str();
            if id.is_empty()
                || id.trim() != id
                || matches!(id, CODEX_COMPLETE | CODEX_INPUT)
                || !ids.insert(id)
            {
                return Err(
                    "notification rule IDs must be nonempty, unique and distinct from Codex events",
                );
            }
        }
        settings.rules = rules;
        Ok(settings)
    }
}
