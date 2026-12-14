//! Plex's smart playlist filters, read from the filter address as they are and written back:
//! every field, group and sort Plex keeps has its place in the rules, and the search's other
//! parameters (its section, a grouping) are saved back with them. The editor's fields, their
//! titles and their choices are the section's own, as Plex lists them.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::form_urlencoded;

use crate::SourceError;
use crate::smart_rules::{
    PeriodUnit, RuleChoice, RuleField, RuleMeaning as M, RuleOperator, RuleValue as V,
    RuleValueKind as K, ServerLimit, ServerRule, ServerRuleGroup, ServerRuleNode,
    ServerSmartCatalog, ServerSmartRules, ServerSort, SortField, operator,
};

/// Parameters that are not filters; sort and limit are the rules', the rest is kept.
const PARAMETERS: [&str; 6] = ["type", "sort", "limit", "group", "having", "includeGuids"];
/// The marker of the relative date operators, which Plex writes as its date ones.
const RELATIVE: char = '-';

/// What the filters hold besides the rules: the section path and its other parameters.
#[derive(Default, Deserialize, Serialize)]
struct Server {
    path: String,
    parameters: Vec<(String, String)>,
}

fn operators(kind: &str) -> Vec<RuleOperator> {
    match kind {
        "string" => vec![
            operator("=", M::Contains, K::Text),
            operator("!=", M::NotContains, K::Text),
            operator("==", M::Is, K::Text),
            operator("!==", M::IsNot, K::Text),
            operator("<=", M::StartsWith, K::Text),
            operator(">=", M::EndsWith, K::Text),
        ],
        "integer" => vec![
            operator(">>=", M::Above, K::Number),
            operator("<<=", M::Below, K::Number),
            operator("=", M::Is, K::Number),
            operator("!=", M::IsNot, K::Number),
        ],
        "boolean" => vec![
            operator("=", M::IsTrue, K::None),
            operator("!=", M::IsFalse, K::None),
        ],
        "date" => vec![
            operator(">>=-", M::InTheLast, K::Period),
            operator("<<=-", M::NotInTheLast, K::Period),
            operator("<<=", M::Before, K::Date),
            operator(">>=", M::After, K::Date),
        ],
        // A tag, and the languages and resolutions Plex lists like one.
        _ => vec![
            operator("=", M::Is, K::Choice),
            operator("!=", M::IsNot, K::Choice),
        ],
    }
}

/// The address of a tag field's choices, as the section lists its filters.
pub(super) fn choice_paths(meta: &Value) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    for kind in meta["Type"].as_array().into_iter().flatten() {
        let Some(type_name) = kind["type"].as_str() else {
            continue;
        };
        for filter in kind["Filter"].as_array().into_iter().flatten() {
            if let (Some(name), Some(path)) = (filter["filter"].as_str(), filter["key"].as_str()) {
                paths.push((format!("{type_name}.{name}"), path.to_owned()));
            }
        }
    }
    paths
}

/// What the editor offers: the section's track, album and artist fields, with the choices of
/// its tags, and fields and sorts `rules` name that the section does not list.
pub(super) fn catalog(
    meta: &Value,
    choices: &[(String, Vec<RuleChoice>)],
    rules: &ServerSmartRules,
) -> ServerSmartCatalog {
    let mut fields = Vec::new();
    let mut sorts = Vec::new();
    for kind in meta["Type"].as_array().into_iter().flatten() {
        let (Some(type_name), Some(section)) = (kind["type"].as_str(), kind["title"].as_str())
        else {
            continue;
        };
        if !matches!(type_name, "artist" | "album" | "track") {
            continue;
        }
        for field in kind["Field"].as_array().into_iter().flatten() {
            let (Some(key), Some(title), Some(value)) = (
                field["key"].as_str(),
                field["title"].as_str(),
                field["type"].as_str(),
            ) else {
                continue;
            };
            if fields.iter().any(|known: &RuleField| known.key == key) {
                continue;
            }
            fields.push(RuleField {
                key: key.to_owned(),
                title: title.to_owned(),
                section: section.to_owned(),
                operators: operators(value),
                choices: choices
                    .iter()
                    .find(|(field, _)| field == key)
                    .map(|(_, choices)| choices.clone())
                    .unwrap_or_default(),
                star_units: key.ends_with(".userRating").then_some(2),
            });
        }
        if type_name == "track" {
            for sort in kind["Sort"].as_array().into_iter().flatten() {
                if let (Some(key), Some(title)) = (sort["key"].as_str(), sort["title"].as_str()) {
                    sorts.push(SortField {
                        key: key.to_owned(),
                        title: title.to_owned(),
                    });
                }
            }
        }
    }
    let mut named = Vec::new();
    collect_fields(&rules.root, &mut named);
    for key in named {
        if !fields.iter().any(|field| field.key == key) {
            fields.push(RuleField {
                title: key.clone(),
                key,
                section: String::new(),
                operators: operators("string"),
                choices: Vec::new(),
                star_units: None,
            });
        }
    }
    for sort in &rules.sort {
        if !sorts.iter().any(|known| known.key == sort.field) {
            sorts.push(SortField {
                key: sort.field.clone(),
                title: sort.field.clone(),
            });
        }
    }
    ServerSmartCatalog {
        fields,
        sorts,
        limits_by_percent: false,
    }
}

fn collect_fields(group: &ServerRuleGroup, into: &mut Vec<String>) {
    for member in &group.members {
        match member {
            ServerRuleNode::Rule(rule) => into.push(rule.field.clone()),
            ServerRuleNode::Group(group) => collect_fields(group, into),
        }
    }
}

/// A filter's field with its type, as tracks are what a playlist searches.
fn typed(field: &str) -> String {
    if field.contains('.') {
        field.to_owned()
    } else {
        format!("track.{field}")
    }
}

fn date_text(seconds: i64) -> Option<String> {
    let date = time::OffsetDateTime::from_unix_timestamp(seconds)
        .ok()?
        .date();
    Some(format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    ))
}

fn date_seconds(text: &str) -> Option<i64> {
    let format = time::macros::format_description!("[year]-[month]-[day]");
    Some(
        time::Date::parse(text.trim(), format)
            .ok()?
            .midnight()
            .assume_utc()
            .unix_timestamp(),
    )
}

/// A relative date as Plex writes it: `-30d`, `-2w`, `-1mon`, `-1y`.
fn period(value: &str) -> Option<(u32, PeriodUnit)> {
    let value = value.strip_prefix('-')?;
    let (count, unit) = value.split_at_checked(value.find(|c: char| !c.is_ascii_digit())?)?;
    let count = count.parse().ok()?;
    let unit = match unit {
        "d" => PeriodUnit::Days,
        "w" => PeriodUnit::Weeks,
        "mon" => PeriodUnit::Months,
        "y" => PeriodUnit::Years,
        _ => return None,
    };
    Some((count, unit))
}

fn period_text(count: u32, unit: PeriodUnit) -> String {
    let unit = match unit {
        PeriodUnit::Days => "d",
        PeriodUnit::Weeks => "w",
        PeriodUnit::Months => "mon",
        PeriodUnit::Years => "y",
    };
    format!("-{count}{unit}")
}

/// One filter from its query pair: `track.title==x` reads as the key `track.title` and the
/// value `=x`, and the operator's leading characters go with the key.
fn rule(key: &str, value: &str, kinds: &dyn Fn(&str) -> Option<String>) -> ServerRule {
    let (key, value) = match value.strip_prefix('=') {
        Some(value) => (format!("{key}="), value),
        None => (key.to_owned(), value),
    };
    let (field, operator) = key
        .find(|c: char| matches!(c, '!' | '<' | '>' | '=' | '&'))
        .and_then(|at| key.split_at_checked(at))
        .unwrap_or((&key, ""));
    let field = typed(field);
    let mut operator = format!("{operator}=");
    let kind = kinds(&field).unwrap_or_else(|| "string".to_owned());
    let value = match kind.as_str() {
        "date" => match period(value) {
            Some((count, unit)) => {
                operator.push(RELATIVE);
                V::Period { count, unit }
            }
            None => match value.parse::<i64>().ok().and_then(date_text) {
                Some(date) => V::Date(date),
                None => V::Date(value.to_owned()),
            },
        },
        "integer" => value
            .parse()
            .map_or_else(|_| V::Text(value.to_owned()), V::Number),
        "boolean" => V::None,
        "string" => V::Text(value.to_owned()),
        _ => V::Choice(value.to_owned()),
    };
    ServerRule {
        field,
        operator,
        value,
    }
}

/// The members of a group, up to its `pop`.
fn group(
    pairs: &mut std::slice::Iter<'_, (String, String)>,
    kinds: &dyn Fn(&str) -> Option<String>,
) -> Result<ServerRuleGroup, SourceError> {
    let mut any = None;
    let mut members = Vec::new();
    while let Some((key, value)) = pairs.next() {
        match key.as_str() {
            "push" => members.push(ServerRuleNode::Group(group(pairs, kinds)?)),
            "pop" => break,
            "and" | "or" => {
                let or = key == "or";
                if any.replace(or).is_some_and(|was| was != or) {
                    return Err(SourceError::Other(
                        "Plex filters mix and with or in one group".into(),
                    ));
                }
            }
            _ => members.push(ServerRuleNode::Rule(rule(key, value, kinds))),
        }
    }
    Ok(ServerRuleGroup {
        any: any.unwrap_or(false),
        members,
    })
}

/// The section path and the query of a filter address, as Plex writes it in `content`.
fn query_of(content: &str) -> (String, String) {
    let decoded = percent_encoding::percent_decode_str(content)
        .decode_utf8_lossy()
        .into_owned();
    let search = decoded
        .find("/library/")
        .and_then(|at| decoded.get(at..))
        .unwrap_or(&decoded);
    match search.split_once('?') {
        Some((path, query)) => (path.to_owned(), query.to_owned()),
        None => (search.to_owned(), String::new()),
    }
}

/// The section a filter address searches.
pub(super) fn section(content: &str) -> Option<String> {
    let (path, _) = query_of(content);
    let rest = path.strip_prefix("/library/sections/")?;
    Some(rest.split('/').next()?.to_owned())
}

/// The kind of each field the section lists, by its key.
pub(super) fn field_kinds(meta: &Value) -> Vec<(String, String)> {
    meta["Type"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|kind| kind["Field"].as_array().into_iter().flatten())
        .filter_map(|field| {
            Some((
                field["key"].as_str()?.to_owned(),
                field["type"].as_str()?.to_owned(),
            ))
        })
        .collect()
}

/// The rules of the smart playlist whose filter address is `content`; `kinds` gives a field's
/// kind.
pub(super) fn read(
    content: &str,
    kinds: &dyn Fn(&str) -> Option<String>,
) -> Result<ServerSmartRules, SourceError> {
    let (path, query) = query_of(content);
    let mut parameters = Vec::new();
    let mut filters = Vec::new();
    let (mut sort, mut limit) = (Vec::new(), None);
    for (key, value) in form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "sort" => {
                sort = value
                    .split(',')
                    .filter(|part| !part.is_empty())
                    .map(|part| {
                        let (field, direction) = part.split_once(':').unwrap_or((part, ""));
                        ServerSort {
                            field: field.strip_prefix("track.").unwrap_or(field).to_owned(),
                            descending: direction == "desc",
                        }
                    })
                    .collect()
            }
            "limit" => {
                limit = value
                    .parse::<u32>()
                    .ok()
                    .filter(|limit| *limit > 0)
                    .map(ServerLimit::Tracks)
            }
            key if PARAMETERS.contains(&key) => {
                parameters.push((key.to_owned(), value.into_owned()))
            }
            _ => filters.push((key.into_owned(), value.into_owned())),
        }
    }
    let mut root = group(&mut filters.iter(), kinds)?;
    // A group alone at the top is the top.
    if let [ServerRuleNode::Group(only)] = &root.members[..] {
        root = only.clone();
    }
    Ok(ServerSmartRules {
        root,
        sort,
        limit,
        server: serde_json::to_string(&Server { path, parameters }).unwrap_or_default(),
    })
}

fn rule_pair(rule: &ServerRule) -> Result<(String, String), SourceError> {
    let operator = rule.operator.trim_end_matches(RELATIVE);
    let value = match &rule.value {
        V::None => "1".to_owned(),
        V::Text(text) | V::Choice(text) => text.trim().to_owned(),
        V::Number(number) if number.fract() == 0.0 => (*number as i64).to_string(),
        V::Number(number) => number.to_string(),
        V::Date(date) => date_seconds(date)
            .ok_or(SourceError::InvalidRequest(
                "A date is written as YYYY-MM-DD",
            ))?
            .to_string(),
        V::Period { count, unit } => period_text(*count, *unit),
        _ => return Err(SourceError::InvalidRequest("Plex cannot hold this rule")),
    };
    let operator = operator.strip_suffix('=').unwrap_or(operator);
    Ok((format!("{}{operator}", rule.field), value))
}

fn group_pairs(
    group: &ServerRuleGroup,
    into: &mut Vec<(String, String)>,
) -> Result<(), SourceError> {
    for (index, member) in group.members.iter().enumerate() {
        if index > 0 {
            into.push((if group.any { "or" } else { "and" }.into(), "1".into()));
        }
        match member {
            ServerRuleNode::Rule(rule) => into.push(rule_pair(rule)?),
            ServerRuleNode::Group(inner) => {
                into.push(("push".into(), "1".into()));
                group_pairs(inner, into)?;
                into.push(("pop".into(), "1".into()));
            }
        }
    }
    Ok(())
}

/// The search key a smart playlist with `rules` lists: its section's path and query.
pub(super) fn write(rules: &ServerSmartRules) -> Result<String, SourceError> {
    let server: Server = serde_json::from_str(&rules.server).unwrap_or_default();
    if server.path.is_empty() {
        return Err(SourceError::InvalidRequest(
            "The Plex smart playlist names no section",
        ));
    }
    let mut pairs = server.parameters;
    if !pairs.iter().any(|(key, _)| key == "type") {
        pairs.insert(0, ("type".into(), "10".into()));
    }
    if !rules.sort.is_empty() {
        let sort = rules
            .sort
            .iter()
            .map(|sort| {
                if sort.descending {
                    format!("{}:desc", sort.field)
                } else {
                    sort.field.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(",");
        pairs.push(("sort".into(), sort));
    }
    match rules.limit {
        Some(ServerLimit::Tracks(limit)) => pairs.push(("limit".into(), limit.to_string())),
        Some(ServerLimit::Percent(_)) => {
            return Err(SourceError::InvalidRequest("Plex limits by tracks"));
        }
        None => {}
    }
    let mut filters = Vec::new();
    group_pairs(&rules.root, &mut filters)?;
    // Any of several at the top is a group of its own.
    if rules.root.any && rules.root.members.len() > 1 {
        filters.insert(0, ("push".into(), "1".into()));
        filters.push(("pop".into(), "1".into()));
    }
    let mut query = form_urlencoded::Serializer::new(String::new());
    query.extend_pairs(pairs.iter().chain(&filters));
    Ok(format!("{}?{}", server.path, query.finish()))
}

/// A new smart playlist's rules, searching `section`.
pub(super) fn new_rules(section: &str) -> ServerSmartRules {
    ServerSmartRules {
        server: serde_json::to_string(&Server {
            path: format!("/library/sections/{section}/all"),
            parameters: vec![("type".into(), "10".into())],
        })
        .unwrap_or_default(),
        ..ServerSmartRules::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(field: &str) -> Option<String> {
        Some(
            match field {
                "track.title" | "artist.title" => "string",
                "track.genre" => "tag",
                "track.userRating" => "integer",
                "track.lastViewedAt" | "track.addedAt" => "date",
                _ => return None,
            }
            .to_owned(),
        )
    }

    const FRESH: &str = "library://x/directory/%2Flibrary%2Fsections%2F1%2Fall%3Ftype%3D10%26track.lastViewedAt%253C%253C%3D-1mon%26track.userRating%253E%253E%3D4%26group%3Dguid%26having%3Dmin(album.originallyAvailableAt)%26sort%3DlastViewedAt";

    fn pairs(search: &str) -> Vec<(String, String)> {
        let (_, query) = search.split_once('?').unwrap();
        form_urlencoded::parse(query.as_bytes())
            .map(|(key, value)| (key.into_owned(), value.into_owned()))
            .collect()
    }

    #[test]
    fn plex_filters_round_trip_with_months_grouping_and_sort() {
        let rules = read(FRESH, &kinds).unwrap();
        assert_eq!(
            rules.root.members[0],
            ServerRuleNode::Rule(ServerRule {
                field: "track.lastViewedAt".into(),
                operator: "<<=-".into(),
                value: V::Period {
                    count: 1,
                    unit: PeriodUnit::Months
                },
            })
        );
        let written = write(&rules).unwrap();
        assert!(written.starts_with("/library/sections/1/all?"));
        let pairs = pairs(&written);
        for pair in [
            ("type", "10"),
            ("group", "guid"),
            ("having", "min(album.originallyAvailableAt)"),
            ("sort", "lastViewedAt"),
            ("track.lastViewedAt<<", "-1mon"),
            ("and", "1"),
            ("track.userRating>>", "4"),
        ] {
            assert!(
                pairs.contains(&(pair.0.to_owned(), pair.1.to_owned())),
                "{pair:?} in {pairs:?}"
            );
        }
        assert_eq!(read(&written, &kinds).unwrap(), rules);
    }

    #[test]
    fn nested_groups_round_trip() {
        let content = "/library/sections/2/all?type=10&push=1&track.genre=7&or=1&push=1&artist.title%3D=Abba&and=1&track.addedAt%3E%3E=-2w&pop=1&pop=1&limit=25";
        let rules = read(content, &kinds).unwrap();
        assert!(rules.root.any);
        assert_eq!(rules.root.members.len(), 2);
        assert_eq!(rules.limit, Some(ServerLimit::Tracks(25)));
        assert_eq!(read(&write(&rules).unwrap(), &kinds).unwrap(), rules);
        assert_eq!(section(content).as_deref(), Some("2"));
    }
}
