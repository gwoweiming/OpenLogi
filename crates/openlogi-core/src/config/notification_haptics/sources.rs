//! Source identities, transport selection and adapter choices. The same data
//! drives the desktop, the toast listener and the one-shot Hook command.
use super::{Fields, HOOK_PREFIX, NotificationRule, hook_app};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Data supplied by the sender can never select an adapter or another source.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Adapter {
    /// Read the sender's JSON without synthesizing any fields.
    #[default]
    Json,
    /// Provide locally verified turn metadata and structured question cards.
    Codex,
}

/// The active transport for a source with optional Windows delivery.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Accept events sent to this Hook, suppress linked Windows notifications.
    #[default]
    Hooks,
    /// Ignore this Hook and use the linked Windows source.
    Windows,
    /// Mute both delivery paths.
    Off,
}

/// Configuration for one sender. Multiple sources can use the same adapter.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct HookSource {
    /// Optional display name. The map key remains the stable CLI ID.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Input interpretation, independent of the sender's printable name.
    pub adapter: Adapter,
    /// Source-specific selection. Never toggles Windows access on its own.
    pub channel: Channel,
    /// Optional Windows ID, name or group suppressed on the Hook channel.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub windows_app: String,
    /// Top-level key synthesized for a command-line event.
    pub event_field: String,
    /// Suggestions for the field picker. Custom JSON paths are always allowed.
    pub fields: Vec<String>,
    /// Display names for suggested fields. Never used to resolve JSON paths.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub field_labels: BTreeMap<String, String>,
    /// Require a nonempty string in the configured event field on stdin.
    pub require_event: bool,
    /// Refuse a catch-all rule for a sender with high-volume events.
    pub require_filter: bool,
}

impl HookSource {
    /// Merge configured suggestions with a bounded set of paths inferred
    /// from an optional local example. Never retain a sample or its values.
    #[must_use]
    pub fn suggestions(&self, sample: Option<&Value>) -> Vec<String> {
        fn visit(
            value: &Value,
            parent: &str,
            depth: u8,
            budget: &mut usize,
            out: &mut Vec<String>,
        ) {
            if depth == 0 || *budget == 0 {
                return;
            }
            *budget -= 1;
            let mut add = |key: &str, value: &Value| {
                if key.is_empty()
                    || key.contains('.')
                    || key.chars().any(char::is_control)
                    || key.trim() != key
                    || parent.len() + key.len() > 255
                    || *budget == 0
                {
                    return;
                }
                let path = if parent.is_empty() {
                    key.to_owned()
                } else {
                    format!("{parent}.{key}")
                };
                if !out.contains(&path) {
                    out.push(path.clone());
                }
                visit(value, &path, depth - 1, budget, out);
            };
            match value {
                Value::Object(map) => {
                    for (k, v) in map.iter().take(24) {
                        add(k, v);
                    }
                }
                Value::Array(items) => {
                    for (i, v) in items.iter().take(2).enumerate() {
                        add(&i.to_string(), v);
                    }
                }
                _ => {}
            }
        }
        let mut fields = vec![self.event_field.clone()];
        for path in &self.fields {
            if !path.is_empty() && !fields.contains(path) {
                fields.push(path.clone());
            }
        }
        if let Some(value) = sample {
            let mut budget = 25;
            visit(value, "", 7, &mut budget, &mut fields);
        }
        fields
    }

    /// A simple event uses exactly the same field as the JSON path.
    #[must_use]
    pub fn event(&self, name: &str) -> Option<Value> {
        if name.trim().is_empty() || self.event_field.trim().is_empty() {
            return None;
        }
        Some(serde_json::json!({(self.event_field.as_str()): name}))
    }

    /// Validate the input envelope independently from the conditions.
    #[must_use]
    pub fn fields<'a>(
        &self,
        event: &'a Value,
        reviewer: &'a dyn Fn() -> Option<&'a str>,
    ) -> Option<Fields<'a>> {
        if !event.is_object() && !event.is_array() {
            return None;
        }
        if self.require_event
            && event
                .get(&self.event_field)
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
        {
            return None;
        }
        Some(match self.adapter {
            Adapter::Json => Fields::Json(event),
            Adapter::Codex => Fields::Hook { event, reviewer },
        })
    }

    /// Evaluate just this source's conditions. Used in live delivery and preview.
    #[must_use]
    pub fn matches(&self, filter: &super::Filter, fields: Fields<'_>) -> bool {
        (!self.require_filter || !filter.clauses.is_empty()) && filter.matches(fields)
    }
}

/// Optional alias group. Only metadata can grant access to a notification body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppGroup {
    /// Stable configuration identifier.
    pub id: String,
    /// User label, preferred over the bundled translation.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Optional localized label for a bundled alias group.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title_key: String,
    /// Case-insensitive exact names or IDs.
    pub aliases: Vec<String>,
    /// Windows ID families. Empty entries never match.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub id_prefixes: Vec<String>,
    /// Paths for Windows applications without a packaged ID.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub id_suffixes: Vec<String>,
}

impl AppGroup {
    fn matches(&self, id: &str, name: &str) -> bool {
        self.aliases.iter().any(|key| exact(key, id, name))
            || self
                .id_prefixes
                .iter()
                .map(|s| s.trim())
                .any(|s| !s.is_empty() && id.starts_with(&s.to_lowercase()))
            || self
                .id_suffixes
                .iter()
                .map(|s| s.trim())
                .any(|s| !s.is_empty() && id.ends_with(&s.to_lowercase()))
    }
}

fn exact(app: &str, id: &str, name: &str) -> bool {
    let key = app.trim().to_lowercase();
    !key.is_empty() && (key == id || key == name)
}

/// Settings shared by all rules, including future senders unknown to this build.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SourceBook {
    /// Minimum time between two Windows notifications from the same application.
    /// Zero allows consecutive notifications. Hook events are independent.
    pub windows_cooldown_secs: u16,
    /// Blueprint for IDs that have no per-source customization.
    pub generic: HookSource,
    /// Only sources with explicit preferences need entries here.
    pub hooks: BTreeMap<String, HookSource>,
    /// Bundled and user-defined Windows aliases.
    pub groups: Vec<AppGroup>,
}

impl Default for SourceBook {
    fn default() -> Self {
        Self::bundled().clone()
    }
}

impl SourceBook {
    /// Compile-time seed used for new settings and old configuration migration.
    #[must_use]
    pub fn bundled() -> &'static Self {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Seed {
            windows_cooldown_secs: u16,
            generic: HookSource,
            hooks: BTreeMap<String, HookSource>,
            groups: Vec<AppGroup>,
        }
        static SEED: OnceLock<SourceBook> = OnceLock::new();
        SEED.get_or_init(
            || match toml::from_str::<Seed>(include_str!("sources.toml")) {
                Ok(seed) => Self {
                    windows_cooldown_secs: seed.windows_cooldown_secs,
                    generic: seed.generic,
                    hooks: seed.hooks,
                    groups: seed.groups,
                },
                Err(_) => Self {
                    windows_cooldown_secs: 0,
                    generic: HookSource::default(),
                    hooks: BTreeMap::new(),
                    groups: Vec::new(),
                },
            },
        )
    }

    /// Normalize IDs from hand-written TOML the same way as CLI and editor.
    /// A partial profile inherits the configured generic event name.
    pub(super) fn normalize(&mut self) -> Result<(), &'static str> {
        for (name, mut profile) in std::mem::take(&mut self.hooks) {
            let key = hook_app(&name).ok_or("invalid notification source ID")?;
            let Some(id) = key.strip_prefix(HOOK_PREFIX) else {
                return Err("invalid source namespace");
            };
            if profile.event_field.is_empty() {
                profile.event_field.clone_from(&self.generic.event_field);
            }
            if self.hooks.insert(id.to_owned(), profile).is_some() {
                return Err("duplicate notification source ID");
            }
        }
        Ok(())
    }

    /// Reject ambiguous Windows ownership and unusable JSON field names.
    #[must_use]
    pub fn valid_profile(&self, id: &str, source: &HookSource) -> bool {
        let field = &source.event_field;
        if hook_app(id).is_none()
            || field.trim().is_empty()
            || field.contains('.')
            || field.len() > 256
            || source
                .fields
                .iter()
                .any(|f| f.len() > 256 || f.split('.').any(|p| p.trim().is_empty()))
        {
            return false;
        }
        let app = &source.windows_app;
        if app.is_empty() {
            return true;
        }
        !app.starts_with(HOOK_PREFIX)
            && !self.hooks.iter().any(|(key, other)| {
                key != id
                    && !other.windows_app.is_empty()
                    && (other.windows_app.eq_ignore_ascii_case(app)
                        || self.matches_app(&other.windows_app, app, app)
                        || self.matches_app(app, &other.windows_app, &other.windows_app))
            })
    }

    /// Resolve a bare source ID (the argument of --hook).
    #[must_use]
    pub fn profile(&self, id: &str) -> &HookSource {
        self.hooks.get(id).unwrap_or(&self.generic)
    }

    /// Resolve a canonical rule key for a locally supplied Hook.
    #[must_use]
    pub fn hook(&self, app: &str) -> Option<&HookSource> {
        let id = app.strip_prefix(HOOK_PREFIX)?;
        (hook_app(id).as_deref() == Some(app)).then(|| self.profile(id))
    }

    /// Match one Windows ID, exact display name or alias group.
    #[must_use]
    pub fn matches_app(&self, app: &str, id: &str, name: &str) -> bool {
        if app.trim().is_empty() || app.starts_with(HOOK_PREFIX) {
            return false;
        }
        let id = id.trim().to_lowercase();
        let name = name.trim().to_lowercase();
        self.groups
            .iter()
            .find(|g| g.id == app)
            .map_or_else(|| exact(app, &id, &name), |group| group.matches(&id, &name))
    }

    /// Recheck the delivered Windows identity, including broad fallback rules.
    #[must_use]
    pub fn allows_windows(&self, id: &str, name: &str) -> bool {
        !self.hooks.values().any(|p| {
            p.channel != Channel::Windows
                && !p.windows_app.is_empty()
                && self.matches_app(&p.windows_app, id, name)
        })
    }

    /// A paired Windows identity has a single owner. Suppress generic group
    /// fallbacks for that identity, even if its own channel is currently off.
    #[must_use]
    pub fn accepts(&self, app: &str, id: &str, name: &str) -> bool {
        self.matches_app(app, id, name)
            && self.hooks.values().all(|profile| {
                profile.windows_app.is_empty()
                    || !self.matches_app(&profile.windows_app, id, name)
                    || (profile.channel == Channel::Windows
                        && profile.windows_app.eq_ignore_ascii_case(app))
            })
    }

    /// Filter aliases out of the picker when a paired group already owns them.
    #[must_use]
    pub fn is_alias(&self, id: &str, name: &str) -> bool {
        self.hooks.values().any(|profile| {
            !profile.windows_app.is_empty()
                && !profile.windows_app.eq_ignore_ascii_case(id)
                && self.matches_app(&profile.windows_app, id, name)
        })
    }

    /// Show and execute a row only on the selected transport.
    #[must_use]
    pub fn selected(&self, rule: &NotificationRule) -> bool {
        if rule.is_hook() {
            return self
                .hook(&rule.app)
                .is_some_and(|p| p.channel == Channel::Hooks);
        }
        !self.hooks.values().any(|p| {
            p.channel != Channel::Windows
                && !p.windows_app.is_empty()
                && (p.windows_app.eq_ignore_ascii_case(&rule.app)
                    || self.matches_app(&p.windows_app, &rule.app, &rule.app))
        })
    }
}
