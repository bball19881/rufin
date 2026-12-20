use std::{future::Future, sync::Arc};

use rufin_core::plugins::{
    PluginNotices, PluginOwner, PluginScrobblerRow, PluginSignIn, PluginSubmission, PluginValue,
    PluginsPage, ProviderRow,
};
use rufin_core::runtime::ProductHandles;

use crate::host::{AndroidError, error};

/// Rufin's plugins, for the Plugins pages and the pages that list what plugins add.
#[derive(uniffi::Object)]
pub struct AndroidPlugins {
    plugins: Arc<PluginOwner>,
    runtime: tokio::runtime::Handle,
}

impl AndroidPlugins {
    pub(crate) fn new(products: &ProductHandles) -> Self {
        Self {
            plugins: products.plugins.clone(),
            runtime: products.runtime.clone(),
        }
    }

    /// Runs a plugin operation on Rufin's runtime: its requests and timers need one, and
    /// Kotlin's coroutines poll outside it.
    async fn run<T: Send + 'static>(
        &self,
        operation: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<T, AndroidError> {
        self.runtime
            .spawn(operation)
            .await
            .map_err(error)?
            .map_err(error)
    }
}

#[uniffi::export]
impl AndroidPlugins {
    /// What the Plugins page shows.
    pub fn page(&self) -> PluginsPage {
        self.plugins.page()
    }

    /// Which state of the Plugins page this is: the number rises with every change.
    pub fn revision(&self) -> u64 {
        *self.plugins.changes().borrow()
    }

    /// Returns the page's revision once it is another than `seen`: what was read at `seen` is
    /// stale then. Any number of pages may wait at once, and none misses a change.
    pub async fn changed(&self, seen: u64) -> Result<u64, AndroidError> {
        let mut changes = self.plugins.changes();
        loop {
            let now = *changes.borrow_and_update();
            if now != seen {
                return Ok(now);
            }
            changes.changed().await.map_err(error)?;
        }
    }

    pub fn set_on(&self, id: String, on: bool) -> Result<(), AndroidError> {
        self.plugins.set_on(&id, on).map_err(error)
    }

    pub fn restart(&self, id: String) -> Result<(), AndroidError> {
        self.plugins.restart(&id).map_err(error)
    }

    pub fn set_allowed(&self, allowed: bool) -> Result<(), AndroidError> {
        self.plugins.set_allowed(allowed).map_err(error)
    }

    pub fn set_update_automatically(&self, on: bool) -> Result<(), AndroidError> {
        self.plugins.set_update_automatically(on).map_err(error)
    }

    pub fn set_source_on(&self, source: String, on: bool) -> Result<(), AndroidError> {
        self.plugins.set_source_on(&source, on).map_err(error)
    }

    pub async fn add_source(&self, address: String) -> Result<(), AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.add_source(&address).await })
            .await
    }

    pub fn remove_source(&self, address: String) -> Result<(), AndroidError> {
        self.plugins.remove_source(&address).map_err(error)
    }

    /// Reads the sources that are on, and updates what is kept current automatically.
    pub async fn refresh(&self) -> Result<(), AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.refresh().await }).await
    }

    pub async fn install(&self, source: String, id: String) -> Result<(), AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.install(&source, &id).await })
            .await
    }

    pub async fn update(&self, id: String) -> Result<(), AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.update(&id).await }).await
    }

    pub async fn remove(&self, id: String) -> Result<(), AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.remove(&id).await }).await
    }

    /// Sets a field of a plugin's settings.
    pub fn set_value(
        &self,
        id: String,
        key: String,
        value: PluginValue,
    ) -> Result<(), AndroidError> {
        self.plugins.set_value(&id, &key, value).map_err(error)
    }

    /// Presses a button of a plugin's settings. What it answers is done on this device.
    pub async fn press(
        &self,
        id: String,
        key: String,
    ) -> Result<rufin_core::plugins::PluginAnswer, AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.press(&id, &key).await })
            .await
    }

    /// Asks a job of a plugin to stop: it ends once its script learns of it.
    pub fn cancel_job(&self, id: String, job: u64) -> Result<(), AndroidError> {
        self.plugins.cancel_job(&id, job).map_err(error)
    }

    /// What Submit shows for a plugin from a folder source.
    pub fn submission(&self, id: String) -> Result<PluginSubmission, AndroidError> {
        self.plugins.submission(&id).map_err(error)
    }

    /// Starts a plugin's sign-in. The page follows it with the session's `next`, and ends it
    /// with its `cancel`.
    pub fn sign_in(&self, id: String) -> Result<Arc<PluginSignIn>, AndroidError> {
        self.plugins.sign_in(&id).map_err(error)
    }

    /// Signs a plugin out.
    pub async fn sign_out(&self, id: String) -> Result<(), AndroidError> {
        let plugins = self.plugins.clone();
        self.run(async move { plugins.sign_out(&id).await }).await
    }

    /// What plugins say outside an action, from now on, each as the line the app's toast shows.
    pub fn notices(&self) -> Arc<PluginNotices> {
        Arc::new(self.plugins.notices())
    }

    /// The lyrics providers there are: Rufin's own, then the ones plugins that are on add.
    pub fn lyrics_provider_rows(&self) -> Vec<ProviderRow> {
        self.plugins.lyrics_provider_rows()
    }

    /// The cover providers there are: Rufin's own, then the ones plugins that are on add.
    pub fn cover_provider_rows(&self) -> Vec<ProviderRow> {
        self.plugins.cover_provider_rows()
    }

    /// The artist image providers there are: Rufin's own, then the ones plugins that are on add.
    pub fn artist_image_provider_rows(&self) -> Vec<ProviderRow> {
        self.plugins.artist_image_provider_rows()
    }

    /// The scrobblers plugins add, as Integrations lists them under Scrobbling.
    pub fn scrobbler_rows(&self) -> Vec<PluginScrobblerRow> {
        self.plugins.scrobbler_rows()
    }

    /// The drives plugins that are on add, which hold file connections.
    pub fn drive_rows(&self) -> Vec<ProviderRow> {
        self.plugins.drive_rows()
    }

    /// The drives and music services plugins that are on add, which Add Source offers after
    /// Rufin's own kinds.
    pub fn source_rows(&self) -> Vec<ProviderRow> {
        self.plugins.source_rows()
    }
}
