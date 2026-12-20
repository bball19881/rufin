//! What a plugin shows of work that takes a while, and what it says outside an action: its
//! jobs, on the job field of its page, and its notices, which every client shows.

use std::sync::Arc;

use plugins::Calls;
use serde_json::{Value, json};

use super::{Plugin, PluginOwner};

/// A job of a plugin as its page shows it.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct PluginJob {
    pub id: u64,
    pub title: String,
    /// What it does now.
    pub detail: String,
    /// How far it is, from zero to one; none while that is not known.
    pub fraction: Option<f64>,
    /// The person asked it to stop, and it has not ended yet.
    pub stopping: bool,
}

/// What plugins say outside an action, each as the line a client's toast shows: the plugin's
/// name, then its words.
#[cfg_attr(feature = "bindings", derive(uniffi::Object))]
pub struct PluginNotices(tokio::sync::Mutex<tokio::sync::broadcast::Receiver<String>>);

#[cfg_attr(feature = "bindings", uniffi::export)]
impl PluginNotices {
    /// The next notice; None when Rufin closes. One that was missed is passed over.
    pub async fn next(&self) -> Option<String> {
        use tokio::sync::broadcast::error::RecvError;
        let mut notices = self.0.lock().await;
        loop {
            match notices.recv().await {
                Ok(notice) => return Some(notice),
                Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return None,
            }
        }
    }
}

impl Plugin {
    pub(super) fn jobs(&self) -> Vec<PluginJob> {
        self.jobs.lock().clone()
    }

    /// Ends the jobs that were started from `first` on and never finished.
    pub(super) fn end_jobs(&self, first: u64) {
        if self.jobs.lock().iter().any(|job| job.id >= first) {
            self.with_jobs(|jobs| jobs.retain(|job| job.id < first));
        }
    }

    /// Changes how far its jobs are. The page is drawn again for it at most a few times a
    /// second, however often the script says so.
    fn with_progress(&self, change: impl FnOnce(&mut Vec<PluginJob>)) {
        const SHOWN_EVERY: std::time::Duration = std::time::Duration::from_millis(250);
        change(&mut self.jobs.lock());
        let mut shown = self.progress_shown.lock();
        if shown.is_none_or(|shown| shown.elapsed() >= SHOWN_EVERY) {
            *shown = Some(std::time::Instant::now());
            self.revision.send_modify(|revision| *revision += 1);
        }
    }

    /// Changes its jobs and has its page drawn again.
    fn with_jobs<T>(&self, change: impl FnOnce(&mut Vec<PluginJob>) -> T) -> T {
        let changed = change(&mut self.jobs.lock());
        self.revision.send_modify(|revision| *revision += 1);
        changed
    }
}

impl PluginOwner {
    /// Asks a job of a plugin to stop. The script learns of it the next time it asks, and
    /// ends the job itself.
    pub fn cancel_job(&self, plugin: &str, job: u64) -> Result<(), String> {
        self.plugin(plugin)?.with_jobs(|jobs| {
            if let Some(job) = jobs.iter_mut().find(|running| running.id == job) {
                job.stopping = true;
            }
        });
        Ok(())
    }

    /// What plugins say outside an action, from now on.
    pub fn notices(&self) -> PluginNotices {
        PluginNotices(tokio::sync::Mutex::new(self.notices.subscribe()))
    }
}

/// `rufin.jobs.start({ title, detail })`, which answers the job's id; `update({ id, fraction,
/// detail })`; `stopped(id)`, whether the person asked it to stop; `finish(id)`. And
/// `rufin.notice(text)`, written `rufin.notice.show(text)`.
pub(super) fn add(calls: &mut Calls, plugin: &Arc<Plugin>) {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let weak = Arc::downgrade(plugin);
    calls.add("jobs", "start", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let id = plugin
                .next_job
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            plugin.with_jobs(|jobs| {
                jobs.push(PluginJob {
                    id,
                    title: text(&argument["title"]),
                    detail: text(&argument["detail"]),
                    fraction: argument["fraction"].as_f64(),
                    stopping: false,
                });
            });
            Ok(json!(id))
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add("jobs", "update", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let id = argument["id"].as_u64().ok_or("a job is named by its id")?;
            plugin.with_progress(|jobs| {
                if let Some(job) = jobs.iter_mut().find(|running| running.id == id) {
                    if let Some(detail) = argument["detail"].as_str() {
                        job.detail = detail.to_owned();
                    }
                    if let Some(title) = argument["title"].as_str() {
                        job.title = title.to_owned();
                    }
                    if argument.get("fraction").is_some() {
                        job.fraction = (argument["fraction"].as_f64())
                            .map(|fraction| fraction.clamp(0.0, 1.0));
                    }
                }
            });
            Ok(Value::Null)
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add("jobs", "stopped", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let id = argument.as_u64().ok_or("a job is named by its id")?;
            let stopping =
                (plugin.jobs.lock().iter()).any(|running| running.id == id && running.stopping);
            Ok(json!(stopping))
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add("jobs", "finish", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let id = argument.as_u64().ok_or("a job is named by its id")?;
            plugin.with_jobs(|jobs| jobs.retain(|running| running.id != id));
            Ok(Value::Null)
        }
    });
    let weak = Arc::downgrade(plugin);
    calls.add("notice", "show", move |argument| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            let text = argument.as_str().ok_or("it takes words")?.to_owned();
            // Nobody listening is nobody to tell.
            let _ = plugin
                .notices
                .send(format!("{}: {text}", plugin.manifest.name));
            Ok(Value::Null)
        }
    });
    // The page asks again for what the script answers on it: a choice's list, a label.
    let weak = Arc::downgrade(plugin);
    calls.add("settings", "refresh", move |_| {
        let plugin = weak.upgrade();
        async move {
            let plugin = plugin.ok_or("The plugin is gone")?;
            plugin.fetched.lock().clear();
            plugin.revision.send_modify(|revision| *revision += 1);
            Ok(Value::Null)
        }
    });
}
