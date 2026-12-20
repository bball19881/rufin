//! One clock for what Rufin does on a schedule: backups, release checks, reading the plugin
//! sources and the timers plugins declare. Each says when it runs and when it last ran; a
//! run that was missed while Rufin was closed is due as soon as it starts.

use std::sync::Arc;
use std::time::Duration;

use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use time::{OffsetDateTime, PrimitiveDateTime, UtcOffset};

/// How often the clock looks at what is due.
const TICK: Duration = Duration::from_secs(60);

/// When something runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum When {
    /// That long after it last ran, and at once when it never did.
    Every(Duration),
    /// Each day at this time of the local clock.
    Daily { hour: u8, minute: u8 },
    /// Each week on this day, Monday being zero, at this time of the local clock.
    Weekly { weekday: u8, hour: u8, minute: u8 },
}

impl When {
    /// The instant a run is owed for at `now`, given when it last ran; none when nothing is
    /// owed. Times are unix seconds.
    pub(crate) fn due(&self, last: Option<i64>, now: i64) -> Option<i64> {
        self.due_in(last, now, |time| {
            UtcOffset::from_whole_seconds(crate::local_time::offset_seconds(time.unix_timestamp()))
                .unwrap_or(UtcOffset::UTC)
        })
    }

    /// `offset_at` is the zone: the UTC offset its clocks show at an instant.
    pub(crate) fn due_in(
        &self,
        last: Option<i64>,
        now: i64,
        offset_at: impl Fn(OffsetDateTime) -> UtcOffset,
    ) -> Option<i64> {
        let (weekday, hour, minute) = match *self {
            When::Every(period) => {
                let period = i64::try_from(period.as_secs()).ok()?;
                return last.is_none_or(|last| now - last >= period).then_some(now);
            }
            When::Daily { hour, minute } => (None, hour, minute),
            When::Weekly {
                weekday,
                hour,
                minute,
            } => (Some(weekday), hour, minute),
        };
        let now = OffsetDateTime::from_unix_timestamp(now).ok()?;
        let today = now.to_offset(offset_at(now)).date();
        for days in 0..=7 {
            let date = today.checked_sub(time::Duration::days(days))?;
            if weekday.is_some_and(|weekday| date.weekday().number_days_from_monday() != weekday) {
                continue;
            }
            let clock = date.with_hms(hour, minute, 0).ok()?;
            // At a spring-forward gap, run at the first valid local minute after the chosen one.
            let due = (0..=180).find_map(|minutes| {
                earliest_instant(clock + time::Duration::minutes(minutes), &offset_at)
            })?;
            if due > now {
                continue;
            }
            let due = due.unix_timestamp();
            return last.is_none_or(|last| last < due).then_some(due);
        }
        None
    }
}

/// The earliest instant whose local clock reads `clock`; none inside a spring-forward gap. The
/// offsets a day either side are those before and after any transition near it.
fn earliest_instant(
    clock: PrimitiveDateTime,
    offset_at: impl Fn(OffsetDateTime) -> UtcOffset,
) -> Option<OffsetDateTime> {
    let around = clock.assume_utc();
    [around - time::Duration::DAY, around + time::Duration::DAY]
        .into_iter()
        .map(&offset_at)
        .map(|offset| clock.assume_offset(offset))
        .filter(|instant| offset_at(*instant) == instant.offset())
        .min()
}

/// Something that runs on the clock.
pub(crate) trait Scheduled: Send + Sync {
    /// When it runs and when it last ran; none while it is off.
    fn schedule(&self) -> Option<(When, Option<i64>)>;

    /// Runs it for the instant it was due at. It keeps when it ran itself: one that fails and
    /// keeps nothing is due again at the next look.
    fn run(self: Arc<Self>, due: i64) -> BoxFuture<'static, ()>;
}

/// The clock. Nothing runs twice at once: what is still running when it is due again waits.
#[derive(Default)]
pub(crate) struct Scheduler {
    entries: Mutex<Vec<(Arc<dyn Scheduled>, Arc<tokio::sync::Mutex<()>>)>>,
}

pub(crate) fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

impl Scheduler {
    pub(crate) fn add(&self, entry: Arc<dyn Scheduled>) {
        self.entries.lock().push((entry, Arc::default()));
    }

    /// Replaces the entries `kept` turns down with `entries`, as when the plugins changed.
    pub(crate) fn replace(
        &self,
        kept: impl Fn(&Arc<dyn Scheduled>) -> bool,
        entries: Vec<Arc<dyn Scheduled>>,
    ) {
        let mut all = self.entries.lock();
        all.retain(|(entry, _)| kept(entry));
        all.extend(entries.into_iter().map(|entry| (entry, Arc::default())));
    }

    /// Looks at what is due now, and from then on once a minute.
    pub(crate) fn start(self: &Arc<Self>, runtime: &tokio::runtime::Handle) {
        let (clock, spawner) = (Arc::downgrade(self), runtime.clone());
        runtime.spawn(async move {
            loop {
                let Some(scheduler) = clock.upgrade() else {
                    return;
                };
                let entries = scheduler.entries.lock().clone();
                drop(scheduler);
                for (entry, running) in entries {
                    let Some(due) = entry
                        .schedule()
                        .and_then(|(when, last)| when.due(last, now()))
                    else {
                        continue;
                    };
                    let Ok(running) = running.try_lock_owned() else {
                        continue;
                    };
                    spawner.spawn(async move {
                        entry.run(due).await;
                        drop(running);
                    });
                }
                tokio::time::sleep(TICK).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_interval_is_due_once_it_passed_and_at_once_when_it_never_ran() {
        let hourly = When::Every(Duration::from_secs(3600));
        assert_eq!(hourly.due(None, 10_000), Some(10_000));
        assert_eq!(hourly.due(Some(10_000), 13_599), None);
        assert_eq!(hourly.due(Some(10_000), 13_600), Some(13_600));
    }

    #[test]
    fn a_time_of_day_is_owed_once_a_day_and_after_a_missed_one() {
        let utc = |_| UtcOffset::UTC;
        let daily = When::Daily {
            hour: 3,
            minute: 30,
        };
        // 2026-01-05 is a Monday; days are 86 400 seconds from 1 767 571 200.
        let monday = 1_767_571_200_i64;
        let half_past_three = monday + 3 * 3600 + 30 * 60;
        assert_eq!(
            daily.due_in(None, monday + 3600, utc),
            Some(half_past_three - 86_400)
        );
        assert_eq!(
            daily.due_in(Some(half_past_three - 86_400), monday + 3600, utc),
            None
        );
        assert_eq!(
            daily.due_in(Some(half_past_three - 86_400), half_past_three, utc),
            Some(half_past_three)
        );
        // Closed for three days: the last one missed is owed, once.
        let later = half_past_three + 3 * 86_400 + 100;
        assert_eq!(
            daily.due_in(Some(half_past_three), later, utc),
            Some(half_past_three + 3 * 86_400)
        );
        let weekly = When::Weekly {
            weekday: 2,
            hour: 3,
            minute: 30,
        };
        assert_eq!(
            weekly.due_in(Some(0), monday + 4 * 86_400, utc),
            Some(half_past_three + 2 * 86_400)
        );
    }
}
