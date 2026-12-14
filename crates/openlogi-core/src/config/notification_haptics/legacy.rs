//! Migrate older flat settings and the first ordered Windows rules at read
//! time. No migration writes to disk until the next ordinary config save.
use super::{
    Channel, Clause, Feedback, Filter, NotificationHaptics, NotificationOverrides,
    NotificationRule, Operator, SavedFilter, SourceBook, presets,
};
/// Historical browser group, retained for old configuration files.
pub const BROWSERS: &str = "@browsers";
/// Historical WeCom group, retained for old configuration files.
pub const WECOM: &str = "@wecom";
const WECHAT: &str = "@wechat";
const OUTLOOK: &str = "@outlook";
use serde::Deserialize;
use std::collections::HashSet;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Stored {
    rule_format: u8,
    windows: bool,
    double_gap_ms: super::DoubleGap,
    patterns: Vec<super::SavedPattern>,
    codex: Option<Channel>,
    sources: Option<SourceBook>,
    codex_complete: Option<Feedback>,
    codex_input: Option<Feedback>,
    rules: Option<Vec<Entry>>,
    saved_filters: Vec<SavedFilter>,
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

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Current(NotificationRule),
    Old(OldRule),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OldRule {
    id: String,
    app: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    condition: String,
    #[serde(default)]
    include: String,
    #[serde(default)]
    exclude: String,
    feedback: Feedback,
}

impl OldRule {
    fn convert(self) -> Result<NotificationRule, &'static str> {
        let (preset, mut filter) = match self.condition.as_str() {
            "" | "any" => (String::new(), Filter::default()),
            name => {
                let Some(p) = presets().iter().find(|p| p.id == name && p.app.is_empty()) else {
                    return Err("unknown legacy notification condition");
                };
                (name.to_owned(), p.filter.clone())
            }
        };
        for (op, value) in [
            (Operator::Contains, self.include),
            (Operator::Excludes, self.exclude),
        ] {
            if !value.trim().is_empty() {
                filter.clauses.push(Clause::new("text", op, &value));
            }
        }
        Ok(NotificationRule {
            id: self.id,
            app: self.app,
            label: self.label,
            preset,
            filter,
            feedback: self.feedback,
        })
    }
}

impl Stored {
    fn flat_rules(self) -> Vec<Entry> {
        let mut items = Vec::new();
        let mut add =
            |id: &str, app: &str, condition: &str, mode: Option<Feedback>, include: String| {
                if let Some(feedback) = mode {
                    items.push(Entry::Old(OldRule {
                        id: id.to_owned(),
                        app: app.to_owned(),
                        condition: condition.to_owned(),
                        label: String::new(),
                        feedback,
                        include,
                        exclude: String::new(),
                    }));
                }
            };
        if self.browser.is_some() || !self.browser_keywords.is_empty() {
            add(
                "browser",
                BROWSERS,
                "",
                Some(self.browser.unwrap_or_default()),
                self.browser_keywords,
            );
        }
        for (id, app, condition, feedback) in [
            ("wecom_direct", WECOM, "direct", self.wecom_direct),
            ("wecom_mention", WECOM, "mention", self.wecom_mention),
            ("wecom_all", WECOM, "everyone", self.wecom_all),
            (
                "wechat",
                WECHAT,
                "direct_or_mention",
                (self.wechat != Feedback::Off).then_some(self.wechat),
            ),
            (
                "outlook",
                OUTLOOK,
                "meeting",
                (self.outlook != Feedback::Off).then_some(self.outlook),
            ),
        ] {
            add(id, app, condition, feedback, String::new());
        }
        let app = self.app.trim();
        if !app.is_empty() && SourceBook::bundled().allows_windows(app, app) {
            let masked = [WECOM, WECHAT, OUTLOOK, BROWSERS]
                .iter()
                .any(|g| *g == app || SourceBook::bundled().matches_app(g, app, app));
            add(
                "custom",
                app,
                "",
                Some(if masked { Feedback::Off } else { self.custom }),
                self.keywords,
            );
        }
        items
    }
}

impl TryFrom<Stored> for NotificationHaptics {
    type Error = &'static str;
    fn try_from(mut old: Stored) -> Result<Self, Self::Error> {
        let mut settings = Self {
            windows: old.windows,
            double_gap_ms: old.double_gap_ms,
            patterns: std::mem::take(&mut old.patterns),
            sources: old.sources.take().unwrap_or_default(),
            saved_filters: std::mem::take(&mut old.saved_filters),
            ..Self::default()
        };
        settings.sources.normalize()?;
        settings.validate_patterns()?;
        if old.rule_format > settings.rule_format {
            return Err("unsupported notification rule format");
        }
        if let Some(channel) = old.codex
            && let Some(p) = settings.sources.hooks.get_mut("codex")
        {
            p.channel = channel;
        }
        if old.rule_format >= 2 {
            settings.rules.clear();
        } else {
            for rule in &mut settings.rules {
                let mode = match rule.id.as_str() {
                    "hook_complete" | "toast_complete" => old.codex_complete,
                    "hook_question" | "hook_approval" | "toast_input" => old.codex_input,
                    _ => None,
                };
                if let Some(mode) = mode {
                    rule.feedback = mode;
                }
            }
        }
        let entries = old.rules.take().unwrap_or_else(|| old.flat_rules());
        for entry in entries {
            let mut rule = match entry {
                Entry::Current(rule) => rule,
                Entry::Old(old) => old.convert()?,
            };
            if rule.app == "@codex-hook" {
                super::CODEX_HOOK.clone_into(&mut rule.app);
            } else if let Some(source) = rule.app.strip_prefix(super::HOOK_PREFIX) {
                rule.app = super::hook_app(source).ok_or("invalid hook source")?;
            }
            settings.rules.push(rule);
        }
        let mut ids = HashSet::new();
        for rule in &settings.rules {
            let id = rule.id.as_str();
            if id.is_empty()
                || id.trim() != id
                || matches!(id, "codex_complete" | "codex_input")
                || !ids.insert(id)
            {
                return Err("notification rule IDs must be unique and nonempty");
            }
        }
        Ok(settings)
    }
}

/// Split mouse overrides exactly once, at the same boundary as the old table.
pub(crate) fn split_overrides(
    value: Option<NotificationOverrides>,
) -> Option<NotificationOverrides> {
    let mut values = value?;
    for (id, targets) in [
        ("codex_complete", &["hook_complete", "toast_complete"][..]),
        (
            "codex_input",
            &["hook_approval", "hook_question", "toast_input"][..],
        ),
    ] {
        if let Some(mode) = values.remove(id) {
            for target in targets {
                values.entry((*target).to_owned()).or_insert(mode);
            }
        }
    }
    (!values.is_empty()).then_some(values)
}
