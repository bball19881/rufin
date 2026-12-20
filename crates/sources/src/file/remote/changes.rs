use std::time::Duration;

use smb_fscc::NotifyAction;

use super::FileSource;

/// How often a followed drive is walked whole all the same.
const FOLLOWED_RESCAN: Duration = Duration::from_secs(24 * 60 * 60);
/// How soon a drive's feed is asked again after it answered.
const DRIVE_ASKED: Duration = Duration::from_secs(30);
/// How long a feed that failed waits before it is followed again.
const DRIVE_RETRY: Duration = Duration::from_secs(60);
use crate::file::remote::input::FileInput;

/// What changed on a file source. A drive's change carries the cursor its listing reaches once
/// the change is applied, which is kept then.
pub(crate) enum FileChange {
    FullRefresh {
        cursor: Option<String>,
    },
    Paths {
        paths: Vec<String>,
        renames: Vec<(String, String)>,
        cursor: Option<String>,
    },
}

impl FileChange {
    pub(crate) fn cursor(&self) -> Option<&str> {
        match self {
            Self::FullRefresh { cursor } | Self::Paths { cursor, .. } => cursor.as_deref(),
        }
    }

    pub(crate) fn merge(self, incoming: Self) -> Self {
        let cursor = incoming.cursor().or(self.cursor()).map(str::to_owned);
        match (self, incoming) {
            (
                Self::Paths {
                    mut paths,
                    mut renames,
                    ..
                },
                Self::Paths {
                    paths: incoming,
                    renames: next,
                    ..
                },
            ) => {
                renames.extend(next);
                for path in incoming {
                    if !paths.contains(&path) {
                        paths.push(path);
                    }
                    if paths.len() > crate::source::LIVE_CHANGE_LIMIT {
                        return Self::FullRefresh { cursor };
                    }
                }
                Self::Paths {
                    paths,
                    renames,
                    cursor,
                }
            }
            _ => Self::FullRefresh { cursor },
        }
    }
}

impl FileSource {
    pub(crate) fn has_notifications(&self) -> bool {
        matches!(self.kind.as_str(), "smb" | "plugin")
    }

    /// Whether the source is walked whole now. A drive that says what changed and was followed
    /// (`cursor`, where to) is followed on from there instead, and walked whole once a day.
    pub(crate) fn rescan_due(&self, cursor: Option<&str>) -> bool {
        let followed = cursor.is_some() && self.drive().is_some_and(|drive| drive.follows());
        if followed {
            self.walked.older_than(FOLLOWED_RESCAN)
        } else {
            self.walked.due()
        }
    }

    /// Follows a drive's own feed of what changed, from `kept`, where it was followed to before.
    /// Without one, the drive is walked whole once and followed from there.
    async fn follow_drive(
        &self,
        mut kept: Option<String>,
        changed: &mut impl FnMut(FileChange) -> bool,
    ) {
        loop {
            let Some(drive) = self.drive().filter(|drive| drive.follows()) else {
                return;
            };
            let mut cursor = match kept.take() {
                Some(cursor) => cursor,
                None => match drive.position().await {
                    Ok(cursor) => {
                        let cursor = Some(cursor);
                        if !changed(FileChange::FullRefresh {
                            cursor: cursor.clone(),
                        }) {
                            return;
                        }
                        cursor.unwrap_or_default()
                    }
                    Err(error) => {
                        tracing::debug!(%error, "a drive's changes could not be followed");
                        tokio::time::sleep(DRIVE_RETRY).await;
                        continue;
                    }
                },
            };
            loop {
                let began = std::time::Instant::now();
                match drive.changes(&cursor).await {
                    Ok(found) => {
                        let reached = Some(found.cursor.clone());
                        let change = if found.reset {
                            Some(FileChange::FullRefresh { cursor: reached })
                        } else {
                            (!found.paths.is_empty()).then(|| FileChange::Paths {
                                paths: found.paths,
                                renames: Vec::new(),
                                cursor: reached,
                            })
                        };
                        if change.is_some_and(|change| !changed(change)) {
                            return;
                        }
                        cursor = found.cursor;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "a drive's changes stopped");
                        tokio::time::sleep(DRIVE_RETRY).await;
                        kept = Some(cursor);
                        break;
                    }
                }
                // A drive that answers at once is asked again after a while.
                if let Some(rest) = DRIVE_ASKED.checked_sub(began.elapsed()) {
                    tokio::time::sleep(rest).await;
                }
            }
        }
    }

    /// Follows what changes on the source: an SMB share's notifications, or a drive's feed
    /// from `kept`, where it was followed to.
    pub(crate) async fn watch(
        &self,
        kept: Option<String>,
        mut changed: impl FnMut(FileChange) -> bool,
    ) {
        if self.kind == "plugin" {
            return self.follow_drive(kept, &mut changed).await;
        }
        let Ok((settings, _)) = self.network() else {
            return;
        };
        loop {
            let mut connected = None;
            for address in std::iter::once(&settings.url).chain(&settings.alternate_urls) {
                match self.connect_input(address).await {
                    Ok(FileInput::Smb(client)) => {
                        connected = Some(client);
                        break;
                    }
                    Ok(_) => return,
                    Err(error) => tracing::debug!(%error, "could not connect SMB notifications"),
                }
            }
            if let Some(client) = connected {
                if !changed(FileChange::FullRefresh { cursor: None }) {
                    return;
                }
                let mut old_name = None;
                let result = client
                    .watch(|entry| {
                        let path = entry.file_name.to_string().replace('\\', "/");
                        if super::metadata::is_write_temporary(&path) {
                            return true;
                        }
                        match entry.action {
                            NotifyAction::RenamedOldName => {
                                old_name = Some(path);
                                true
                            }
                            NotifyAction::RenamedNewName => {
                                let renames = old_name
                                    .take()
                                    .map(|old| (old, path.clone()))
                                    .into_iter()
                                    .collect::<Vec<_>>();
                                let mut paths = vec![path];
                                paths.extend(renames.iter().map(|(old, _)| old.clone()));
                                changed(FileChange::Paths {
                                    paths,
                                    renames,
                                    cursor: None,
                                })
                            }
                            _ => {
                                let mut paths = vec![path];
                                if let Some(old) = old_name.take() {
                                    paths.push(old);
                                }
                                changed(FileChange::Paths {
                                    paths,
                                    renames: Vec::new(),
                                    cursor: None,
                                })
                            }
                        }
                    })
                    .await;
                // A server without notifications is walked by the hourly check alone.
                match result {
                    Ok(_) => return,
                    Err(error) => tracing::warn!(%error, "SMB notification connection lost"),
                }
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    }
}
