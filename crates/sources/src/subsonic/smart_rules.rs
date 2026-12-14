//! Navidrome's smart playlist criteria, read as they are and written back: every field, group
//! and sort Navidrome keeps has its place in the rules, and what else the criteria hold (a
//! refresh delay, an offset) is saved back with them.

use localization::{msgid, tr};
use serde_json::{Map, Value, json};

use crate::SourceError;
use crate::smart_rules::{
    RuleChoice, RuleField, RuleMeaning as M, RuleValue as V, RuleValueKind as K, ServerLimit,
    ServerRule, ServerRuleGroup, ServerRuleNode, ServerSmartCatalog, ServerSmartRules, ServerSort,
    SortField, operator,
};

/// The criteria keys the rules hold; the rest is saved back as it was.
const READ_KEYS: [&str; 6] = ["all", "any", "sort", "order", "limit", "limitPercent"];
/// Ratings, which Navidrome keeps in whole stars.
const RATINGS: [&str; 4] = ["rating", "albumrating", "artistrating", "averagerating"];

/// Navidrome's fields, as Feishin lists them, by the kind of their values.
const FIELDS: &[(&str, K, &str)] = &[
    ("album", K::Text, msgid("Album")),
    ("albumartist", K::Text, msgid("Album artist")),
    ("albumartists", K::Text, msgid("Album artists")),
    ("albumcomment", K::Text, msgid("Album comment")),
    ("albumdateadded", K::Date, msgid("Album date added")),
    ("albumdatemodified", K::Date, msgid("Album date modified")),
    ("albumduration", K::Number, msgid("Album duration")),
    ("albumsongcount", K::Number, msgid("Album song count")),
    ("albumsize", K::Number, msgid("Album size")),
    ("albumdateloved", K::Date, msgid("Album date favorited")),
    ("albumlastplayed", K::Date, msgid("Album last played")),
    ("albumdaterated", K::Date, msgid("Album date rated")),
    ("albumloved", K::Bool, msgid("Album is favorite")),
    ("albumplaycount", K::Number, msgid("Album play count")),
    ("albumrating", K::Number, msgid("Album rating")),
    ("albumtype", K::Text, msgid("Album type")),
    ("albumversion", K::Text, msgid("Album version")),
    ("arranger", K::Text, msgid("Arranger")),
    ("artist", K::Text, msgid("Artist")),
    ("artistdateloved", K::Date, msgid("Artist date favorited")),
    ("artistlastplayed", K::Date, msgid("Artist last played")),
    ("artistdaterated", K::Date, msgid("Artist date rated")),
    ("artistloved", K::Bool, msgid("Artist is favorite")),
    ("artistplaycount", K::Number, msgid("Artist play count")),
    ("artistrating", K::Number, msgid("Artist rating")),
    ("artists", K::Text, msgid("Artists")),
    ("asin", K::Text, msgid("ASIN")),
    ("averagerating", K::Number, msgid("Average rating")),
    ("barcode", K::Text, msgid("Barcode")),
    ("bitdepth", K::Number, msgid("Bit depth")),
    ("bitrate", K::Number, msgid("Bitrate")),
    ("bpm", K::Number, msgid("BPM")),
    ("catalognumber", K::Text, msgid("Catalog number")),
    ("channels", K::Number, msgid("Channels")),
    ("comment", K::Text, msgid("Comment")),
    ("composer", K::Text, msgid("Composer")),
    ("codec", K::Text, msgid("Codec")),
    ("conductor", K::Text, msgid("Conductor")),
    ("copyright", K::Text, msgid("Copyright")),
    ("dateadded", K::Date, msgid("Date added")),
    ("dateloved", K::Date, msgid("Date favorited")),
    ("lastplayed", K::Date, msgid("Last played")),
    ("datemodified", K::Date, msgid("Date modified")),
    ("djmixer", K::Text, msgid("DJ mixer")),
    ("director", K::Text, msgid("Director")),
    ("discnumber", K::Number, msgid("Disc number")),
    ("discsubtitle", K::Text, msgid("Disc subtitle")),
    ("disctotal", K::Number, msgid("Disc total")),
    ("duration", K::Number, msgid("Duration")),
    ("encodedby", K::Text, msgid("Encoded by")),
    ("encodersettings", K::Text, msgid("Encoder settings")),
    ("engineer", K::Text, msgid("Engineer")),
    ("explicitstatus", K::Text, msgid("Explicit status")),
    ("filepath", K::Text, msgid("File path")),
    ("filetype", K::Text, msgid("File type")),
    ("genre", K::Text, msgid("Genre")),
    ("grouping", K::Text, msgid("Grouping")),
    ("hascoverart", K::Bool, msgid("Has cover art")),
    ("compilation", K::Bool, msgid("Compilation")),
    ("loved", K::Bool, msgid("Favorite")),
    ("isrc", K::Text, msgid("ISRC")),
    ("key", K::Text, msgid("Key")),
    ("language", K::Text, msgid("Language")),
    ("license", K::Text, msgid("License")),
    ("library_id", K::Text, msgid("Library ID")),
    ("lyricist", K::Text, msgid("Lyricist")),
    ("lyrics", K::Text, msgid("Lyrics")),
    ("media", K::Text, msgid("Media")),
    ("missing", K::Bool, msgid("Missing")),
    ("mixer", K::Text, msgid("Mixer")),
    ("mood", K::Text, msgid("Mood")),
    ("movement", K::Text, msgid("Movement")),
    ("movementname", K::Text, msgid("Movement name")),
    ("movementtotal", K::Number, msgid("Movement total")),
    (
        "mbz_album_artist_id",
        K::Text,
        msgid("MusicBrainz album artist ID"),
    ),
    ("mbz_album_id", K::Text, msgid("MusicBrainz album ID")),
    ("mbz_artist_id", K::Text, msgid("MusicBrainz artist ID")),
    (
        "musicbrainz_arrangerid",
        K::Text,
        msgid("MusicBrainz arranger ID"),
    ),
    (
        "musicbrainz_composerid",
        K::Text,
        msgid("MusicBrainz composer ID"),
    ),
    (
        "musicbrainz_conductorid",
        K::Text,
        msgid("MusicBrainz conductor ID"),
    ),
    (
        "musicbrainz_directorid",
        K::Text,
        msgid("MusicBrainz director ID"),
    ),
    ("musicbrainz_discid", K::Text, msgid("MusicBrainz disc ID")),
    (
        "musicbrainz_djmixerid",
        K::Text,
        msgid("MusicBrainz DJ mixer ID"),
    ),
    (
        "musicbrainz_engineerid",
        K::Text,
        msgid("MusicBrainz engineer ID"),
    ),
    (
        "musicbrainz_lyricistid",
        K::Text,
        msgid("MusicBrainz lyricist ID"),
    ),
    (
        "musicbrainz_mixerid",
        K::Text,
        msgid("MusicBrainz mixer ID"),
    ),
    (
        "musicbrainz_performerid",
        K::Text,
        msgid("MusicBrainz performer ID"),
    ),
    (
        "musicbrainz_producerid",
        K::Text,
        msgid("MusicBrainz producer ID"),
    ),
    (
        "mbz_recording_id",
        K::Text,
        msgid("MusicBrainz recording ID"),
    ),
    (
        "mbz_release_group_id",
        K::Text,
        msgid("MusicBrainz release group ID"),
    ),
    (
        "mbz_release_track_id",
        K::Text,
        msgid("MusicBrainz release track ID"),
    ),
    (
        "musicbrainz_remixerid",
        K::Text,
        msgid("MusicBrainz remixer ID"),
    ),
    (
        "musicbrainz_trackid",
        K::Text,
        msgid("MusicBrainz track ID"),
    ),
    ("musicbrainz_workid", K::Text, msgid("MusicBrainz work ID")),
    ("title", K::Text, msgid("Title")),
    ("originaldate", K::Date, msgid("Original date")),
    ("originalyear", K::Number, msgid("Original year")),
    ("performer", K::Text, msgid("Performer")),
    ("playcount", K::Number, msgid("Play count")),
    ("id", K::Choice, msgid("Playlist")),
    ("producer", K::Text, msgid("Producer")),
    ("rating", K::Number, msgid("Rating")),
    ("recordlabel", K::Text, msgid("Record label")),
    ("recordingdate", K::Date, msgid("Recording date")),
    ("releasecountry", K::Text, msgid("Release country")),
    ("releasedate", K::Date, msgid("Release date")),
    ("releasestatus", K::Text, msgid("Release status")),
    ("releasetype", K::Text, msgid("Release type")),
    (
        "replaygain_album_gain",
        K::Number,
        msgid("ReplayGain album gain"),
    ),
    (
        "replaygain_album_peak",
        K::Number,
        msgid("ReplayGain album peak"),
    ),
    (
        "replaygain_track_gain",
        K::Number,
        msgid("ReplayGain track gain"),
    ),
    (
        "replaygain_track_peak",
        K::Number,
        msgid("ReplayGain track peak"),
    ),
    ("remixer", K::Text, msgid("Remixer")),
    ("script", K::Text, msgid("Script")),
    ("samplerate", K::Number, msgid("Sample rate")),
    ("size", K::Number, msgid("Size")),
    ("sortalbum", K::Text, msgid("Sort album")),
    ("sortalbumartist", K::Text, msgid("Sort album artist")),
    ("albumartistssort", K::Text, msgid("Sort album artists")),
    ("sortartist", K::Text, msgid("Sort artist")),
    ("artistssort", K::Text, msgid("Sort artists")),
    ("composersort", K::Text, msgid("Sort composer")),
    ("lyricistsort", K::Text, msgid("Sort lyricist")),
    ("sorttitle", K::Text, msgid("Sort title")),
    ("subtitle", K::Text, msgid("Subtitle")),
    ("tracknumber", K::Number, msgid("Track number")),
    ("tracktotal", K::Number, msgid("Track total")),
    ("website", K::Text, msgid("Website")),
    ("work", K::Text, msgid("Work")),
    ("year", K::Number, msgid("Year")),
];

fn operators(kind: K) -> Vec<crate::smart_rules::RuleOperator> {
    let presence = [
        operator("isMissing", M::IsEmpty, K::None),
        operator("isPresent", M::IsNotEmpty, K::None),
    ];
    match kind {
        K::Text => [
            operator("contains", M::Contains, K::Text),
            operator("notContains", M::NotContains, K::Text),
            operator("startsWith", M::StartsWith, K::Text),
            operator("endsWith", M::EndsWith, K::Text),
            operator("is", M::Is, K::Text),
            operator("isNot", M::IsNot, K::Text),
        ]
        .into_iter()
        .chain(presence)
        .collect(),
        K::Number => [
            operator("gt", M::Above, K::Number),
            operator("lt", M::Below, K::Number),
            operator("is", M::Is, K::Number),
            operator("isNot", M::IsNot, K::Number),
            operator("inTheRange", M::InRange, K::NumberRange),
        ]
        .into_iter()
        .chain(presence)
        .collect(),
        K::Date => [
            operator("inTheLast", M::InTheLast, K::Days),
            operator("notInTheLast", M::NotInTheLast, K::Days),
            operator("before", M::Before, K::Date),
            operator("after", M::After, K::Date),
            operator("inTheRange", M::InRange, K::DateRange),
            operator("is", M::Is, K::Date),
            operator("isNot", M::IsNot, K::Date),
        ]
        .into_iter()
        .chain(presence)
        .collect(),
        K::Bool => vec![
            operator("is", M::Is, K::Bool),
            operator("isNot", M::IsNot, K::Bool),
        ],
        // The server's playlists, by their ids.
        K::Choice => vec![
            operator("inPlaylist", M::Is, K::Choice),
            operator("notInPlaylist", M::IsNot, K::Choice),
        ],
        _ => Vec::new(),
    }
}

fn field(key: &str, kind: K, title: String) -> RuleField {
    RuleField {
        key: key.to_owned(),
        title,
        section: String::new(),
        operators: operators(kind),
        choices: Vec::new(),
        star_units: RATINGS.contains(&key).then_some(1),
    }
}

/// What the editor offers: Navidrome's fields, and those `rules` name that it does not list,
/// a tag of the server's own, by their names.
pub(crate) fn catalog(rules: &ServerSmartRules, playlists: Vec<RuleChoice>) -> ServerSmartCatalog {
    let mut fields = FIELDS
        .iter()
        .map(|(key, kind, title)| field(key, *kind, tr(title)))
        .collect::<Vec<_>>();
    if let Some(field) = fields.iter_mut().find(|field| field.key == "id") {
        field.choices = playlists;
    }
    let mut named = Vec::new();
    collect_fields(&rules.root, &mut named);
    for key in named {
        if !fields.iter().any(|field| field.key == key) {
            fields.push(field(&key, K::Text, key.clone()));
        }
    }
    let mut sorts = fields
        .iter()
        .filter(|field| field.key != "id")
        .map(|field| SortField {
            key: field.key.clone(),
            title: field.title.clone(),
        })
        .collect::<Vec<_>>();
    sorts.push(SortField {
        key: "random".into(),
        title: tr(msgid("Random")),
    });
    ServerSmartCatalog {
        fields,
        sorts,
        limits_by_percent: true,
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

fn kind_of(key: &str) -> K {
    FIELDS
        .iter()
        .find(|(known, ..)| known.eq_ignore_ascii_case(key))
        .map_or(K::Text, |(_, kind, _)| *kind)
}

/// Navidrome's name for a field, as its table spells it.
fn canonical(key: &str) -> String {
    FIELDS
        .iter()
        .find(|(known, ..)| known.eq_ignore_ascii_case(key))
        .map_or_else(
            || key.to_ascii_lowercase(),
            |(known, ..)| (*known).to_owned(),
        )
}

fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

fn pair(value: &Value) -> Option<(&Value, &Value)> {
    match value.as_array()?.as_slice() {
        [first, second] => Some((first, second)),
        _ => None,
    }
}

fn rule(key: &str, operands: &Map<String, Value>) -> Option<ServerRule> {
    let (name, value) = operands.iter().next()?;
    let field = canonical(name);
    let catalog_operators = operators(kind_of(&field));
    let operator = catalog_operators
        .iter()
        .find(|operator| operator.key.eq_ignore_ascii_case(key))?;
    let value = match operator.value {
        K::None => V::None,
        K::Choice => V::Choice(value.as_str()?.to_owned()),
        K::Bool => V::Bool(value.as_bool()?),
        K::Number | K::Days => V::Number(number(value)?),
        K::NumberRange => {
            let (min, max) = pair(value)?;
            V::NumberRange {
                min: number(min)?,
                max: number(max)?,
            }
        }
        K::DateRange => {
            let (start, end) = pair(value)?;
            V::DateRange {
                start: text(start),
                end: text(end),
            }
        }
        K::Date => V::Date(text(value)),
        _ => V::Text(text(value)),
    };
    // isMissing with false is isPresent.
    let missing = matches!(value, V::None) && operands.values().next() == Some(&json!(false));
    let operator = match (operator.key.as_str(), missing) {
        ("isMissing", true) => "isPresent".to_owned(),
        ("isPresent", true) => "isMissing".to_owned(),
        (key, _) => key.to_owned(),
    };
    // A playlist is named by its id, which the field key carries.
    let field = if operator.ends_with("nPlaylist") {
        "id".into()
    } else {
        field
    };
    Some(ServerRule {
        field,
        operator,
        value,
    })
}

fn node(expression: &Value) -> Result<ServerRuleNode, SourceError> {
    let unreadable =
        || SourceError::Other(format!("Navidrome rule Rufin cannot read: {expression}"));
    let object = expression.as_object().ok_or_else(unreadable)?;
    let (key, value) = object.iter().next().ok_or_else(unreadable)?;
    match key.to_ascii_lowercase().as_str() {
        conjunction @ ("all" | "any") => Ok(ServerRuleNode::Group(ServerRuleGroup {
            any: conjunction == "any",
            members: value
                .as_array()
                .ok_or_else(unreadable)?
                .iter()
                .map(node)
                .collect::<Result<_, _>>()?,
        })),
        _ => rule(key, value.as_object().ok_or_else(unreadable)?)
            .map(ServerRuleNode::Rule)
            .ok_or_else(unreadable),
    }
}

/// The rules of Navidrome's criteria.
pub(crate) fn read(criteria: &Value) -> Result<ServerSmartRules, SourceError> {
    let empty = Map::new();
    let object = criteria.as_object().unwrap_or(&empty);
    let (any, members) = match (object.get("any"), object.get("all")) {
        (Some(Value::Array(members)), _) => (true, members.as_slice()),
        (_, Some(Value::Array(members))) => (false, members.as_slice()),
        _ => (false, &[][..]),
    };
    let root = ServerRuleGroup {
        any,
        members: members.iter().map(node).collect::<Result<_, _>>()?,
    };
    let text = |key| object.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let turned = text("order").eq_ignore_ascii_case("desc");
    let sort = text("sort")
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (descending, name) = match part.strip_prefix('-') {
                Some(name) => (true, name),
                None => (false, part.strip_prefix('+').unwrap_or(part)),
            };
            ServerSort {
                field: canonical(name.trim()),
                descending: descending != turned,
            }
        })
        .collect::<Vec<_>>();
    // An order with no sort turns the default, the title.
    let sort = if sort.is_empty() && turned {
        vec![ServerSort {
            field: "title".into(),
            descending: true,
        }]
    } else {
        sort
    };
    let positive = |key| {
        object
            .get(key)
            .and_then(number)
            .filter(|value| *value >= 1.0)
    };
    let limit = positive("limit")
        .map(|limit| ServerLimit::Tracks(limit as u32))
        .or_else(|| {
            positive("limitPercent").map(|percent| ServerLimit::Percent(percent.min(100.0) as u8))
        });
    let server = object
        .iter()
        .filter(|(key, _)| !READ_KEYS.contains(&key.as_str()))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect::<Map<_, _>>();
    Ok(ServerSmartRules {
        root,
        sort,
        limit,
        server: Value::Object(server).to_string(),
    })
}

fn number_value(value: f64) -> Value {
    if value.fract() == 0.0 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

fn rule_expression(rule: &ServerRule) -> Result<Value, SourceError> {
    let value = match &rule.value {
        V::None => {
            return Ok(json!({rule.operator.as_str(): {rule.field.as_str(): true}}));
        }
        V::Choice(playlist) => {
            return Ok(json!({rule.operator.as_str(): {"id": playlist}}));
        }
        V::Text(text) => json!(text.trim()),
        V::Number(value) => number_value(*value),
        V::NumberRange { min, max } => {
            json!([number_value(min.min(*max)), number_value(min.max(*max))])
        }
        V::Date(date) => json!(date.trim()),
        V::DateRange { start, end } => json!([start.trim(), end.trim()]),
        V::Bool(value) => json!(value),
        V::Period { .. } => {
            return Err(SourceError::InvalidRequest(
                "Navidrome cannot hold this rule",
            ));
        }
    };
    Ok(json!({rule.operator.as_str(): {rule.field.as_str(): value}}))
}

fn group_expression(group: &ServerRuleGroup) -> Result<Vec<Value>, SourceError> {
    group
        .members
        .iter()
        .map(|member| match member {
            ServerRuleNode::Rule(rule) => rule_expression(rule),
            ServerRuleNode::Group(group) => Ok(json!({
                if group.any { "any" } else { "all" }: group_expression(group)?
            })),
        })
        .collect()
}

/// Navidrome's criteria for `rules`.
pub(crate) fn write(rules: &ServerSmartRules) -> Result<Value, SourceError> {
    let members = group_expression(&rules.root)?;
    if members.is_empty() {
        return Err(SourceError::InvalidRequest(
            "A Navidrome smart playlist needs at least one rule",
        ));
    }
    let mut criteria = match serde_json::from_str(&rules.server) {
        Ok(Value::Object(server)) => server,
        _ => Map::new(),
    };
    criteria.insert(
        if rules.root.any { "any" } else { "all" }.into(),
        Value::Array(members),
    );
    if !rules.sort.is_empty() {
        let sort = rules
            .sort
            .iter()
            .map(|sort| {
                let sign = if sort.descending && sort.field != "random" {
                    "-"
                } else {
                    ""
                };
                format!("{sign}{}", sort.field)
            })
            .collect::<Vec<_>>()
            .join(",");
        criteria.insert("sort".into(), json!(sort));
    }
    match rules.limit {
        Some(ServerLimit::Tracks(limit)) => {
            criteria.insert("limit".into(), json!(limit));
        }
        Some(ServerLimit::Percent(percent)) => {
            criteria.insert("limitPercent".into(), json!(percent.clamp(1, 100)));
        }
        None => {}
    }
    Ok(Value::Object(criteria))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn criteria_round_trip_with_nested_groups_tags_and_settings() {
        let criteria = json!({
            "all": [
                {"contains": {"title": "love"}},
                {"inTheRange": {"rating": [3, 5]}},
                {"any": [
                    {"is": {"loved": true}},
                    {"inPlaylist": {"id": "p1"}},
                    {"all": [{"gt": {"year": 2000}}, {"startsWith": {"albumtype": "live"}}]}
                ]},
                {"isMissing": {"genre": true}},
                {"is": {"myowntag": "x"}}
            ],
            "sort": "-playcount,album",
            "limitPercent": 10,
            "refreshDelay": "1h"
        });
        let rules = read(&criteria).unwrap();
        assert_eq!(rules.sort.len(), 2);
        assert!(catalog(&rules, Vec::new()).field("myowntag").is_some());
        let written = write(&rules).unwrap();
        assert_eq!(written["all"], criteria["all"]);
        assert_eq!(written["sort"], "-playcount,album");
        assert_eq!(written["limitPercent"], 10);
        assert_eq!(written["refreshDelay"], "1h");
    }

    #[test]
    fn a_legacy_order_turns_each_sort() {
        let rules =
            read(&json!({"any": [{"is": {"title": "a"}}], "sort": "album,-year", "order": "desc"}))
                .unwrap();
        let written = write(&rules).unwrap();
        assert_eq!(written["sort"], "-album,year");
        assert!(written.get("order").is_none());
    }
}
