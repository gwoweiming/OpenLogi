//! Shared filter language. A preset is copied into an ordinary list of clauses.
//! Match notification text locally and keep the original strings out of IPC.
use super::Fields;
use regex::RegexBuilder;
use serde::{Deserialize, Serialize};

/// Logical relation between clauses in a filter.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Join {
    /// All clauses must match.
    #[default]
    All,
    /// At least one clause must match.
    Any,
}

/// One comparison. Negative comparisons veto the entire list of alternatives.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Operator {
    /// Any listed substring.
    #[default]
    Contains,
    /// None of the listed substrings.
    Excludes,
    /// Exact value, ignoring case.
    Equals,
    /// Different from every listed value.
    NotEquals,
    /// Prefix of a line.
    StartsWith,
    /// Suffix of a line.
    EndsWith,
    /// A complete word or marker bounded by whitespace or punctuation.
    Token,
    /// No complete occurrence of the listed markers.
    NotToken,
    /// A regular expression with bounded compilation cost.
    Regex,
    /// No regular expression match.
    NotRegex,
    /// A nonempty value is present.
    Exists,
    /// Absent, null or empty.
    Missing,
}

impl Operator {
    /// Presence checks have no argument.
    #[must_use]
    pub const fn needs_value(self) -> bool {
        !matches!(self, Self::Exists | Self::Missing)
    }

    fn negative(self) -> bool {
        matches!(
            self,
            Self::Excludes | Self::NotEquals | Self::NotRegex | Self::NotToken | Self::Missing
        )
    }
}

/// A field, comparison and editable value. For Hook events, field names may
/// be dotted JSON paths. Numeric components select one item of an array.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clause {
    /// Field in the current notification.
    pub field: String,
    /// Comparison to apply.
    pub op: Operator,
    /// Alternatives, or a single unmodified regular expression.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

/// A flat, reusable predicate for notifications and hook events.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Filter {
    /// Combine all tests with AND or OR.
    pub join: Join,
    /// The empty list accepts a notification from the selected source.
    pub clauses: Vec<Clause>,
}

/// Problems the editor can report before saving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleProblem {
    /// No application selected.
    Empty,
    /// Reserved namespace for a non-Windows source.
    Reserved,
    /// Hook source ID is empty or unsafe to use in a command.
    Source,
    /// No valid field was selected.
    Field,
    /// A comparison needs an argument.
    Terms,
    /// A regular expression is malformed or too expensive.
    Regex,
    /// Hook rules require an explicit event or another constraint.
    EmptyHook,
}

/// Shared between the editor and the matcher.
pub fn terms(list: &str) -> impl Iterator<Item = &str> {
    list.split([',', '，', ';', '；'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The Windows metadata available to the condition editor.
pub const WINDOWS_FIELDS: &[&str] = &["text", "title", "body", "app_name", "app_id"];

fn pattern(value: &str) -> Result<regex::Regex, RuleProblem> {
    if value.trim().is_empty() || value.len() > 4096 {
        return Err(RuleProblem::Regex);
    }
    RegexBuilder::new(value)
        .case_insensitive(true)
        .multi_line(true)
        .size_limit(512 * 1024)
        .dfa_size_limit(512 * 1024)
        .build()
        .map_err(|_| RuleProblem::Regex)
}

// A leading ^ anchors a literal to a line start. A trailing $ anchors it
// to the end. Punctuation-delimited tags can touch the message on either side.
// This is a literal list, never a regex assembled from a user's terms.
fn token(text: &str, term: &str) -> bool {
    let start = term.starts_with('^');
    let end = term.ends_with('$');
    let term = term.strip_prefix('^').unwrap_or(term);
    let term = term.strip_suffix('$').unwrap_or(term);
    if term.is_empty() {
        return false;
    }
    let left = |c: char| c.is_whitespace() || "[【(（:：,，、。".contains(c);
    let right = |c: char| c.is_whitespace() || "]】)）:：,，、。.！!？?…;；".contains(c);
    text.lines().map(str::trim).any(|line| {
        line.match_indices(term).any(|(i, _)| {
            let before = if start {
                i == 0
            } else {
                end || term.starts_with(['[', '【'])
                    || line[..i].chars().next_back().is_none_or(left)
            };
            let after = &line[i + term.len()..];
            before
                && if end {
                    after.is_empty()
                } else {
                    term.ends_with([']', '】', '：', ':']) || after.chars().next().is_none_or(right)
                }
        })
    })
}

impl Clause {
    /// Construct a comparison for the editor or an imported filter.
    #[must_use]
    pub fn new(field: &str, op: Operator, value: &str) -> Self {
        Self {
            field: field.to_owned(),
            op,
            value: value.to_owned(),
        }
    }

    /// Check a field name and its operand. No regular expressions cross IPC.
    #[must_use]
    pub fn problem(&self, hook: bool) -> Option<RuleProblem> {
        self.prepare(hook).err()
    }

    fn prepare(&self, hook: bool) -> Result<Option<regex::Regex>, RuleProblem> {
        if self.field.trim().is_empty()
            || self.field.len() > 256
            || self.field.split('.').any(str::is_empty)
            || (!hook && !WINDOWS_FIELDS.contains(&self.field.as_str()))
        {
            return Err(RuleProblem::Field);
        }
        if matches!(self.op, Operator::Regex | Operator::NotRegex) {
            return pattern(&self.value).map(Some);
        }
        if self.op.needs_value() && terms(&self.value).next().is_none() {
            return Err(RuleProblem::Terms);
        }
        if matches!(self.op, Operator::Token | Operator::NotToken)
            && terms(&self.value).any(|s| matches!(s, "^" | "$" | "^$"))
        {
            return Err(RuleProblem::Terms);
        }
        Ok(None)
    }

    fn matches(&self, fields: Fields<'_>, compiled: Option<&regex::Regex>) -> bool {
        let value = fields.read(&self.field);
        let text = value.as_deref().unwrap_or_default().trim();
        let matched = match self.op {
            Operator::Exists | Operator::Missing => !text.is_empty(),
            Operator::Regex | Operator::NotRegex => {
                let Some(re) = compiled else {
                    return false;
                };
                re.is_match(text)
            }
            op => {
                let fold = |s: &str| {
                    let lower = s.to_lowercase();
                    if matches!(op, Operator::Token | Operator::NotToken) {
                        lower.replace('＠', "@")
                    } else {
                        lower
                    }
                };
                let lower = fold(text);
                terms(&self.value).any(|term| {
                    let term = fold(term);
                    match op {
                        Operator::Contains | Operator::Excludes => lower.contains(&term),
                        Operator::Equals | Operator::NotEquals => lower == term,
                        Operator::StartsWith => lower
                            .lines()
                            .any(|line| line.trim_start().starts_with(&term)),
                        Operator::EndsWith => {
                            lower.lines().any(|line| line.trim_end().ends_with(&term))
                        }
                        Operator::Token | Operator::NotToken => token(&lower, &term),
                        _ => false,
                    }
                })
            }
        };
        matched != self.op.negative()
    }
}

impl Filter {
    /// Empty filters match all events allowed by the source. Invalid
    /// operands cannot accidentally turn a negative match into a catch-all.
    #[must_use]
    pub fn matches(&self, fields: Fields<'_>) -> bool {
        let hook = fields.is_json();
        if self.clauses.is_empty() {
            return true;
        }
        // Defer external lookups. Validate even after a short circuit so an
        // invalid condition in an OR cannot make the whole filter match.
        let initial = self.join == Join::All;
        let mut result = initial;
        let (cheap, expensive) = (
            self.clauses.iter().filter(|c| !fields.deferred(&c.field)),
            self.clauses.iter().filter(|c| fields.deferred(&c.field)),
        );
        for clause in cheap.chain(expensive) {
            let Ok(regex) = clause.prepare(hook) else {
                return false;
            };
            if result == initial {
                result = clause.matches(fields, regex.as_ref());
            }
        }
        result
    }
}
