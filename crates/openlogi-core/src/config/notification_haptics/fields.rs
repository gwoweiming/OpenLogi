//! Local value projection. Only the Codex adapter computes its two derived
//! fields. All other senders expose their own JSON verbatim to the matcher.
use serde_json::Value;

/// Raw fields for the selected local source.
#[derive(Clone, Copy)]
pub enum Fields<'a> {
    /// The application identity and, only when needed, the toast text.
    Windows {
        /// Windows AppUserModelID.
        id: &'a str,
        /// Application display name.
        name: &'a str,
        /// Title followed by one line per text element.
        text: &'a str,
    },
    /// Unmodified JSON from another local application. No Codex-specific keys.
    Json(&'a Value),
    /// A JSON event received by the Codex adapter.
    Hook {
        /// Original event. Never serialized into the agent request.
        event: &'a Value,
        /// Locally verified reviewer. Never obtained from untrusted input.
        reviewer: &'a dyn Fn() -> Option<&'a str>,
    },
}

impl Fields<'_> {
    pub(super) fn is_json(self) -> bool {
        !matches!(self, Self::Windows { .. })
    }
    pub(super) fn deferred(self, field: &str) -> bool {
        matches!(self, Self::Hook { .. }) && field == "$reviewer"
    }
    pub(super) fn read(&self, field: &str) -> Option<std::borrow::Cow<'_, str>> {
        use std::borrow::Cow;
        match self {
            Self::Windows { id, name, text } => match field {
                "app_id" => Some(Cow::Borrowed(id)),
                "app_name" => Some(Cow::Borrowed(name)),
                "text" => Some(Cow::Borrowed(text)),
                "title" => text.lines().next().map(Cow::Borrowed),
                "body" => text.split_once('\n').map(|(_, body)| Cow::Borrowed(body)),
                _ => None,
            },
            Self::Hook { reviewer, .. } if field == "$reviewer" => reviewer().map(Cow::Borrowed),
            Self::Hook { event, .. } if field == "$card" => {
                valid_questions(event).then_some(Cow::Borrowed("true"))
            }
            Self::Hook { event, .. } | Self::Json(event) => {
                let mut at = *event;
                for part in field.split('.') {
                    at = if at.is_array() {
                        at.get(part.parse::<usize>().ok()?)?
                    } else {
                        at.get(part)?
                    };
                }
                match at {
                    Value::Null => None,
                    Value::String(value) => Some(Cow::Borrowed(value)),
                    Value::Array(a) if a.is_empty() => None,
                    Value::Object(o) if o.is_empty() => None,
                    other => Some(Cow::Owned(other.to_string())),
                }
            }
        }
    }
}

// A structural field for the original card preset. Matching tool names and
// deciding whether this field is required are both left to editable rules.
fn valid_questions(event: &Value) -> bool {
    let filled = |v: &Value| v.as_str().is_some_and(|s| !s.trim().is_empty());
    event["tool_input"]["questions"]
        .as_array()
        .is_some_and(|questions| {
            !questions.is_empty()
                && questions.iter().all(|q| {
                    filled(&q["question"])
                        || (filled(&q["title"])
                            && q.get("options").is_none_or(|options| {
                                options.is_null()
                                    || options.as_array().is_some_and(|choices| {
                                        !choices.is_empty() && choices.iter().all(filled)
                                    })
                            }))
                })
        })
}
