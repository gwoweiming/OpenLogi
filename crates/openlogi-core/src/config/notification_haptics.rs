//! Preferences for local notification feedback. Old configurations leave the
//! Windows listener off and keep the existing explicit Codex hooks working.
use super::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// A notification whose pulse count can be customized for a mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alert {
    /// End of a top-level Codex turn.
    CodexComplete,
    /// A question card or a request for manual approval.
    CodexInput,
    /// Browser notification passing the global keyword filter.
    Browser,
    /// Direct message with an explicit WeCom badge.
    WecomDirect,
    /// A personal mention.
    WecomMention,
    /// A group-wide mention.
    WecomAll,
}

/// Only differences from the application defaults are stored on the device.
pub type NotificationOverrides = BTreeMap<Alert, Feedback>;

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
    /// No access to the message body is needed for this app.
    #[default]
    Off,
    /// A single pulse.
    Single,
    /// A pair of pulses.
    Double,
}

/// Local rules for a desktop application. No notification history is persisted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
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
    /// Browser toasts, optionally narrowed by keywords.
    pub browser: Feedback,
    /// Optional comma-separated browser allow terms.
    pub browser_keywords: String,
    /// Enterprise WeChat direct-message markers.
    pub wecom_direct: Feedback,
    /// Enterprise WeChat explicit personal mentions.
    pub wecom_mention: Feedback,
    /// Explicit WeCom mentions of everyone in a group.
    pub wecom_all: Feedback,
    /// Personal WeChat direct-message and mention markers.
    pub wechat: Feedback,
    /// Outlook meeting reminders.
    pub outlook: Feedback,
    /// Another application's exact Windows display name or AppUserModelID.
    pub app: String,
    /// Feedback for the additional application.
    pub custom: Feedback,
    /// Optional comma-separated terms for the additional application.
    pub keywords: String,
}

impl Config {
    /// Merge pulse overrides only. A device cannot grant notification access,
    /// change Codex sources, or broaden application keyword filters.
    #[must_use]
    pub fn notification_haptics_for(&self, key: &str) -> NotificationHaptics {
        let mut rules = self.app_settings.notification_haptics.clone();
        if let Some(overrides) = self
            .devices
            .get(key)
            .and_then(|d| d.notification_feedback.as_ref())
        {
            for (&alert, &mode) in overrides {
                match alert {
                    Alert::CodexComplete => rules.codex_complete = Some(mode),
                    Alert::CodexInput => rules.codex_input = Some(mode),
                    Alert::Browser => rules.browser = mode,
                    Alert::WecomDirect => rules.wecom_direct = mode,
                    Alert::WecomMention => rules.wecom_mention = mode,
                    Alert::WecomAll => rules.wecom_all = mode,
                }
            }
        }
        rules
    }

    /// Selecting the application value makes this mouse follow future changes.
    pub fn set_notification_feedback(&mut self, key: &str, alert: Alert, mode: Feedback) {
        if self.app_settings.notification_haptics.feedback(alert) == mode {
            if let Some(device) = self.devices.get_mut(key)
                && let Some(overrides) = &mut device.notification_feedback
            {
                overrides.remove(&alert);
                if overrides.is_empty() {
                    device.notification_feedback = None;
                }
            }
        } else {
            self.devices
                .entry(key.to_owned())
                .or_default()
                .notification_feedback
                .get_or_insert_default()
                .insert(alert, mode);
        }
    }
}

impl NotificationHaptics {
    /// Resolve legacy Codex counts in one place for both notification sources.
    #[must_use]
    pub fn feedback(&self, alert: Alert) -> Feedback {
        match alert {
            Alert::CodexComplete => self.codex_complete.unwrap_or(Feedback::Single),
            Alert::CodexInput => self.codex_input.unwrap_or(Feedback::Double),
            Alert::Browser => self.browser,
            Alert::WecomDirect => self.wecom_direct,
            Alert::WecomMention => self.wecom_mention,
            Alert::WecomAll => self.wecom_all,
        }
    }

    /// Keep the original TOML shape until the user changes a preference.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Do not subscribe or request access with an empty allow list.
    #[must_use]
    pub fn listens(&self) -> bool {
        self.windows
            && ((self.codex == CodexSource::Windows
                && (self.feedback(Alert::CodexComplete) != Feedback::Off
                    || self.feedback(Alert::CodexInput) != Feedback::Off))
                || [
                    self.browser,
                    self.wecom_direct,
                    self.wecom_mention,
                    self.wecom_all,
                    self.wechat,
                    self.outlook,
                ]
                .iter()
                .any(|f| *f != Feedback::Off)
                || (self.custom != Feedback::Off && !self.app.trim().is_empty()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_rules_inherit_isolate_round_trip_and_reset() {
        let mut config = Config::default();
        config.app_settings.notification_haptics.wecom_all = Feedback::Double;
        let mouse = "mouse";
        let defaults = config.notification_haptics_for(mouse);
        assert_eq!(defaults.feedback(Alert::CodexComplete), Feedback::Single);
        assert_eq!(defaults.feedback(Alert::CodexInput), Feedback::Double);
        config.set_notification_feedback(mouse, Alert::CodexComplete, Feedback::Off);
        config.set_notification_feedback(mouse, Alert::WecomAll, Feedback::Single);
        let mut saved: Config = toml::from_str(&toml::to_string(&config).unwrap()).unwrap();
        let active = saved.notification_haptics_for(mouse);
        assert_eq!(active.feedback(Alert::CodexComplete), Feedback::Off);
        assert_eq!(active.wecom_all, Feedback::Single);
        assert!(!active.listens());
        assert_eq!(saved.notification_haptics_for("other"), defaults);
        saved.set_notification_feedback(mouse, Alert::WecomAll, Feedback::Double);
        saved.set_notification_feedback(mouse, Alert::CodexComplete, Feedback::Single);
        assert!(saved.devices[mouse].notification_feedback.is_none());
        assert_eq!(saved.notification_haptics_for(mouse), defaults);
    }

    #[test]
    fn legacy_config_leaves_listener_dormant_and_hook_enabled() {
        let mut config = Config::default();
        let rules = &mut config.app_settings.notification_haptics;
        assert_eq!(rules.codex, CodexSource::Hooks);
        assert!(!rules.listens());
        rules.windows = true;
        assert!(!rules.listens());
        assert_eq!(rules.wecom_all, Feedback::Off);
        rules.wecom_all = Feedback::Double;
        assert!(rules.listens());
        rules.browser = Feedback::Single;
        rules.wecom_mention = Feedback::Double;
        assert!(rules.listens());
        let encoded = toml::to_string(&config).expect("serialize notification settings");
        let decoded: Config = toml::from_str(&encoded).expect("load saved notification settings");
        assert_eq!(
            decoded.app_settings.notification_haptics,
            config.app_settings.notification_haptics
        );
    }
}
