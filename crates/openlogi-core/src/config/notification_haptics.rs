//! Preferences for local notification feedback. Old configurations leave the
//! Windows listener off and keep the existing explicit Codex hooks working.
use serde::{Deserialize, Serialize};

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

impl NotificationHaptics {
    /// Keep the original TOML shape until the user changes a preference.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// Do not subscribe or request access with an empty allow list.
    #[must_use]
    pub fn listens(&self) -> bool {
        self.windows
            && (self.codex == CodexSource::Windows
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
    use crate::config::Config;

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
