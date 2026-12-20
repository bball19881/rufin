//! Plugins: the ones Rufin has, the sources they come from, and what those offer.

use super::*;
use rufin_core::plugins::{
    PluginAnswer, PluginField, PluginFieldKind, PluginOfferRow, PluginRow, PluginSignInStep,
    PluginSourceRow, PluginTag,
};

pub(super) fn routes() -> Router<ProductHandles> {
    Router::new()
        .route("/api/plugins", get(page).post(change))
        .route("/api/plugins/sign-in", get(sign_in_step))
        .route("/api/plugins/submission", get(submission))
}

/// A field as the page draws it: `kind` says which of the other keys it has.
fn field_json(field: PluginField) -> Value {
    let mut drawn = match field.kind {
        PluginFieldKind::Toggle { on } => json!({"kind":"toggle","value":on}),
        PluginFieldKind::Choice {
            choices,
            chosen,
            segments,
        } => json!({
            "kind":"choice","value":chosen,"segments":segments,
            "choices":choices.into_iter().map(|choice| json!({"value":choice.value,"label":choice.label})).collect::<Vec<_>>(),
        }),
        PluginFieldKind::Text {
            text,
            placeholder,
            lines,
        } => json!({"kind":"text","value":text,"placeholder":placeholder,"lines":lines}),
        PluginFieldKind::Secret { set } => json!({"kind":"secret","set":set}),
        PluginFieldKind::Number {
            value,
            min,
            max,
            step,
            slider,
        } => json!({"kind":"number","value":value,"min":min,"max":max,"step":step,"slider":slider}),
        PluginFieldKind::Several { choices, chosen } => json!({
            "kind":"several","value":chosen,
            "choices":choices.into_iter().map(|choice| json!({"value":choice.value,"label":choice.label})).collect::<Vec<_>>(),
        }),
        PluginFieldKind::Duration { seconds, min, max } => {
            json!({"kind":"duration","value":seconds,"min":min,"max":max})
        }
        PluginFieldKind::Time { time } => json!({"kind":"time","value":time}),
        PluginFieldKind::File { location, shown } => {
            json!({"kind":"file","value":location,"shown":shown})
        }
        PluginFieldKind::Ordered { entries, switches } => json!({
            "kind":"list","switches":switches,
            "value":entries.into_iter().map(|entry| json!({"value":entry.value,"label":entry.label,"on":entry.on})).collect::<Vec<_>>(),
        }),
        PluginFieldKind::Pairs {
            pairs,
            name_label,
            value_label,
        } => json!({
            "kind":"pairs","name_label":name_label,"value_label":value_label,
            "value":pairs.into_iter().map(|pair| json!({"name":pair.name,"value":pair.value})).collect::<Vec<_>>(),
        }),
        PluginFieldKind::Label { value } => json!({"kind":"label","value":value}),
        PluginFieldKind::Job { jobs } => json!({
            "kind":"job",
            "jobs":jobs.into_iter().map(|job| json!({
                "id":job.id,"title":job.title,"detail":job.detail,
                "fraction":job.fraction,"stopping":job.stopping,
            })).collect::<Vec<_>>(),
        }),
        PluginFieldKind::ServerAddress { address } => {
            json!({"kind":"server-address","value":address})
        }
        PluginFieldKind::Folder { location, shown } => {
            json!({"kind":"folder","value":location,"shown":shown})
        }
        PluginFieldKind::Button => json!({"kind":"button"}),
        PluginFieldKind::Link { url } => json!({"kind":"link","url":url}),
    };
    drawn["key"] = json!(field.key);
    drawn["label"] = json!(field.label);
    drawn["description"] = json!(field.description);
    drawn
}

fn plugin_json(plugin: PluginRow) -> Value {
    let settings = plugin
        .settings
        .into_iter()
        .map(|group| {
            json!({
                "title":group.title,
                "fields":group.fields.into_iter().map(field_json).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    json!({
        "settings":settings,
        "account":plugin.account.map(|account| json!({"signed_in":account.signed_in,"sign_out":account.sign_out})),
        "id":plugin.id,"name":plugin.name,"version":plugin.version,"summary":plugin.summary,
        "description":plugin.description,
        "homepage":plugin.homepage,"repository":plugin.repository,"from":plugin.from,"tag":plugin.tag,
        "tags":plugin.tags.into_iter().map(tag_json).collect::<Vec<_>>(),"notice":plugin.notice,
        "submits":plugin.submits,
        "on":plugin.on,"allowed":plugin.allowed,"here":plugin.here,"stopped":plugin.stopped,
        "update":plugin.update.map(|update| json!({"version":update.version,"asks":update.asks})),
        "adds":plugin.adds,"access":plugin.access,"attention":plugin.attention,
    })
}

/// What Submit shows for a plugin from a folder source: {heading, paragraphs, entry, link}.
async fn submission(
    State(products): State<ProductHandles>,
    Query(parameters): Query<HashMap<String, String>>,
) -> Result<Response<Body>, Error> {
    let id = parameters.get("id").cloned().unwrap_or_default();
    let submission = products
        .plugins
        .submission(&id)
        .map_err(super::bad_request)?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "heading":submission.heading,"paragraphs":submission.paragraphs,
            "entry":submission.entry,"link":submission.link,
        }),
    ))
}

/// The step a plugin's sign-in shows next, once it differs from the one it showed: it waits
/// for that. `step` is working, form (with title, text, fields as a plugin's settings are
/// and errors by field key), browser (url, text), code (code, url, text) or done (error, or
/// null when it signed in). Without a sign-in under way it answers done.
async fn sign_in_step(
    State(products): State<ProductHandles>,
    Query(parameters): Query<HashMap<String, String>>,
) -> Result<Response<Body>, Error> {
    let id = parameters.get("id").cloned().unwrap_or_default();
    let step = match products.plugins.signing_in(&id) {
        Some(session) => session.next().await,
        None => PluginSignInStep::Done { error: None },
    };
    let step = match step {
        PluginSignInStep::Working => json!({"step":"working"}),
        PluginSignInStep::Form {
            title,
            text,
            fields,
            errors,
        } => json!({
            "step":"form","title":title,"text":text,
            "fields":fields.into_iter().map(field_json).collect::<Vec<_>>(),
            "errors":errors.into_iter().map(|error| (error.key, json!(error.text))).collect::<serde_json::Map<_, _>>(),
        }),
        PluginSignInStep::Browser { url, text } => json!({"step":"browser","url":url,"text":text}),
        PluginSignInStep::Code { code, url, text } => {
            json!({"step":"code","code":code,"url":url,"text":text})
        }
        PluginSignInStep::Done { error } => json!({"step":"done","error":error}),
    };
    Ok(json_response(StatusCode::OK, step))
}

fn source_json(source: PluginSourceRow) -> Value {
    json!({
        "id":source.id,"name":source.name,"subtitle":source.subtitle,"on":source.on,
        "added":source.added,"failure":source.failure,
    })
}

fn tag_json(tag: PluginTag) -> Value {
    json!({"id":tag.id,"name":tag.name})
}

fn offer_json(offer: PluginOfferRow) -> Value {
    json!({
        "source":offer.source,"from":offer.from,"tag":offer.tag,
        "tags":offer.tags.into_iter().map(tag_json).collect::<Vec<_>>(),"needs":offer.needs,
        "id":offer.id,"name":offer.name,"version":offer.version,"summary":offer.summary,
        "description":offer.description,"homepage":offer.homepage,"repository":offer.repository,
        "adds":offer.adds,"access":offer.access,
    })
}

fn page_json(products: &ProductHandles) -> Value {
    let page = products.plugins.page();
    let allow = rufin_core::plugins::allow_plugins_text();
    json!({
        "allowed":page.allowed,
        "waiting":page.waiting,
        "allow":{"heading":allow.heading,"paragraphs":allow.paragraphs,"understood":allow.understood},
        "update_automatically":page.update_automatically,
        "sources":page.sources.into_iter().map(source_json).collect::<Vec<_>>(),
        "plugins":page.plugins.into_iter().map(plugin_json).collect::<Vec<_>>(),
        "offered":page.offered.into_iter().map(offer_json).collect::<Vec<_>>(),
        "tags":page.tags.into_iter().map(tag_json).collect::<Vec<_>>(),
    })
}

async fn page(State(products): State<ProductHandles>) -> Result<Response<Body>, Error> {
    Ok(json_response(StatusCode::OK, page_json(&products)))
}

async fn change(
    State(products): State<ProductHandles>,
    request: Request<Body>,
) -> Result<Response<Body>, Error> {
    #[derive(serde::Deserialize)]
    #[serde(tag = "operation", rename_all = "snake_case")]
    enum Change {
        Set {
            id: String,
            on: bool,
        },
        Restart {
            id: String,
        },
        Allow {
            allowed: bool,
        },
        UpdateAutomatically {
            on: bool,
        },
        Source {
            source: String,
            on: bool,
        },
        AddSource {
            address: String,
        },
        RemoveSource {
            source: String,
        },
        Refresh,
        Install {
            source: String,
            id: String,
        },
        Update {
            id: String,
        },
        Remove {
            id: String,
        },
        Value {
            id: String,
            key: String,
            value: Value,
        },
        Press {
            id: String,
            key: String,
        },
        Action {
            plugin: String,
            function: String,
            row: Value,
        },
        Found {
            plugin: String,
            function: String,
            row: String,
        },
        StopJob {
            id: String,
            job: u64,
        },
        SignIn {
            id: String,
        },
        SignInAnswer {
            id: String,
            values: serde_json::Map<String, Value>,
        },
        SignInCancel {
            id: String,
        },
        SignOut {
            id: String,
        },
    }
    let change = body(request).await?;
    let plugins = products.plugins.clone();
    // Reading a source and fetching a plugin need Rufin's runtime.
    let answer = products
        .runtime
        // In the request's language, which a plugin's own words follow.
        .spawn(localization::in_language(
            localization::current_language(),
            async move {
                match change {
                    Change::Value { id, key, value } => {
                        return (plugins.set_json(&id, &key, value))
                            .map(|()| PluginAnswer::default());
                    }
                    Change::Press { id, key } => return plugins.press(&id, &key).await,
                    Change::Action {
                        plugin,
                        function,
                        row,
                    } => return plugins.act(&plugin, &function, row).await,
                    Change::Found {
                        plugin,
                        function,
                        row,
                    } => return plugins.run_found(&plugin, &function, &row).await,
                    _ => {}
                }
                match change {
                    Change::Value { .. }
                    | Change::Press { .. }
                    | Change::Action { .. }
                    | Change::Found { .. } => Ok(()),
                    Change::StopJob { id, job } => plugins.cancel_job(&id, job),
                    Change::SignIn { id } => plugins.sign_in(&id).map(drop),
                    Change::SignInAnswer { id, values } => {
                        if let Some(session) = plugins.signing_in(&id) {
                            session.answer_json(values.into_iter().collect());
                        }
                        Ok(())
                    }
                    Change::SignInCancel { id } => {
                        if let Some(session) = plugins.signing_in(&id) {
                            session.cancel();
                        }
                        Ok(())
                    }
                    Change::SignOut { id } => plugins.sign_out(&id).await,
                    Change::Set { id, on } => plugins.set_on(&id, on),
                    Change::Restart { id } => plugins.restart(&id),
                    Change::Allow { allowed } => plugins.set_allowed(allowed),
                    Change::UpdateAutomatically { on } => plugins.set_update_automatically(on),
                    Change::Source { source, on } => plugins.set_source_on(&source, on),
                    Change::AddSource { address } => plugins.add_source(&address).await,
                    Change::RemoveSource { source } => plugins.remove_source(&source),
                    Change::Refresh => plugins.refresh().await,
                    Change::Install { source, id } => plugins.install(&source, &id).await,
                    Change::Update { id } => plugins.update(&id).await,
                    Change::Remove { id } => plugins.remove(&id).await,
                }
                .map(|()| PluginAnswer::default())
            },
        ))
        .await
        .map_err(|error| bad_request(error.to_string()))?
        .map_err(bad_request)?;
    let mut page = page_json(&products);
    page["notice"] = json!(answer.notice);
    page["open"] = json!(answer.open);
    page["copy"] = json!(answer.copy);
    Ok(json_response(StatusCode::OK, page))
}
