//! What plugins find for a search. Search shows the library's results at once; each plugin's
//! join them when it answers, so a slow service never holds up the library's.

use std::collections::VecDeque;
use std::sync::Arc;

use plugins::Place;
use serde::Deserialize;
use serde_json::Value;

use super::{Plugin, PluginOwner};
use crate::menu::PluginAction;
use crate::source::feed::Notice;

/// How many queries' results are kept: the ones the open Search pages and their rereads ask
/// for again. A client asks once typing settled, so each is a query a person meant.
const KEPT: usize = 16;

/// A result a plugin found, as Search's Plugins section shows it.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginFound {
    /// The plugin's name.
    pub from: String,
    pub title: String,
    pub subtitle: String,
    /// Its picture, as the artwork of a row is asked for.
    pub artwork_binding: Option<Vec<u8>>,
    pub duration_millis: Option<u64>,
    /// What it offers: the first runs when the row is chosen, [`PluginOwner::run_found`] runs
    /// one.
    pub actions: Vec<PluginAction>,
    /// The row as the plugin answered it, as JSON: what its actions are called with.
    pub row: String,
}

/// A row as a script answers it. What else it holds is the plugin's own, and comes back to
/// its actions.
#[derive(Deserialize)]
struct Answered {
    title: String,
    #[serde(default)]
    subtitle: String,
    #[serde(default)]
    picture: Option<String>,
    #[serde(default)]
    duration: Option<f64>,
    #[serde(default)]
    actions: Vec<AnsweredAction>,
}

/// An action of a row: `call` names the function of the script it runs.
#[derive(Deserialize)]
struct AnsweredAction {
    title: String,
    call: String,
}

/// What plugins found for the queries last asked for, oldest first: each query's results by
/// plugin, in the order they are listed.
#[derive(Default)]
pub(super) struct Found(VecDeque<(String, Vec<(String, Vec<PluginFound>)>)>);

impl Found {
    /// Forgets everything, as when the plugins that search changed.
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }
}

impl Plugin {
    async fn search(self: &Arc<Self>, query: &str) -> Vec<PluginFound> {
        let Ok(rows) = self
            .call::<_, Vec<Value>>(Place::Search.function(), query)
            .await
        else {
            // Why is in the log, where `call` writes it.
            return Vec::new();
        };
        rows.into_iter()
            .filter_map(|row| {
                let answered = Answered::deserialize(&row).ok()?;
                Some(PluginFound {
                    from: self.manifest.name.clone(),
                    title: answered.title,
                    subtitle: answered.subtitle,
                    artwork_binding: answered
                        .picture
                        .as_deref()
                        .and_then(|picture| library::station_artwork(None, None, Some(picture))),
                    duration_millis: answered
                        .duration
                        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
                        .map(|seconds| (seconds * 1000.0) as u64),
                    actions: answered
                        .actions
                        .into_iter()
                        .map(|action| PluginAction {
                            plugin: self.id().to_owned(),
                            function: action.call,
                            title: action.title,
                        })
                        .collect(),
                    row: row.to_string(),
                })
            })
            .collect()
    }
}

impl PluginOwner {
    /// What plugins found for `query` so far. A query not asked for yet is asked of every
    /// plugin that searches; as each answers, Search reads again and finds its results here.
    pub(crate) fn found(self: &Arc<Self>, query: &str) -> Vec<PluginFound> {
        let mut found = self.found.lock();
        if let Some((_, results)) = found.0.iter().find(|(asked, _)| asked == query) {
            return (results.iter())
                .flat_map(|(_, rows)| rows.iter().cloned())
                .collect();
        }
        let searching = self.adding(Place::Search);
        let Some(runtime) = self.runtime.get().filter(|_| !searching.is_empty()) else {
            return Vec::new();
        };
        found.0.push_back((query.to_owned(), Vec::new()));
        if found.0.len() > KEPT {
            found.0.pop_front();
        }
        let (owner, query) = (Arc::downgrade(self), query.to_owned());
        runtime.spawn(async move {
            let mut answers = searching
                .into_iter()
                .map(|plugin| {
                    let query = query.clone();
                    async move { (plugin.id().to_owned(), plugin.search(&query).await) }
                })
                .collect::<futures_util::stream::FuturesUnordered<_>>();
            while let Some((plugin, rows)) = futures_util::StreamExt::next(&mut answers).await {
                let Some(owner) = owner.upgrade() else {
                    return;
                };
                if rows.is_empty() {
                    continue;
                }
                {
                    let mut found = owner.found.lock();
                    let Some((_, results)) = found.0.iter_mut().find(|(asked, _)| *asked == query)
                    else {
                        return;
                    };
                    results.push((plugin, rows));
                    results.sort_by(|a, b| a.0.cmp(&b.0));
                }
                if let Some(library) = owner.library.get().and_then(|it| it.upgrade()) {
                    library.notice(Notice::Found);
                }
            }
        });
        Vec::new()
    }

    /// Runs an action of a result a plugin found, on the row as the plugin answered it. What
    /// it answers is for the client it was chosen on.
    pub async fn run_found(
        &self,
        plugin: &str,
        function: &str,
        row: &str,
    ) -> Result<super::PluginAnswer, String> {
        let plugin = self.plugin(plugin)?;
        if !plugin.on() || !plugin.manifest.adds.contains(&Place::Search) {
            return Err(localization::tr("This plugin has no such action"));
        }
        let row: Value = serde_json::from_str(row).map_err(crate::string_error)?;
        Ok(super::PluginAnswer::of(plugin.call(function, &row).await?))
    }
}
