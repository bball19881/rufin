//! A server's smart playlist rules in the server's own shape, and what its editor offers. The
//! server evaluates the rules; Rufin reads them from it, and writes them to it on Save, as it
//! does a playlist's name.

use localization::{msgid, tr};
use serde::{Deserialize, Serialize};

/// The servers whose smart playlists Rufin edits.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum SmartServer {
    Navidrome,
    Plex,
}

/// What a rule compares, which gives its title; each server writes it its own way.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum RuleMeaning {
    Is,
    IsNot,
    Contains,
    NotContains,
    StartsWith,
    EndsWith,
    Above,
    Below,
    InRange,
    Before,
    After,
    InTheLast,
    NotInTheLast,
    IsEmpty,
    IsNotEmpty,
    IsTrue,
    IsFalse,
}

impl RuleMeaning {
    pub fn title(self) -> String {
        tr(match self {
            Self::Is => msgid("is"),
            Self::IsNot => msgid("is not"),
            Self::Contains => msgid("contains"),
            Self::NotContains => msgid("does not contain"),
            Self::StartsWith => msgid("starts with"),
            Self::EndsWith => msgid("ends with"),
            Self::Above => msgid("above"),
            Self::Below => msgid("below"),
            Self::InRange => msgid("range"),
            Self::Before => msgid("before"),
            Self::After => msgid("after"),
            Self::InTheLast => msgid("in the last"),
            Self::NotInTheLast => msgid("not in the last"),
            Self::IsEmpty => msgid("is empty"),
            Self::IsNotEmpty => msgid("is not empty"),
            Self::IsTrue => msgid("is true"),
            Self::IsFalse => msgid("is false"),
        })
    }
}

/// What a rule's value is.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum RuleValueKind {
    None,
    Text,
    Number,
    NumberRange,
    Date,
    DateRange,
    Bool,
    /// A count of days back from now.
    Days,
    /// A count of days, weeks, months or years back from now.
    Period,
    /// One of the field's choices.
    Choice,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum PeriodUnit {
    Days,
    Weeks,
    Months,
    Years,
}

impl PeriodUnit {
    pub const ALL: [Self; 4] = [Self::Days, Self::Weeks, Self::Months, Self::Years];

    pub fn title(self) -> String {
        tr(match self {
            Self::Days => msgid("days"),
            Self::Weeks => msgid("weeks"),
            Self::Months => msgid("months"),
            Self::Years => msgid("years"),
        })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum RuleValue {
    None,
    Text(String),
    Number(f64),
    NumberRange {
        min: f64,
        max: f64,
    },
    /// `YYYY-MM-DD`.
    Date(String),
    DateRange {
        start: String,
        end: String,
    },
    Bool(bool),
    Period {
        count: u32,
        unit: PeriodUnit,
    },
    /// The key of one of the field's choices.
    Choice(String),
}

impl RuleValue {
    /// The value a rule of `kind` starts with.
    pub fn first(kind: RuleValueKind) -> Self {
        match kind {
            RuleValueKind::None => Self::None,
            RuleValueKind::Text => Self::Text(String::new()),
            RuleValueKind::Number => Self::Number(0.0),
            RuleValueKind::NumberRange => Self::NumberRange { min: 0.0, max: 0.0 },
            RuleValueKind::Date => Self::Date(String::new()),
            RuleValueKind::DateRange => Self::DateRange {
                start: String::new(),
                end: String::new(),
            },
            RuleValueKind::Bool => Self::Bool(true),
            RuleValueKind::Days => Self::Number(30.0),
            RuleValueKind::Period => Self::Period {
                count: 30,
                unit: PeriodUnit::Days,
            },
            RuleValueKind::Choice => Self::Choice(String::new()),
        }
    }
}

/// One rule: the server's field and operator keys and the value.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerRule {
    pub field: String,
    pub operator: String,
    pub value: RuleValue,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum ServerRuleNode {
    Rule(ServerRule),
    Group(ServerRuleGroup),
}

/// Rules and groups that must all hold, or of which one must.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerRuleGroup {
    pub any: bool,
    pub members: Vec<ServerRuleNode>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerSort {
    pub field: String,
    pub descending: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Enum))]
pub enum ServerLimit {
    Tracks(u32),
    /// A share of the matches, from 1 to 100.
    Percent(u8),
}

/// A smart playlist's rules, in the server's shape.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerSmartRules {
    pub root: ServerRuleGroup,
    /// In order; none sorts as the server does by default.
    pub sort: Vec<ServerSort>,
    pub limit: Option<ServerLimit>,
    /// What the definition holds besides these, as the server wrote it, saved back with them.
    pub server: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct RuleOperator {
    pub key: String,
    pub meaning: RuleMeaning,
    pub title: String,
    pub value: RuleValueKind,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct RuleChoice {
    pub key: String,
    pub title: String,
}

/// A field the server's rules take, with the operators it compares by.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct RuleField {
    pub key: String,
    pub title: String,
    /// The heading it is listed under in the field menu; empty for none.
    pub section: String,
    pub operators: Vec<RuleOperator>,
    /// The values a Choice operator offers.
    pub choices: Vec<RuleChoice>,
    /// For a rating, how many of its units make a star.
    pub star_units: Option<u8>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct SortField {
    pub key: String,
    pub title: String,
}

/// What the editor offers for a server.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerSmartCatalog {
    pub fields: Vec<RuleField>,
    pub sorts: Vec<SortField>,
    pub limits_by_percent: bool,
}

impl ServerSmartCatalog {
    pub fn field(&self, key: &str) -> Option<&RuleField> {
        self.fields.iter().find(|field| field.key == key)
    }

    /// A rule on `key`, with its first operator, as Add rule makes it.
    pub fn rule(&self, key: &str) -> Option<ServerRule> {
        let operator = self.field(key)?.operators.first()?;
        Some(ServerRule {
            field: key.to_owned(),
            operator: operator.key.clone(),
            value: RuleValue::first(operator.value),
        })
    }
}

/// A server's smart playlist: what its editor offers, its rules, and whether they change.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct ServerSmartPlaylist {
    pub server: SmartServer,
    pub catalog: ServerSmartCatalog,
    pub rules: ServerSmartRules,
    /// False where the server reads them from a file, which its next scan reads again.
    pub editable: bool,
}

pub(crate) fn operator(key: &str, meaning: RuleMeaning, value: RuleValueKind) -> RuleOperator {
    RuleOperator {
        key: key.to_owned(),
        meaning,
        title: meaning.title(),
        value,
    }
}
