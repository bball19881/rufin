//! The texts a fullscreen video's controls show beside its seek bar and in its chapter list.

use localization::{tr_with, trn_with};
use playback::Chapter;

/// What the line above a fullscreen video's seek bar says.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "bindings", derive(uniffi::Record))]
pub struct VideoCaption {
    /// The chapter that plays and where it is among them: "The Harbour · 3 of 7".
    pub chapter: Option<String>,
    /// When the video ends at the speed it plays: "Ends at 22:41".
    pub ends_at: Option<String>,
}

/// The caption at `position_millis` of a video `duration_millis` long that plays at `rate`.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn video_caption(
    chapters: Vec<Chapter>,
    position_millis: u64,
    duration_millis: u64,
    rate: f64,
    now_unix_millis: i64,
) -> VideoCaption {
    let playing = chapters
        .iter()
        .rposition(|chapter| chapter.start_millis <= position_millis);
    let chapter = playing.map(|index| {
        let number = (index + 1).to_string();
        let count = chapters.len().to_string();
        let place = trn_with(
            "{number} of {count}",
            "{number} of {count}",
            chapters.len() as u64,
            &[("number", &number), ("count", &count)],
        );
        format!(
            "{} · {place}",
            chapter_title(chapters[index].clone(), index as u32)
        )
    });
    let ends_at = (duration_millis > 0 && rate > 0.0)
        .then(|| {
            let left = duration_millis.saturating_sub(position_millis) as f64 / rate;
            let end = now_unix_millis.saturating_add(left as i64);
            crate::local_time::at(end.div_euclid(1_000))?
                .format("%H:%M")
                .ok()
                .map(|time| tr_with("Ends at {time}", &[("time", &time)]))
        })
        .flatten();
    VideoCaption { chapter, ends_at }
}

/// A chapter's name in a list of them: its own title, or its number among them from 0.
#[cfg_attr(feature = "bindings", uniffi::export)]
pub fn chapter_title(chapter: Chapter, index: u32) -> String {
    chapter
        .title
        .filter(|title| !title.trim().is_empty())
        .unwrap_or_else(|| tr_with("Chapter {number}", &[("number", &(index + 1).to_string())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapter(start_millis: u64, title: Option<&str>) -> Chapter {
        Chapter {
            start_millis,
            title: title.map(str::to_owned),
        }
    }

    #[test]
    fn caption_names_the_chapter_that_plays_and_counts_untitled_ones() {
        let chapters = vec![
            chapter(0, Some("Intro")),
            chapter(60_000, None),
            chapter(120_000, Some("The Harbour")),
        ];
        let at = |position| video_caption(chapters.clone(), position, 0, 1.0, 0).chapter;
        assert_eq!(at(70_000).as_deref(), Some("Chapter 2 · 2 of 3"));
        assert_eq!(at(130_000).as_deref(), Some("The Harbour · 3 of 3"));
        assert_eq!(video_caption(Vec::new(), 0, 0, 1.0, 0).chapter, None);
    }

    #[test]
    fn caption_ends_later_at_a_slower_speed() {
        let end = |rate| video_caption(Vec::new(), 0, 3_600_000, rate, 0).ends_at;
        assert!(end(1.0).is_some());
        assert_ne!(end(1.0), end(0.5));
        assert_eq!(video_caption(Vec::new(), 0, 0, 1.0, 0).ends_at, None);
    }
}
