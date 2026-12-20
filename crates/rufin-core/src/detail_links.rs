//! The links an album or artist page shows, and a row's Go to: to the item on its own server,
//! and to the external sites the settings allow, the ones plugins add among them.

use library::{AlbumView, ArtistView, SourceKind};
use localization::msgid;
use plugins::Linked;
pub use plugins::Named;

use crate::plugins::PluginOwner;
use crate::settings::ExternalSiteLinkSettings;

pub struct DetailLink {
    /// What it says, in English: the client translates Rufin's own, and a plugin's site keeps
    /// its name.
    pub title: String,
    pub icon_name: String,
    pub url: Option<String>,
}

/// A site with pages for albums, artists or tracks. Rufin's own sites and the ones plugins
/// add are this alone: for a kind, the address patterns to try in order, the first that can
/// be filled being the page.
pub struct Site {
    /// What its link says, as [`DetailLink::title`] has it.
    pub title: String,
    pub icon_name: String,
    pub pages: Vec<(Linked, String)>,
}

impl Site {
    fn link(&self, kind: Linked, named: Named<'_>) -> Option<DetailLink> {
        let url = self
            .pages
            .iter()
            .filter(|(page, _)| *page == kind)
            .find_map(|(_, pattern)| named.fill(pattern))?;
        Some(DetailLink {
            title: self.title.clone(),
            icon_name: self.icon_name.clone(),
            url: Some(url),
        })
    }
}

/// The sites Rufin links to by itself, the ones the settings leave on.
fn own_sites(settings: &ExternalSiteLinkSettings) -> Vec<Site> {
    let site = |title: &str, icon_name: &str, pages: &[(Linked, &str)]| Site {
        title: title.to_owned(),
        icon_name: icon_name.to_owned(),
        pages: pages
            .iter()
            .map(|(kind, pattern)| (*kind, (*pattern).to_owned()))
            .collect(),
    };
    let mut sites = Vec::new();
    if settings.lastfm {
        sites.push(site(
            msgid("Open on Last.fm"),
            "app.rufin.rufin.external.lastfm",
            &[
                (Linked::Album, "https://www.last.fm/music/{artist}/{album}"),
                (Linked::Artist, "https://www.last.fm/music/{artist}"),
                (
                    Linked::Track,
                    "https://www.last.fm/music/{artist}/_/{title}",
                ),
            ],
        ));
    }
    if settings.musicbrainz {
        sites.push(site(
            msgid("Open on MusicBrainz"),
            "app.rufin.rufin.external.musicbrainz",
            &[
                (
                    Linked::Album,
                    "https://musicbrainz.org/release-group/{musicbrainz_release_group_id}",
                ),
                (
                    Linked::Album,
                    "https://musicbrainz.org/release/{musicbrainz_release_id}",
                ),
                (
                    Linked::Artist,
                    "https://musicbrainz.org/artist/{musicbrainz_artist_id}",
                ),
            ],
        ));
    }
    sites
}

/// Every site's page for this album, artist or track: Rufin's own sites, then the ones plugins
/// add. None while the settings turn site links off.
pub fn site_links(
    plugins: &PluginOwner,
    settings: &ExternalSiteLinkSettings,
    kind: Linked,
    named: Named<'_>,
) -> Vec<DetailLink> {
    if !settings.enabled {
        return Vec::new();
    }
    own_sites(settings)
        .iter()
        .chain(&plugins.sites())
        .filter_map(|site| site.link(kind, named))
        .collect()
}

pub fn navigation_source_link(
    source: Option<&sources::SourceConfiguration>,
    media_uri: &str,
    album_uri: Option<&str>,
) -> Option<DetailLink> {
    let folder = source.map_or_else(
        || media_uri.starts_with("file:"),
        |source| source.is(SourceKind::file_library),
    );
    if folder {
        return Some(DetailLink {
            title: msgid("Folder").to_owned(),
            icon_name: "rufin-document-open-symbolic".to_owned(),
            url: None,
        });
    }
    let source = source?;
    // Navidrome's player links tracks to their album page.
    let uri = if source.source_kind() == Some(SourceKind::Navidrome)
        && library::source_entity_parts(media_uri).is_some_and(|(_, kind, _)| kind == "track")
    {
        album_uri?
    } else {
        media_uri
    };
    let mut link = source_link(source, uri)?;
    link.title = crate::runtime::source::source_kind_title(&source.kind)?.to_owned();
    Some(link)
}

pub fn source_link(source: &sources::SourceConfiguration, media_uri: &str) -> Option<DetailLink> {
    let (_, kind, object_id) = library::source_entity_parts(media_uri)?;
    let source_kind = source.source_kind()?;
    let folder = source_kind.file_library();
    let title = match source_kind {
        SourceKind::Local | SourceKind::Webdav | SourceKind::Smb => msgid("Open Folder"),
        SourceKind::Jellyfin => msgid("Open on Jellyfin"),
        SourceKind::Emby => msgid("Open on Emby"),
        SourceKind::Plex => msgid("Open on Plex"),
        SourceKind::Navidrome => msgid("Open on Navidrome"),
        SourceKind::Subsonic => msgid("Open on server"),
        // A drive's folders and a plugin's music service open nowhere outside Rufin.
        SourceKind::Peer | SourceKind::Plugin | SourceKind::Service => return None,
    };
    Some(DetailLink {
        title: title.to_owned(),
        icon_name: if folder {
            "rufin-document-open-symbolic"
        } else {
            crate::runtime::source::source_kind_icon_name(&source.kind)?
        }
        .to_owned(),
        url: if folder {
            None
        } else {
            Some(source.detail_web_url(&kind, &object_id).ok()?)
        },
    })
}

pub fn album_external_links(
    plugins: &PluginOwner,
    settings: &ExternalSiteLinkSettings,
    source: Option<&sources::SourceConfiguration>,
    album: &AlbumView,
) -> Vec<DetailLink> {
    let named = Named {
        artist: &album.metadata.artist,
        album: &album.metadata.title,
        musicbrainz_release_id: album
            .metadata
            .musicbrainz_release_id
            .as_deref()
            .unwrap_or_default(),
        musicbrainz_release_group_id: album
            .metadata
            .musicbrainz_release_group_id
            .as_deref()
            .unwrap_or_default(),
        ..Named::default()
    };
    let mut links = site_links(plugins, settings, Linked::Album, named);
    links.extend(server_link(settings, source, &album.row.media_uri));
    links
}

pub fn artist_external_links(
    plugins: &PluginOwner,
    settings: &ExternalSiteLinkSettings,
    source: Option<&sources::SourceConfiguration>,
    artist: &ArtistView,
) -> Vec<DetailLink> {
    let named = Named {
        artist: &artist.row.name,
        musicbrainz_artist_id: artist.musicbrainz_artist_id.as_deref().unwrap_or_default(),
        ..Named::default()
    };
    let mut links = site_links(plugins, settings, Linked::Artist, named);
    links.extend(server_link(settings, source, &artist.row.media_uri));
    links
}

/// The item's page on its own server, while the settings show it.
fn server_link(
    settings: &ExternalSiteLinkSettings,
    source: Option<&sources::SourceConfiguration>,
    media_uri: &str,
) -> Option<DetailLink> {
    if !(settings.enabled && settings.server) {
        return None;
    }
    source_link(source?, media_uri)
}
