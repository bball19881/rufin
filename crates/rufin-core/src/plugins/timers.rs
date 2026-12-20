//! What plugins run on Rufin's clock: the timers their manifests declare, and the daily read
//! of the plugin sources.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Weak};

use futures_util::future::BoxFuture;
use plugins::TimerWhen;
use serde_json::json;
use tracing::info;

use super::{CHECK_EVERY, FIRST_CHECK, Plugin, PluginOwner, calls::Storage};
use crate::schedule::{Scheduled, When, now};

/// One timer of a plugin. When it last ran is kept on this device, beside what the plugin
/// stores, so that a run missed while Rufin was closed is owed when it starts.
struct PluginTimer {
    plugin: Arc<Plugin>,
    function: String,
    when: When,
    ran: Arc<Storage>,
}

impl Scheduled for PluginTimer {
    fn schedule(&self) -> Option<(When, Option<i64>)> {
        (self.plugin.on()).then(|| (self.when, self.ran.get(&self.function).as_i64()))
    }

    fn run(self: Arc<Self>, due: i64) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            // Kept first: a timer whose script fails runs again when it is next due, not at
            // every look.
            let _ = self.ran.set(&self.function, json!(due));
            // Why it failed is in the log, where `call` writes it.
            let _ = (self.plugin)
                .call::<_, serde_json::Value>(&self.function, &json!({ "due": due }))
                .await;
        })
    }
}

/// The plugin sources, read once a day while plugins are allowed and kept current, first a
/// moment after Rufin starts.
struct SourceRead {
    owner: Weak<PluginOwner>,
    read: AtomicI64,
}

impl Scheduled for SourceRead {
    fn schedule(&self) -> Option<(When, Option<i64>)> {
        let stored = self.owner.upgrade()?.settings.load();
        let reads = stored.plugins.allowed
            && stored.plugins.update_automatically
            && !stored.ui.no_third_parties();
        reads.then(|| {
            (
                When::Every(CHECK_EVERY),
                Some(self.read.load(Ordering::Relaxed)),
            )
        })
    }

    fn run(self: Arc<Self>, due: i64) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            self.read.store(due, Ordering::Relaxed);
            let Some(owner) = self.owner.upgrade() else {
                return;
            };
            if let Err(error) = owner.refresh().await {
                info!(%error, "the plugin sources were not read");
            }
        })
    }
}

impl PluginOwner {
    /// Puts what plugins run on Rufin's clock: the daily read of their sources, and their
    /// timers, which follow the plugins there are from then on.
    pub(crate) fn schedule(self: &Arc<Self>, scheduler: &Arc<crate::schedule::Scheduler>) {
        let first = now() - CHECK_EVERY.as_secs() as i64 + FIRST_CHECK.as_secs() as i64;
        scheduler.add(Arc::new(SourceRead {
            owner: Arc::downgrade(self),
            read: AtomicI64::new(first),
        }));
        let _ = self.scheduler.set(Arc::clone(scheduler));
        self.set_timers();
    }

    /// Makes the clock's plugin timers those of the plugins there are now.
    pub(super) fn set_timers(&self) {
        let Some(scheduler) = self.scheduler.get() else {
            return;
        };
        let timers: Vec<Arc<dyn Scheduled>> = (self.plugins.read().iter())
            .flat_map(|plugin| {
                let ran = Storage::new(self.kept.join(format!("{}.timers.json", plugin.id())));
                plugin.manifest.timers.iter().map(move |timer| {
                    Arc::new(PluginTimer {
                        plugin: Arc::clone(plugin),
                        function: timer.function.clone(),
                        when: match timer.when {
                            TimerWhen::Every(seconds) => {
                                When::Every(std::time::Duration::from_secs(seconds))
                            }
                            TimerWhen::Daily { hour, minute } => When::Daily { hour, minute },
                            TimerWhen::Weekly {
                                weekday,
                                hour,
                                minute,
                            } => When::Weekly {
                                weekday,
                                hour,
                                minute,
                            },
                        },
                        ran: Arc::clone(&ran),
                    }) as Arc<dyn Scheduled>
                })
            })
            .collect();
        let mut held = self.timers.lock();
        let gone: Vec<*const ()> = (held.iter())
            .map(|timer| Arc::as_ptr(timer).cast::<()>())
            .collect();
        scheduler.replace(
            |entry| !gone.contains(&Arc::as_ptr(entry).cast::<()>()),
            timers.clone(),
        );
        *held = timers;
    }
}
