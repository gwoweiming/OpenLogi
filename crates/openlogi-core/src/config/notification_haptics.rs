//! Shared notification rules, resolved for the physical mouse before matching.
//! Only the explicit Codex event bridge has fixed keys. Windows rules use stable
//! IDs so that edits and reordering never move an override to a different app.
mod legacy;
mod sources;
pub use sources::{BROWSERS, OUTLOOK, WECHAT, WECOM, is_codex, matches_app};

use super::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// End of a top-level Codex turn.
pub const CODEX_COMPLETE: &str = "codex_complete";
/// A question card or a request for manual approval.
pub const CODEX_INPUT: &str = "codex_input";

/// Only differences from the application defaults are stored on the device.
pub type NotificationOverrides = BTreeMap<String, Feedback>;

/// Exactly one path may announce a Codex event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodexSource {
    /// Use lifecycle events and suppress Codex in the toast listener.
    #[default]
    Hooks,
    /// Use only visible Windows notifications.
    Windows,
    /// Ignore both sources.
    Off,
}

/// The number of pulses to request for an allowed application.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feedback {
    /// Skip this rule.
    #[default]
    Off,
    /// A single pulse.
    Single,
    /// A pair of pulses.
    Double,
}

/// Optional text classifiers. These apply to any source, independently of its name.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// Accept any notification, subject to the optional keywords.
    #[default]
    Any,
    /// Explicit private-message marker.
    Direct,
    /// Explicit personal mention.
    Mention,
    /// A message addressed to an entire group.
    Everyone,
    /// Direct message or personal mention.
    DirectOrMention,
    /// An upcoming meeting reminder.
    Meeting,
}

/// A single Windows notification rule. The first enabled match wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationRule {
    /// Stable, unique key for per-device pulse preferences.
    pub id: String,
    /// Exact Windows name, AppUserModelID or an application group.
    pub app: String,
    /// Optional user-facing name. Never used for matching.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Optional content classifier.
    #[serde(default)]
    pub condition: Condition,
    /// Match any comma-separated substring. Empty accepts all.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub include: String,
    /// Veto this rule if any listed substring appears.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub exclude: String,
    /// Default for mice that have not overridden this rule.
    pub feedback: Feedback,
}

impl NotificationRule {
    /// Make a source-only rule.
    #[must_use]
    pub fn new(id: &str, app: &str, feedback: Feedback) -> Self {
        Self {
            id: id.to_owned(),
            app: app.to_owned(),
            feedback,
            label: String::new(),
            condition: Condition::Any,
            include: String::new(),
            exclude: String::new(),
        }
    }

    /// Whether the listener needs text to evaluate this rule.
    #[must_use]
    pub fn needs_text(&self) -> bool {
        self.condition != Condition::Any
            || !self.include.trim().is_empty()
            || !self.exclude.trim().is_empty()
    }

    /// Reject empty identities, reserved channels and accidental empty filters.
    #[must_use]
    pub fn problem(&self) -> Option<RuleProblem> {
        if self.app.trim().is_empty() {
            return Some(RuleProblem::Empty);
        }
        if is_codex(&self.app, &self.app) {
            return Some(RuleProblem::Reserved);
        }
        if [&self.include, &self.exclude]
            .into_iter()
            .any(|s| !s.trim().is_empty() && terms(s).next().is_none())
        {
            return Some(RuleProblem::Terms);
        }
        None
    }
}

/// Invalid fields the rule editor can highlight before saving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleProblem {
    /// No application selected.
    Empty,
    /// The dedicated event channel already owns this application.
    Reserved,
    /// A filter consists entirely of separators.
    Terms,
}

/// The editor and agent accept both Western and Chinese separators.
pub fn terms(list: &str) -> impl Iterator<Item = &str> {
    list.split([',', '，', ';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Local rules for desktop applications. No notification history is persisted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "legacy::Stored")]
pub struct NotificationHaptics {
    /// Explicit permission to start the local Windows notification listener.
    pub windows: bool,
    /// Source of Codex reminders.
    pub codex: CodexSource,
    /// Codex completion defaults to one pulse for existing hooks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_complete: Option<Feedback>,
    /// Questions and approvals default to two pulses.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codex_input: Option<Feedback>,
    /// Ordered Windows rules shared across mice.
    pub rules: Vec<NotificationRule>,
}

impl NotificationHaptics {
    /// Resolve legacy Codex counts in one place for both notification sources.
    /// A stale row for a deleted rule is always silent.
    #[must_use]
    pub fn feedback(&self, id: &str) -> Feedback {
        match id {
            CODEX_COMPLETE => self.codex_complete.unwrap_or(Feedback::Single),
            CODEX_INPUT => self.codex_input.unwrap_or(Feedback::Double),
            _ => self.rule(id).map_or(Feedback::Off, |r| r.feedback),
        }
    }

    /// Find the current rule by identity, independent of list order.
    #[must_use]
    pub fn rule(&self, id: &str) -> Option<&NotificationRule> {
        self.rules.iter().find(|r| r.id == id)
    }

    /// Omit the table entirely on an unconfigured installation.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Do not subscribe or request access with an empty allow list.
    #[must_use]
    pub fn listens(&self) -> bool {
        self.windows
            && ((self.codex == CodexSource::Windows
                && (self.feedback(CODEX_COMPLETE) != Feedback::Off
                    || self.feedback(CODEX_INPUT) != Feedback::Off))
                || self
                    .rules
                    .iter()
                    .any(|r| r.feedback != Feedback::Off && r.problem().is_none()))
    }
}

impl Config {
    /// Merge pulse overrides only. A mouse cannot grant notification access,
    /// change Codex sources, or broaden keyword filters.
    #[must_use]
    pub fn notification_haptics_for(&self, key: &str) -> NotificationHaptics {
        let mut settings = self.app_settings.notification_haptics.clone();
        if let Some(overrides) = self
            .devices
            .get(key)
            .and_then(|d| d.notification_feedback.as_ref())
        {
            if let Some(&value) = overrides.get(CODEX_COMPLETE) {
                settings.codex_complete = Some(value);
            }
            if let Some(&value) = overrides.get(CODEX_INPUT) {
                settings.codex_input = Some(value);
            }
            for rule in &mut settings.rules {
                if let Some(&value) = overrides.get(&rule.id) {
                    rule.feedback = value;
                }
            }
        }
        settings
    }

    /// Selecting the application value makes this mouse follow future changes.
    pub fn set_notification_feedback(&mut self, key: &str, id: &str, mode: Feedback) {
        let defaults = &self.app_settings.notification_haptics;
        if !matches!(id, CODEX_COMPLETE | CODEX_INPUT) && defaults.rule(id).is_none() {
            return;
        }
        if defaults.feedback(id) == mode {
            if let Some(device) = self.devices.get_mut(key) {
                remove_override(&mut device.notification_feedback, id);
            }
        } else {
            self.devices
                .entry(key.to_owned())
                .or_default()
                .notification_feedback
                .get_or_insert_default()
                .insert(id.to_owned(), mode);
        }
    }

    /// Apply a shared edit. Prune removed IDs across devices, while keeping
    /// explicit preferences on existing rules that still differ from the default.
    pub fn set_notification_haptics(&mut self, next: NotificationHaptics) {
        for device in self.devices.values_mut() {
            if let Some(overrides) = &mut device.notification_feedback {
                overrides.retain(|id, mode| {
                    (matches!(id.as_str(), CODEX_COMPLETE | CODEX_INPUT) || next.rule(id).is_some())
                        && next.feedback(id) != *mode
                });
                if overrides.is_empty() {
                    device.notification_feedback = None;
                }
            }
        }
        self.app_settings.notification_haptics = next;
    }
}

fn remove_override(overrides: &mut Option<NotificationOverrides>, id: &str) {
    if let Some(entries) = overrides {
        entries.remove(id);
        if entries.is_empty() {
            *overrides = None;
        }
    }
}

#[cfg(test)]
mod tests;
