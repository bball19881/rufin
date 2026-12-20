//! The address a server's requests use, chosen again when the network changes or a request
//! finds no server there.

use parking_lot::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// How long a local address may take to answer before the next one is used.
pub(crate) const LOCAL_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// The address requests use now.
pub(crate) struct Chosen<T> {
    /// The address, and the probe that chose it.
    current: RwLock<(T, u64)>,
    probes: AtomicU64,
    /// Set once an address was chosen in this run. Requests wait for that first choice.
    settled: tokio::sync::OnceCell<()>,
}

impl<T: Clone + PartialEq> Chosen<T> {
    /// `first`, which requests use at once.
    pub(crate) fn new(first: T) -> Self {
        Self::with(first, tokio::sync::OnceCell::new_with(Some(())))
    }

    /// `first`, which requests use only once the first choice in this run kept it: it may be
    /// another network's.
    pub(crate) fn unsettled(first: T) -> Self {
        Self::with(first, tokio::sync::OnceCell::new())
    }

    fn with(first: T, settled: tokio::sync::OnceCell<()>) -> Self {
        Self {
            current: RwLock::new((first, 0)),
            probes: AtomicU64::new(0),
            settled,
        }
    }

    /// The address now, without waiting for a first choice.
    pub(crate) fn current(&self) -> T {
        self.current.read().0.clone()
    }

    /// The address requests use, once an address was chosen in this run; `find` makes that
    /// first choice when none was made yet.
    pub(crate) async fn settled(&self, find: impl AsyncFnOnce() -> Option<T>) -> T {
        self.settled
            .get_or_init(async || {
                self.choose_now(find).await;
            })
            .await;
        self.current()
    }

    /// Uses the address `find` returns, and keeps the current one when it returns none. A
    /// later choice wins over one still probing. The first choice of a run is the one requests
    /// wait for. Returns whether the address changed.
    pub(crate) async fn choose(&self, find: impl AsyncFnOnce() -> Option<T>) -> bool {
        if self.settled.initialized() {
            return self.choose_now(find).await;
        }
        let mut moved = false;
        self.settled
            .get_or_init(async || moved = self.choose_now(find).await)
            .await;
        moved
    }

    async fn choose_now(&self, find: impl AsyncFnOnce() -> Option<T>) -> bool {
        let probe = 1 + self.probes.fetch_add(1, Ordering::SeqCst);
        // Boxed: requests wait for the first choice, and its probe is a request of its own,
        // which would otherwise nest in every request's future.
        let Some(found) = Box::pin(find()).await else {
            return false;
        };
        let mut current = self.current.write();
        if current.1 >= probe {
            return false;
        }
        let moved = current.0 != found;
        *current = (found, probe);
        moved
    }
}

/// A server's public address and the local one its requests use while this server answers
/// there. With a local address, requests wait for the first choice of a run.
pub(crate) struct ServerAddress<T> {
    public: T,
    local: Option<T>,
    chosen: Chosen<T>,
}

impl<T: Clone + PartialEq> ServerAddress<T> {
    pub(crate) fn new(public: T, local: Option<T>) -> Self {
        Self {
            chosen: if local.is_some() {
                Chosen::unsettled(public.clone())
            } else {
                Chosen::new(public.clone())
            },
            public,
            local,
        }
    }

    /// The address requests use, once an address was chosen in this run; `reachable` makes
    /// that first choice as [`Self::select`] does.
    pub(crate) async fn current(&self, reachable: impl AsyncFnOnce(&T) -> bool) -> T {
        self.chosen
            .settled(async || Some(self.reached(reachable).await))
            .await
    }

    /// Whether requests use the local address now.
    pub(crate) fn on_local(&self) -> bool {
        (self.local.as_ref()).is_some_and(|local| *local == self.chosen.current())
    }

    /// Uses the local address while `reachable` finds this server there, and the public one
    /// otherwise. Returns whether the address changed.
    pub(crate) async fn select(&self, reachable: impl AsyncFnOnce(&T) -> bool) -> bool {
        if self.local.is_none() {
            return false;
        }
        self.chosen
            .choose(async || Some(self.reached(reachable).await))
            .await
    }

    async fn reached(&self, reachable: impl AsyncFnOnce(&T) -> bool) -> T {
        match &self.local {
            Some(local) if reachable(local).await => local.clone(),
            _ => self.public.clone(),
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for ServerAddress<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerAddress")
            .field("public", &self.public)
            .field("local", &self.local)
            .finish_non_exhaustive()
    }
}

/// The saved local address, trimmed, or None when it is empty.
pub(crate) fn optional_local(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|address| !address.is_empty())
}
