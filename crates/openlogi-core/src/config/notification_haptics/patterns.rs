//! Reusable notification patterns. Rules and per-device overrides store a
//! stable identifier, never a copy of the pulse data or a display name.
use super::{Config, DoubleGap, Feedback, NotificationHaptics};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

/// Stable across renaming, editing and moving a pattern.
pub type PatternId = NonZeroU32;

/// A position in the 32-bit waveform mask advertised by the device.
/// The agent also verifies that the firmware supports the requested ID.
#[nutype::nutype(
    const_fn,
    validate(less_or_equal = 31),
    derive(
        Clone,
        Copy,
        Debug,
        PartialEq,
        Eq,
        Display,
        TryFrom,
        Into,
        Serialize,
        Deserialize
    )
)]
pub struct EffectId(u8);

impl EffectId {
    /// Enumerate only the effects the agent confirmed for this device.
    pub fn available(mask: u32) -> impl Iterator<Item = Self> {
        (0..32u8)
            .filter_map(|n| Self::try_new(n).ok())
            .filter(move |id| id.supported(mask))
    }

    /// Start drafts with the catalog preference if available on this device.
    #[must_use]
    pub fn preferred(mask: u32) -> Option<Self> {
        super::catalog()
            .default_waveform
            .filter(|id| id.supported(mask))
            .or_else(|| Self::available(mask).next())
    }

    /// Whether the target advertises this effect.
    #[must_use]
    pub fn supported(self, mask: u32) -> bool {
        mask & (1_u32 << self.into_inner()) != 0
    }
}

/// How to play one following effect. Delay begins after the last acknowledgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NextPulse {
    /// Pause before this effect, in milliseconds.
    pub after_ms: DoubleGap,
    /// Firmware waveform, independent of intensity.
    pub effect: EffectId,
}

/// An immediate effect and optional follow-ups. The same shape is used for
/// saved patterns and one-shot draft previews. Never transmit names in IPC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PulseSequence {
    /// The first effect is never delayed.
    pub first: EffectId,
    /// One gap and one effect per subsequent step.
    #[serde(default)]
    pub then: Vec<NextPulse>,
}

impl PulseSequence {
    /// Keep the number of HID exchanges bounded during a notification.
    pub const MAX_STEPS: usize = 5;
    /// Leave at least half the two-second budget for acknowledgements.
    pub const MAX_PAUSE_MS: u32 = 1000;

    /// Required before scheduling anything, including untrusted IPC previews.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.then.len() < Self::MAX_STEPS
            && self
                .then
                .iter()
                .map(|s| u32::from(s.after_ms.into_inner()))
                .sum::<u32>()
                <= Self::MAX_PAUSE_MS
    }

    /// Every requested effect in order. The first pause is always zero.
    pub fn steps(&self) -> impl Iterator<Item = (u16, EffectId)> + '_ {
        std::iter::once((0, self.first)).chain(
            self.then
                .iter()
                .map(|s| (s.after_ms.into_inner(), s.effect)),
        )
    }

    /// Preflight the whole pattern. Do not silently omit an unsupported step.
    #[must_use]
    pub fn playable(&self, mask: u32) -> bool {
        self.is_valid() && self.steps().all(|(_, wave)| wave.supported(mask))
    }
}

/// A named pattern shared across all notification sources and devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedPattern {
    /// Rules store this stable ID.
    pub id: PatternId,
    /// A user-defined label, local to the configuration.
    pub name: String,
    /// Timings and waveform IDs.
    pub sequence: PulseSequence,
}

impl NotificationHaptics {
    /// Look up a reusable pattern, including during editing.
    #[must_use]
    pub fn pattern(&self, id: PatternId) -> Option<&SavedPattern> {
        self.patterns.iter().find(|p| p.id == id)
    }

    /// A missing or invalid pattern cannot consume an event or grant Windows
    /// permission to fetch text solely on its behalf.
    #[must_use]
    pub fn enabled(&self, mode: Feedback) -> bool {
        match mode {
            Feedback::Off => false,
            Feedback::Single | Feedback::Double => true,
            Feedback::Pattern(id) => self.pattern(id).is_some_and(|p| p.sequence.is_valid()),
        }
    }

    /// Reject ambiguous IDs, duplicate names and unplayable timing on save.
    pub(super) fn validate_patterns(&self) -> Result<(), &'static str> {
        let mut ids = std::collections::HashSet::new();
        let mut names = std::collections::HashSet::new();
        for p in &self.patterns {
            if p.name.trim().is_empty()
                || !names.insert(p.name.trim().to_lowercase())
                || !ids.insert(p.id)
                || !p.sequence.is_valid()
            {
                return Err("invalid or duplicate notification pattern");
            }
        }
        Ok(())
    }
}

impl Config {
    fn notification_overrides(&self) -> impl Iterator<Item = Feedback> + '_ {
        self.devices
            .values()
            .filter_map(|d| d.notification_feedback.as_ref())
            .flat_map(|m| m.values().copied())
    }

    /// Never give a new pattern the ID of a missing pattern still referenced
    /// in hand-edited rules or by another mouse. Saving must not enable it.
    #[must_use]
    pub fn next_notification_pattern_id(&self) -> Option<PatternId> {
        let settings = &self.app_settings.notification_haptics;
        let choices = settings
            .rules
            .iter()
            .map(|r| r.feedback)
            .chain(self.notification_overrides());
        let mut reserved: std::collections::HashSet<_> =
            settings.patterns.iter().map(|p| p.id).collect();
        for choice in choices {
            if let Feedback::Pattern(id) = choice {
                reserved.insert(id);
            }
        }
        let last = reserved.iter().map(|id| id.get()).max().unwrap_or_default();
        last.checked_add(1).and_then(PatternId::new).or_else(|| {
            (1..=u32::MAX)
                .filter_map(PatternId::new)
                .find(|id| !reserved.contains(id))
        })
    }

    /// Count global rule references and per-device choices, including
    /// inactive channels and disconnected mice.
    #[must_use]
    pub fn notification_pattern_usage(&self, id: PatternId) -> (usize, usize) {
        let mode = Feedback::Pattern(id);
        let shared = self
            .app_settings
            .notification_haptics
            .rules
            .iter()
            .filter(|r| r.feedback == mode)
            .count();
        let overrides = self.notification_overrides().filter(|m| *m == mode).count();
        (shared, overrides)
    }
}
