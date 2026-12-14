//! One ordered rule book. Windows toasts and named hooks share the same
//! predicates, UI and device overrides. Presets have no runtime dispatch role.
mod fields;
mod filter;
mod legacy;
mod patterns;
mod sources;

pub use fields::Fields;
pub use filter::{Clause, Filter, Join, Operator, RuleProblem, WINDOWS_FIELDS, terms};
pub use patterns::{EffectId, NextPulse, PatternId, PulseSequence, SavedPattern};
pub use sources::{Adapter, AppGroup, Channel, HookSource, SourceBook};
// Identifiers for pre-configuration formats and the compatible CLI spelling.
pub use legacy::{BROWSERS, WECOM};

use super::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Local hook identities have their own namespace, separate from Windows IDs.
pub const HOOK_PREFIX: &str = "@hook:";
/// Template for any named JSON source. Never a dispatch wildcard.
pub const HOOK_TEMPLATE: &str = "@hook:*";
/// The built-in adapter adds the derived reviewer and card fields.
pub const CODEX_HOOK: &str = "@hook:codex";

/// Validate a source ID before using it in a config key or a copyable command.
/// IDs never include shell syntax. Display names belong to the rule label.
#[must_use]
pub fn hook_app(name: &str) -> Option<String> {
    source_id(name).map(|id| format!("{HOOK_PREFIX}{id}"))
}

/// Canonical form of a named input, before adding its transport namespace.
#[must_use]
pub fn source_id(name: &str) -> Option<String> {
    let name = name.trim().to_lowercase();
    (name.chars().next().is_some_and(char::is_alphanumeric)
        && name.chars().count() <= 64
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.')))
    .then_some(name)
}

pub(crate) use legacy::split_overrides;

/// Only differences from the application defaults are stored on the device.
pub type NotificationOverrides = BTreeMap<String, Feedback>;

/// A pause after a device acknowledgement in milliseconds. Built-in double
/// pulses and the steps of custom patterns share these timing bounds.
#[nutype::nutype(
    const_fn,
    validate(greater_or_equal = 1, less_or_equal = 1000),
    default = 160,
    derive(
        Clone,
        Copy,
        Debug,
        Default,
        PartialEq,
        Eq,
        Display,
        TryFrom,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct DoubleGap(u16);

impl DoubleGap {
    /// Configured pause. The transport is released during this time.
    #[must_use]
    pub fn duration(self) -> std::time::Duration {
        std::time::Duration::from_millis(u64::from(self.into_inner()))
    }
}

/// A feedback choice for an allowed event.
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
    /// A reusable, independently editable pattern.
    Pattern(PatternId),
}

/// An independent copy of a reusable filter. It never grants notification access.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedFilter {
    /// User-visible name.
    pub name: String,
    /// Whether fields refer to a Hook event instead of a Windows toast.
    pub hook: bool,
    /// When present, substitute this path with the target sender's event key
    /// on application. Earlier saved filters always preserve literal paths.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub event_field: String,
    /// Editable conditions.
    pub filter: Filter,
}

impl SavedFilter {
    /// Applying a personal preset copies it and resolves its optional event key.
    #[must_use]
    pub fn instantiate(&self, profile: Option<&HookSource>) -> Filter {
        self.filter
            .bind_event(&self.event_field, profile.filter(|_| self.hook))
    }
}

impl Filter {
    fn bind_event(&self, original: &str, profile: Option<&HookSource>) -> Self {
        let mut filter = self.clone();
        if !original.is_empty()
            && let Some(source) = profile
        {
            for clause in &mut filter.clauses {
                if clause.field == original {
                    clause.field.clone_from(&source.event_field);
                }
            }
        }
        filter
    }
}

/// A notification source and its conditions. The first enabled match wins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationRule {
    /// Stable key for the pulse overrides of each mouse.
    pub id: String,
    /// Windows identity or source group, or the local Hook channel.
    pub app: String,
    /// Optional display label, independent of filtering.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Display hint for a built-in template. Never used for matching.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preset: String,
    /// The actual matching logic, including all template conditions.
    pub filter: Filter,
    /// Default pattern for this rule.
    pub feedback: Feedback,
}

impl NotificationRule {
    /// Create a source-only rule.
    #[must_use]
    pub fn new(id: &str, app: &str, feedback: Feedback) -> Self {
        Self {
            id: id.to_owned(),
            app: app.to_owned(),
            label: String::new(),
            preset: String::new(),
            filter: Filter::default(),
            feedback,
        }
    }

    /// Whether the Windows listener needs to request the text elements.
    #[must_use]
    pub fn needs_text(&self) -> bool {
        self.filter
            .clauses
            .iter()
            .any(|c| matches!(c.field.as_str(), "text" | "title" | "body"))
    }

    /// Which channel owns this rule.
    #[must_use]
    pub fn is_hook(&self) -> bool {
        self.app.starts_with(HOOK_PREFIX)
    }

    /// Check the source and each predicate before committing a draft.
    #[must_use]
    pub fn problem(&self, sources: &SourceBook) -> Option<RuleProblem> {
        if self.app.trim().is_empty() {
            return Some(RuleProblem::Empty);
        }
        if !self.is_hook() && sources.is_alias(&self.app, &self.app) {
            return Some(RuleProblem::Reserved);
        }
        if self.is_hook() {
            let Some(source) = sources.hook(&self.app) else {
                return Some(RuleProblem::Source);
            };
            if source.require_filter && self.filter.clauses.is_empty() {
                return Some(RuleProblem::EmptyHook);
            }
        }
        self.filter
            .clauses
            .iter()
            .find_map(|c| c.problem(self.is_hook()))
    }

    /// Expand template variables into plain fields once. No preset or
    /// template lookup occurs while matching an incoming event.
    #[must_use]
    pub fn instantiate(&self, profile: Option<&HookSource>) -> Filter {
        self.filter.bind_event("$event", profile)
    }

    /// Only a digest of the rule identity and its conditions leaves the CLI.
    /// A change to the source or filter invalidates an in-flight match. The
    /// label and pulse count may change without invalidating a match.
    #[cfg(feature = "fs")]
    #[must_use]
    pub fn match_key(&self, sources: &SourceBook) -> Option<[u8; 32]> {
        use sha2::{Digest as _, Sha256};
        let profile = sources.hook(&self.app)?;
        let encoded = serde_json::to_vec(&(
            &self.id,
            &self.app,
            &self.filter,
            profile.adapter,
            &profile.event_field,
            profile.require_event,
            profile.require_filter,
        ))
        .ok()?;
        Some(Sha256::digest(encoded).into())
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    default_waveform: Option<EffectId>,
    waveforms: BTreeMap<String, String>,
    titles: BTreeMap<String, String>,
    preset: Vec<NotificationRule>,
}

fn catalog() -> &'static Catalog {
    static PRESETS: OnceLock<Catalog> = OnceLock::new();
    PRESETS.get_or_init(|| {
        let mut catalog =
            toml::from_str::<Catalog>(include_str!("notification_haptics/presets.toml"))
                .unwrap_or_default();
        for rule in &mut catalog.preset {
            rule.preset.clone_from(&rule.id);
        }
        catalog
    })
}

/// Source and filter defaults bundled with the app. Applying one copies its predicates.
#[must_use]
pub fn presets() -> &'static [NotificationRule] {
    &catalog().preset
}

/// Presentation metadata only. Unknown keys remain valid rule labels.
#[must_use]
pub fn preset_title_key(id: &str) -> Option<&'static str> {
    catalog().titles.get(id).map(String::as_str)
}

/// Localized name for a firmware effect. Support always comes from the device.
#[must_use]
pub fn waveform_title_key(id: EffectId) -> Option<&'static str> {
    catalog().waveforms.get(&id.to_string()).map(String::as_str)
}

/// Local preferences. No notification contents or event history are saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "legacy::Stored")]
pub struct NotificationHaptics {
    /// Distinguishes an intentionally empty rule book from older settings
    /// whose Codex preferences were stored outside the rule list.
    pub rule_format: u8,
    /// Explicit permission to start the Windows listener.
    pub windows: bool,
    /// Shared by Windows alerts, Hook alerts and manual notification previews.
    pub double_gap_ms: DoubleGap,
    /// Reusable named sequences. No pattern is enabled just by saving it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<SavedPattern>,
    /// Per-source channel, input settings and Windows aliases.
    pub sources: SourceBook,
    /// Ordered application and Hook rules.
    pub rules: Vec<NotificationRule>,
    /// Personal filters which can be copied into new rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved_filters: Vec<SavedFilter>,
}

impl Default for NotificationHaptics {
    fn default() -> Self {
        Self {
            rule_format: 3,
            windows: false,
            double_gap_ms: DoubleGap::default(),
            patterns: Vec::new(),
            sources: SourceBook::default(),
            rules: presets()
                .iter()
                .filter(|p| !p.app.is_empty() && p.app != HOOK_TEMPLATE)
                .cloned()
                .collect(),
            saved_filters: Vec::new(),
        }
    }
}

impl NotificationHaptics {
    /// Named inputs include configured profiles and rules that inherit defaults.
    #[must_use]
    pub fn hook_ids(&self) -> std::collections::BTreeSet<&str> {
        self.sources
            .hooks
            .keys()
            .map(String::as_str)
            .chain(
                self.rules
                    .iter()
                    .filter_map(|r| r.app.strip_prefix(HOOK_PREFIX)),
            )
            .collect()
    }

    /// Resolve a mode by stable rule ID. Deleted or stale rows are silent.
    #[must_use]
    pub fn feedback(&self, id: &str) -> Feedback {
        self.rule(id).map_or(Feedback::Off, |r| r.feedback)
    }

    /// Find a rule independent of order.
    #[must_use]
    pub fn rule(&self, id: &str) -> Option<&NotificationRule> {
        self.rules.iter().find(|r| r.id == id)
    }

    /// Keep the table absent on unconfigured installations.
    #[must_use]
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    /// The device page and the agent follow the same channel selection.
    #[must_use]
    pub fn selected(&self, rule: &NotificationRule) -> bool {
        self.sources.selected(rule)
    }

    /// Do not access Windows notifications just for Hook rules.
    #[must_use]
    pub fn listens(&self) -> bool {
        self.windows
            && self.rules.iter().any(|r| {
                self.selected(r)
                    && !r.is_hook()
                    && self.enabled(r.feedback)
                    && !r.app.trim().is_empty()
            })
    }

    /// Apply the mouse's effective settings in the current rule order. Refuse
    /// stale requests. The Codex channel selector never mutes other apps.
    #[cfg(feature = "fs")]
    #[must_use]
    pub fn hook_feedback(&self, matches: &[[u8; 32]]) -> Feedback {
        if matches.is_empty() {
            return Feedback::Off;
        }
        self.rules
            .iter()
            .find(|r| {
                r.is_hook()
                    && self.selected(r)
                    && self.enabled(r.feedback)
                    && r.match_key(&self.sources)
                        .is_some_and(|key| matches.contains(&key))
            })
            .map_or(Feedback::Off, |r| r.feedback)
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
        if defaults.rule(id).is_none()
            || (matches!(mode, Feedback::Pattern(_)) && !defaults.enabled(mode))
        {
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
                overrides.retain(|id, mode| next.rule(id).is_some() && next.feedback(id) != *mode);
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
