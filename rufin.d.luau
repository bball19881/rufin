-- Rufin's plugin API as a luau-lsp definition file: the calls a plugin's script reaches as
-- `rufin.<group>.<name>(argument)`, the tables they take and answer, and the functions a
-- script defines for the places its manifest adds. Editors then complete the calls and
-- report a wrong field or argument, in scripts that start with `--!strict` most of all.
--
-- Point luau-lsp at it in the editor's settings:
--     "luau-lsp.types.definitionFiles": ["path/to/rufin.d.luau"]
-- or on the command line: `luau-lsp analyze --definitions=path/to/rufin.d.luau main.luau`.
--
-- How values cross: a JSON null is nil, so a field that is "nothing" is left out, and a list
-- is a plain table. A call that takes bytes takes them as a string after its argument,
-- `rufin.<group>.<name>(argument, bytes)`; a string passed alone arrives as the argument when
-- it is text and as bytes when not. Bytes come back as a string. A call that fails raises an
-- error with what went wrong. The script runs sandboxed: `require(name)` loads another file
-- of the plugin, once, and there is no `loadstring`.

------------------------------------------------------------------------------------------
-- Tables the calls take and answer
------------------------------------------------------------------------------------------

-- Values by name, such as a request's headers. An answer's headers are by lowercase name.
type Headers = { [string]: string }

-- A request a plugin makes. It reaches only the sites its manifest's `access` names, and the
-- server addresses the person entered; private mode stops it. A redirect is followed only to
-- such a site, and a site's name never leads into the person's own network: only a server they
-- entered is reached there. Addresses the plugin hands Rufin to play, export or download are
-- held to the same.
type HttpRequest = {
    url: string,
    -- GET when left out.
    method: string?,
    -- Added to the address as its query.
    query: { [string]: string }?,
    headers: Headers?,
    -- The body as text; bytes go after the request instead.
    body: string?,
    -- Seconds to wait for the answer: a request waits 15 without it, a fetch as long as it takes.
    timeout: number?,
}

type HttpResponse = {
    status: number,
    headers: Headers,
    -- The bytes as they came, text or not.
    body: string,
}

-- A request fetched into a file the person picked, or one in a folder they picked.
type HttpFetch = {
    url: string,
    method: string?,
    query: { [string]: string }?,
    headers: Headers?,
    body: string?,
    timeout: number?,
    -- The key of the folder or file setting.
    at: string,
    -- The file inside the folder; a picked file has none.
    path: string?,
    -- Bytes asked for at a time, one range after another, for a server that slows a long
    -- answer down.
    chunk: number?,
}

type FetchResult = {
    -- The last answer's status and headers.
    status: number,
    headers: Headers,
    -- Bytes written: 0 when an answer was no success, and then nothing is written.
    size: number,
}

-- A place where the person picked: `at`, the key of a folder or file setting, and for a
-- folder `path`, a path inside it. None is the folder itself.
type FilePlace = {
    at: string,
    path: string?,
}

type FileEntry = {
    name: string,
    folder: boolean,
    -- A file's size in bytes; a folder has none.
    size: number?,
}

type AudioFormat = "opus" | "aac" | "mp3" | "vorbis" | "flac"

-- What an exported file says of itself. Each one named stands in place of the track's own.
type ExportTags = {
    title: string?,
    artist: string?,
    album: string?,
    album_artist: string?,
    track: number?,
    disc: number?,
    year: number?,
    genre: string?,
}

-- Audio Rufin encodes into a folder the person picked. It names one of `track`, `url` and
-- `file` as what is encoded.
type AudioExport = {
    -- A track of the library by its id (needs `access.library`).
    track: string?,
    -- An address the plugin may reach.
    url: string?,
    -- A file the person picked, or one in a folder they picked.
    file: FilePlace?,
    -- Where it lands: the key of a folder setting and the file inside it, or a file setting.
    at: string,
    path: string?,
    format: AudioFormat,
    -- In kbit/s; FLAC has none.
    bitrate: number?,
    -- Every stretch of the file takes the same rate.
    constant: boolean?,
    -- The highest sample rate, in Hz.
    sample_rate: number?,
    -- Folds more channels than two down to stereo.
    stereo: boolean?,
    tags: ExportTags?,
}

-- A track by what the library keeps of it: from `rufin.library.track`, `rufin.playback.now`
-- and `now_playing`. `id` names it to a call; what plays has none in `now_playing`.
type Track = {
    kind: "track",
    id: string?,
    title: string,
    artist: string,
    album: string,
    album_artist: string?,
    -- Seconds.
    duration: number,
    track_number: number,
    disc_number: number,
    year: number?,
    genres: { string },
    format: string?,
    musicbrainz_recording_id: string?,
    musicbrainz_release_track_id: string?,
    musicbrainz_album_id: string?,
}

-- The rows a list and a row's menu hand a plugin. `kind` and `id` name a row to the calls
-- that take one. `service_id`, on a menu action's row of the plugin's own music service, is
-- the id the service gave it.
type TrackRow = {
    kind: "track",
    id: string,
    title: string,
    artist: string,
    album: string,
    duration: number,
    track_number: number,
    disc_number: number,
    year: number?,
    genres: { string },
    format: string?,
    favorite: boolean,
    -- One to ten, in half stars.
    rating: number?,
    service_id: string?,
}

type AlbumRow = {
    kind: "album",
    id: string,
    title: string,
    artist: string,
    year: number?,
    -- How many tracks it has.
    tracks: number,
    favorite: boolean,
    rating: number?,
    service_id: string?,
}

type ArtistRow = {
    kind: "artist",
    id: string,
    name: string,
    -- Listed as an album artist: its tracks are the ones of its albums.
    album_artist: boolean,
    favorite: boolean,
    service_id: string?,
}

type GenreRow = { kind: "genre", id: number, name: string }
type MoodRow = { kind: "mood", id: number, name: string }

type PlaylistRow = {
    kind: "playlist",
    id: number,
    name: string,
    tracks: number,
}

type SmartPlaylistRow = { kind: "smart-playlist", id: number, name: string }
type PlaylistFolderRow = { kind: "playlist-folder", id: number, name: string }
type FolderRow = { kind: "folder", name: string }

type Row =
    TrackRow
    | AlbumRow
    | ArtistRow
    | GenreRow
    | MoodRow
    | PlaylistRow
    | SmartPlaylistRow
    | PlaylistFolderRow
    | FolderRow

-- What `rufin.library.list` lists. `history` needs `access.history`, the playlists
-- `access.playlists`, the rest `access.library`.
type ListKind =
    "tracks"
    | "albums"
    | "artists"
    | "album-artists"
    | "genres"
    | "moods"
    | "favorites"
    | "history"
    | "playlists"
    | "smart-playlists"

type LibraryList = {
    -- Tracks when left out, and the only kind with `of`.
    kind: ListKind?,
    -- A row whose tracks are listed: an album, artist, genre, mood, playlist or smart
    -- playlist, as a list gave it.
    of: Row?,
    -- What the rows are narrowed to, as the page's own filter narrows them.
    query: string?,
    offset: number?,
    -- At most 256, which is also what it lists without one.
    limit: number?,
}

type RowPage = {
    rows: { Row },
    -- How many rows the whole list has.
    total: number,
}

-- A track, album or artist, as a row names it.
type RowRef = {
    kind: "track" | "album" | "artist",
    id: string,
}

-- A track by its id or by its table; one, or a list of them.
type TrackRef = string | { id: string }
type TrackRefs = TrackRef | { TrackRef }

type NowPlaying = {
    -- None while nothing plays.
    track: Track?,
    playing: boolean,
    -- Seconds; left out when playback has nothing loaded.
    position: number?,
    duration: number?,
}

type StationAdd = {
    name: string,
    -- Where it streams from.
    url: string,
    homepage: string?,
    -- The address of its logo.
    picture: string?,
}

type PlaylistCreate = {
    -- Not empty.
    name: string,
    tracks: TrackRefs?,
}

type PlaylistAdd = {
    -- The playlist by its id or its row.
    playlist: number | { id: number },
    tracks: TrackRefs,
    -- Leaves out the tracks the playlist has already.
    skip_duplicates: boolean?,
}

-- A match of a regular expression: the whole of it, where it starts and ends in bytes from
-- one, and its groups by number as text ("1", "2") and by name where the pattern named them.
-- A group that took no part is left out.
type TextMatch = {
    match: string,
    start: number,
    finish: number,
    groups: { [string]: string },
}

type TextFind = {
    -- A Rust `regex` pattern.
    pattern: string,
    text: string,
}

type TextReplace = {
    pattern: string,
    text: string,
    -- What each match becomes; `$1` and `$name` stand for groups.
    with: string,
}

type XmlElement = {
    name: string,
    attributes: { [string]: string },
    -- Its own text, trimmed.
    text: string,
    children: { XmlElement },
}

type HtmlSelect = {
    html: string,
    -- A CSS selector.
    select: string,
}

type HtmlElement = {
    name: string,
    attributes: { [string]: string },
    -- The text of it and everything inside it.
    text: string,
    -- What is inside it, as HTML.
    html: string,
}

type ZlibOptions = {
    -- A deflate stream without the zlib header around it.
    raw: boolean?,
}

-- AES with a key of 16, 24 or 32 bytes. A key or starting block is text, or base64 as
-- `key_base64` and `iv_base64`.
type AesOptions = {
    key: string?,
    key_base64: string?,
    iv: string?,
    iv_base64: string?,
    -- CBC with PKCS#7 padding when left out. ECB pads the same. CTR takes a 16-byte iv as
    -- its first counter block and encrypts and decrypts alike.
    mode: ("cbc" | "ecb" | "ctr")?,
    -- For CTR: how many bytes into the stream these start, as a range read from the middle.
    offset: number?,
}

type TimeFormat = {
    -- Seconds since 1970; now when left out.
    at: number?,
    -- "rfc3339" when left out, "rfc2822", or spelled in parts as
    -- "[year]-[month]-[day] [hour]:[minute]".
    format: string?,
}

type TimeParts = {
    year: number,
    month: number,
    day: number,
    hour: number,
    minute: number,
    second: number,
    -- Monday is 1.
    weekday: number,
    -- Seconds east of UTC.
    offset: number,
}

type JobStart = {
    title: string?,
    -- What it does now.
    detail: string?,
    -- How far it is, from 0 to 1; left out while that is not known.
    fraction: number?,
}

type JobUpdate = {
    id: number,
    title: string?,
    detail: string?,
    fraction: number?,
}

type SocketOpen = {
    -- A `ws://`, `wss://` or `tcp://host:port` address the plugin may reach.
    url: string,
    -- Sent with a WebSocket's handshake.
    headers: Headers?,
}

type SocketSend = {
    id: number,
    -- A WebSocket's text message, or what a plain connection sends; bytes after the table
    -- instead are a binary message.
    text: string?,
}

type SocketReceive = {
    id: number,
    -- Seconds to wait; it answers false once they passed.
    timeout: number?,
    -- On a plain connection, one line, with its end; else what it has to read.
    line: boolean?,
}

-- A field of a form, written as a manifest's `[[setting]]` is.
type FieldKind =
    "toggle"
    | "choice"
    | "several"
    | "text"
    | "secret"
    | "number"
    | "duration"
    | "time"
    | "server-address"
    | "folder"
    | "file"
    | "list"
    | "pairs"
    | "playlist"
    | "label"
    | "job"
    | "button"
    | "link"

type Choice = {
    value: string,
    label: string,
}

-- A form takes no folder, file, list, pairs, playlist, job or button field, and no choice or
-- label with `from`.
type FormField = {
    -- Lowercase letters, digits and underscores.
    key: string,
    kind: FieldKind,
    label: string,
    description: string?,
    group: string?,
    -- It shows only while the field `key` holds `is`.
    when: { key: string, is: any }?,
    default: any,
    choices: { Choice }?,
    segments: boolean?,
    placeholder: string?,
    lines: boolean?,
    min: number?,
    max: number?,
    step: number?,
    slider: boolean?,
    -- A label's fixed words.
    value: string?,
    url: string?,
}

type SignInForm = {
    title: string?,
    text: string?,
    fields: { FormField },
    -- What was wrong with what was sent before, by field key.
    errors: { [string]: string }?,
}

-- What an action answers, for the client it ran on: words, which are the notice, or a table.
type ActionAnswer = string | {
    -- Words for the person to read.
    notice: string?,
    -- An address to open, of any kind the device opens.
    open: string?,
    -- Text to put on the clipboard.
    copy: string?,
}

------------------------------------------------------------------------------------------
-- The calls
------------------------------------------------------------------------------------------

declare rufin: {
    http: {
        -- Sends a request; bytes after it are its body.
        request: (request: HttpRequest, body: string?) -> HttpResponse,
        -- Fetches an address into a file the person picked or one in a folder they picked. The
        -- file is written whole when every answer is a success, and not at all otherwise.
        fetch: (request: HttpFetch) -> FetchResult,
    },
    storage: {
        -- What the plugin kept under a key on this device; nil when nothing.
        get: (key: string) -> any,
        -- Keeps a value under a key; no value forgets the key. Written before this returns.
        set: (entry: { key: string, value: any }) -> (),
    },
    log: {
        -- Writes a line to Rufin's log; anything not text is written as JSON.
        info: (line: any) -> (),
        warn: (line: any) -> (),
    },
    text: {
        -- Percent-encodes everything but letters and digits.
        url_encode: (text: string) -> string,
        -- Text or bytes as base64.
        base64: (bytes: string) -> string,
        -- The bytes base64 text holds.
        from_base64: (text: string) -> string,
        -- A text of the script in the language in use, from the plugin's `locales` files.
        translate: (text: string) -> string,
        -- The first match of a regular expression, or nil.
        find: (find: TextFind) -> TextMatch?,
        -- Every match of a regular expression.
        find_all: (find: TextFind) -> { TextMatch },
        -- The text with every match replaced.
        replace: (replace: TextReplace) -> string,
    },
    hash: {
        -- SHA-256 of text or bytes, as lowercase hex.
        sha256: (bytes: string) -> string,
        -- MD5 of text or bytes, as lowercase hex.
        md5: (bytes: string) -> string,
        -- HMAC-SHA256 as lowercase hex: the key and what is signed as `{ key, text }`, or
        -- the key with bytes after it.
        hmac_sha256: (options: { key: string, text: string? }, bytes: string?) -> string,
    },
    random: {
        -- Bytes no one can guess, such as the verifier of an OAuth sign-in: up to 1024.
        bytes: (count: number) -> string,
    },
    time: {
        -- Seconds since 1970, with fractions.
        now: () -> number,
        -- Waits that many seconds.
        sleep: (seconds: number) -> (),
        -- Seconds since 1970 of an RFC 3339, ISO 8601 or RFC 2822 date; a day alone is its
        -- first moment in UTC.
        parse: (date: string) -> number,
        -- A moment written out.
        format: (format: TimeFormat?) -> string,
        -- A moment's parts, in UTC or with `["local"] = true` on the device's clock.
        parts: (moment: { at: number?, ["local"]: boolean? }?) -> TimeParts,
    },
    files: {
        -- A folder's entries, by name.
        list: (place: FilePlace) -> { FileEntry },
        -- A file's bytes.
        read: (place: FilePlace) -> string,
        -- Writes a file whole, making the folders it needs.
        write: (place: FilePlace, bytes: string) -> (),
        -- Removes a file or a folder with everything in it; never the picked folder itself.
        remove: (place: FilePlace) -> (),
        -- Makes a folder and the ones above it.
        make_folder: (place: FilePlace) -> (),
    },
    audio: {
        -- Encodes audio into a folder or file the person picked; answers the size it wrote.
        export: (export: AudioExport) -> { size: number },
    },
    -- Each library call needs `access.library`, but where it says otherwise.
    library: {
        -- Rows of a list of the library, a window at a time.
        list: (list: LibraryList) -> RowPage,
        -- A track by its id, or nil.
        track: (id: string) -> Track?,
        -- The sources the person added.
        sources: () -> { { id: string, name: string } },
        -- Reads a source again, by its id.
        refresh: (source: string) -> (),
        -- Makes a track, album or artist a favorite, or with `on = false` no longer; answers
        -- whether it is one now. Needs `access.favorites`.
        favorite: (favorite: { row: RowRef, on: boolean? }) -> boolean,
        -- Rates a track, album or artist from 1 to 10 in half stars; none takes the rating
        -- away. Needs `access.favorites`.
        rate: (rate: { row: RowRef, rating: number? }) -> (),
        -- Adds a radio station to Rufin's list.
        add_station: (station: StationAdd) -> (),
        -- Pairs a track with a video, or without one takes its video away.
        pair_video: (pair: { track: TrackRef, video: TrackRef? }) -> (),
    },
    -- Each playlist call needs `access.playlists`.
    playlists: {
        -- Makes a playlist, with tracks; answers its row, or nil where none was made.
        create: (playlist: PlaylistCreate) -> { kind: "playlist", id: number, name: string }?,
        -- Adds tracks to a playlist; answers how many were added.
        add: (add: PlaylistAdd) -> number,
    },
    playback: {
        -- What plays now. Every playback call needs `access.playback`.
        now: () -> NowPlaying,
        -- Plays tracks in place of the queue, next, or after the rest.
        queue: (queue: { tracks: TrackRefs, placement: ("replace" | "next" | "later")? }) -> (),
        play: () -> (),
        pause: () -> (),
        next: () -> (),
        previous: () -> (),
        -- Goes to a place in what plays, in seconds.
        seek: (seconds: number) -> (),
    },
    xml: {
        -- A document's root element.
        parse: (document: string) -> XmlElement,
    },
    html: {
        -- The elements a CSS selector finds in a document.
        select: (select: HtmlSelect) -> { HtmlElement },
    },
    zlib: {
        -- Packs bytes as zlib, or with `raw` as a bare deflate stream.
        deflate: ((bytes: string) -> string) & ((options: ZlibOptions, bytes: string) -> string),
        -- Unpacks zlib, or with `raw` a bare deflate stream.
        inflate: ((bytes: string) -> string) & ((options: ZlibOptions, bytes: string) -> string),
        gzip: ((bytes: string) -> string) & ((options: ZlibOptions, bytes: string) -> string),
        gunzip: ((bytes: string) -> string) & ((options: ZlibOptions, bytes: string) -> string),
    },
    aes: {
        encrypt: (options: AesOptions, bytes: string) -> string,
        decrypt: (options: AesOptions, bytes: string) -> string,
    },
    jobs: {
        -- Shows work that takes a while on the plugin's job field; answers its id. A job ends
        -- with the call that started it, if `finish` did not end it first.
        start: (job: JobStart) -> number,
        -- Changes how far it is or what it does.
        update: (job: JobUpdate) -> (),
        -- Whether the person asked it to stop.
        stopped: (id: number) -> boolean,
        finish: (id: number) -> (),
    },
    notice: {
        -- Words every client shows outside an action, after the plugin's name.
        show: (text: string) -> (),
    },
    settings: {
        -- What a setting holds, by its key: what the person set, or its default.
        get: (key: string) -> any,
        -- Has the plugin's page ask again for what the script answers on it: a choice's
        -- list, a label's words, the stations.
        refresh: () -> (),
    },
    socket: {
        -- Opens a connection; answers its number.
        open: (open: SocketOpen) -> number,
        -- Sends text, or the bytes after the table.
        send: (send: SocketSend, bytes: string?) -> (),
        -- What comes next: a message, a line or what there is to read; nil once the other
        -- side closed, false when `timeout` passed.
        receive: (receive: SocketReceive) -> (string | false)?,
        close: (id: number) -> (),
    },
    sign_in: {
        -- Shows a form and waits: the values by key, or nil when the person stopped. A value
        -- a field does not take shows on that field, and the form is asked again.
        form: (form: SignInForm) -> { [string]: any }?,
        -- Opens the browser at an address, once, while the script waits for what happens there.
        browser: (browser: { url: string, text: string? }) -> (),
        -- Shows a code to type, with where to type it, while the script waits.
        code: (code: { code: string, url: string, text: string? }) -> (),
        -- Whether the person stopped the sign-in.
        stopped: () -> boolean,
        -- Listens where a browser sign-in comes back to, and answers that address.
        callback: () -> { redirect: string },
        -- Waits for the browser to come back: what its address carried, by name; false when
        -- `timeout` seconds passed; nil when the person stopped.
        returned: (returned: { timeout: number? }?) -> ({ [string]: string } | false)?,
    },
    secrets: {
        -- What the plugin kept under a key, sealed as a secret setting is; nil when nothing.
        get: (key: string) -> string?,
        -- Keeps what a sign-in earned; no value forgets it.
        set: (secret: { key: string, value: string? }) -> (),
    },
    json: {
        -- A JSON text as a value.
        decode: (text: string) -> any,
        -- A value as JSON text.
        encode: (value: any) -> string,
    },
}

------------------------------------------------------------------------------------------
-- The functions a script defines. Its main file returns them in a table, and Rufin calls
-- the ones of the places its manifest `adds`, by these names.
------------------------------------------------------------------------------------------

-- adds `station-search`: `station_search(name)` finds stations for Add Station.
type DirectoryStation = {
    name: string,
    stream_url: string,
    homepage: string?,
    tags: { string }?,
    codec: string?,
    -- In kilobits a second.
    bitrate: number?,
    logo: string?,
}
type StationSearch = (name: string) -> { DirectoryStation }

-- adds `lyrics`: `lyrics_search({ artist, title })`, and `lyrics_fetch(id)` for a result
-- that carries no lyrics and is not instrumental.
type LyricsFound = {
    id: string,
    title: string?,
    artist: string?,
    album: string?,
    -- Seconds.
    duration: number?,
    instrumental: boolean?,
    -- Lyrics with times, as LRC.
    synced: string?,
    plain: string?,
}
type LyricsText = {
    text: string,
    role: ("original" | "translation" | "pronunciation")?,
    language: string?,
}
type LyricsFetched = {
    instrumental: boolean?,
    texts: { LyricsText }?,
}
type LyricsSearch = (query: { artist: string, title: string }) -> { LyricsFound }
type LyricsFetch = (id: string) -> LyricsFetched?

-- adds `now-playing`: `now_playing(track)` whenever what plays changes; nil when nothing does.
type NowPlayingChanged = (track: Track?) -> ()

-- adds `listens`: `listened(listen)` for every listen Rufin records.
type Listen = {
    title: string,
    artist: string,
    album: string,
    duration: number,
    track_number: number?,
    year: number?,
    -- Seconds since 1970.
    started_at: number,
    -- Seconds listened.
    listened: number,
    skipped: boolean,
    musicbrainz_recording_id: string?,
}
type Listened = (listen: Listen) -> ()

-- adds `scrobbler`: `scrobble(listens)` takes the listens that count, oldest first, and is
-- asked again for the ones it put off; `scrobble_now_playing(track)`, which it may leave
-- out, is told what plays.
type ScrobbleTrack = {
    title: string,
    artist: string,
    album: string,
    duration: number,
    musicbrainz_recording_id: string?,
    musicbrainz_release_track_id: string?,
}
type ScrobbleListen = {
    title: string,
    artist: string,
    album: string,
    duration: number,
    musicbrainz_recording_id: string?,
    musicbrainz_release_track_id: string?,
    started_at: number,
}
-- Nothing means every listen was taken.
type ScrobbleAnswer = {
    -- The listens it put off, by their place in what it was handed, counted from 1.
    put_off: { number }?,
    -- Why none was taken: send them again later, wait until its settings change, or drop them.
    failed: { ["then"]: "retry" | "sign-in" | "drop", reason: string? }?,
}
type Scrobble = (listens: { ScrobbleListen }) -> ScrobbleAnswer?
type ScrobbleNowPlaying = (track: ScrobbleTrack) -> ()

-- adds `favorites`: `favorite_changed(change)` when a favorite or rating changed.
type FavoriteChange = {
    kind: "track" | "album" | "artist",
    id: string,
    favorite: boolean,
    -- One to ten, in half stars.
    rating: number?,
}
type FavoriteChanged = (change: FavoriteChange) -> ()

-- adds `library`: `library_changed()` when the library changed, as after a source was read.
type LibraryChanged = () -> ()

-- adds `downloads`: `download_changed({ id, downloaded })` when a track was downloaded or its
-- download removed.
type DownloadChanged = (change: { id: string, downloaded: boolean }) -> ()

-- adds `similar-artists`: `similar_artists({ name, musicbrainz_id })` answers artists like
-- one, closest first, for Radio and Auto DJ.
type SimilarArtist = {
    name: string,
    musicbrainz_id: string?,
    -- From 0 to 1; left out, it follows from the place in the answer.
    closeness: number?,
}
type SimilarArtists = (artist: { name: string, musicbrainz_id: string? }) -> { SimilarArtist }

-- adds `tag-lookup`: `tag_search({ kind, values, query })` answers candidates for the tag
-- review, and `tag_lookup({ kind, id, values })` the fields of the one chosen, by the
-- editor's names for them, such as `title`, `artist`, `album_artist`, `year` and `genre`.
type TagCandidate = {
    id: string,
    title: string,
    detail: string?,
}
-- The fields as they stand in the review, by the editor's names.
type TagValues = { [string]: string }
type TagQuery = {
    kind: "track" | "album" | "artist",
    values: TagValues,
    -- What the person typed to look for.
    query: string,
}
type TagChosen = {
    kind: "track" | "album" | "artist",
    -- The id `tag_search` answered for it.
    id: string,
    values: TagValues,
}
type TagSearch = (search: TagQuery) -> { TagCandidate }
-- A number is the field's text as it is written.
type TagLookup = (lookup: TagChosen) -> { [string]: string | number }

-- adds `covers`: `cover(query)` answers where an album's cover, or a radio song's, is: an
-- address the plugin may reach. adds `artist-images`: `artist_image(query)` the same for an
-- artist's portrait. Nil where it has none.
type CoverQuery = {
    kind: "album" | "song",
    artist: string?,
    -- An album's.
    album: string?,
    -- A song's.
    title: string?,
    musicbrainz_release_id: string?,
    musicbrainz_release_group_id: string?,
    -- The size asked for, in pixels.
    size: number?,
}
type Cover = (query: CoverQuery) -> { url: string }?
type ArtistImageQuery = {
    name: string,
    musicbrainz_id: string?,
    size: number?,
}
type ArtistImage = (query: ArtistImageQuery) -> { url: string }?

-- adds `stations`: `stations()` answers a section of the Radio page, asked once each time the
-- plugin starts and again after `rufin.settings.refresh()`.
type ListedStation = {
    id: string,
    name: string,
    url: string,
    homepage: string?,
    picture: string?,
    genres: { string }?,
    description: string?,
}
type Stations = () -> { ListedStation }

-- adds `source`: a drive. Rufin reads it with `list`, `describe`, and `file` or `read`,
-- changes it with `upload` (with `upload_part` and `upload_done` for one sent in pieces),
-- `make_folder`, `rename` and `remove`, and follows it with `changes` where the script has it.
-- Paths are relative to the drive's root, "" being the root.
type DriveEntry = {
    name: string,
    folder: boolean?,
    -- Bytes.
    size: number?,
    -- Seconds since 1970.
    modified: number?,
    revision: (string | number)?,
    id: (string | number)?,
}
-- Where bytes are, or are sent. Rufin uses it for a minute, or `expires` seconds where that
-- is less.
type DriveAddress = {
    url: string,
    -- GET to read, PUT to send, when left out.
    method: string?,
    headers: Headers?,
    expires: number?,
}
-- What the piece sent before answered.
type UploadAnswer = {
    status: number,
    headers: Headers,
    body: string,
}
type UploadPart = {
    path: string,
    size: number,
    offset: number,
    length: number,
    -- The script's own, carried from one call to the next.
    state: any,
    -- Nil for the first piece.
    answer: UploadAnswer?,
}
type DriveList = (path: string) -> { DriveEntry }?
type DriveDescribe = (path: string) -> DriveEntry?
type DriveFile = (path: string) -> DriveAddress
-- The bytes themselves, for a drive that encrypts on the device: in place of `file`.
type DriveRead = (read: { path: string, offset: number, length: number }) -> string
-- Where the whole file is sent, or `{ parts, state }` to send it `parts` bytes at a time.
type DriveUploadParts = {
    -- Bytes a piece.
    parts: number,
    state: any,
}
type DriveUpload = (upload: { path: string, size: number }) -> DriveAddress | DriveUploadParts
type DriveUploadPart = (part: UploadPart) -> {
    url: string,
    method: string?,
    headers: Headers?,
    -- The state for the next call.
    state: any,
}
type UploadDone = {
    path: string,
    size: number,
    state: any,
    -- What the last piece answered.
    answer: UploadAnswer?,
}
type DriveUploadDone = (done: UploadDone) -> ()
type DriveMakeFolder = (path: string) -> ()
type DriveRename = (rename: { from: string, to: string }) -> ()
type DriveRemove = (path: string) -> ()
-- Without a cursor, `{ cursor }`, where its changes stand now; with one, the paths that
-- changed since then, or `reset` where that is too long ago to say. It may wait for a change
-- before it answers.
type DriveChanges = (changes: { cursor: string? }) -> {
    cursor: any,
    paths: { string }?,
    reset: boolean?,
}

-- adds `service`: a music service. Rufin lists the person's library on it with `library`,
-- finds the rest with `find`, opens an album or artist with `album` or `artist`, plays a
-- track from what `stream` answers, and tells `favorite`, where the script has it.
-- An id is text or a number.
type ServiceId = string | number
type ServiceCredit = {
    id: ServiceId?,
    name: string,
}
type ServiceTrack = {
    id: ServiceId,
    title: string?,
    artists: { ServiceCredit }?,
    album: ServiceCredit?,
    album_artists: { ServiceCredit }?,
    -- Seconds.
    duration: number?,
    track: number?,
    disc: number?,
    year: number?,
    genres: { string }?,
    -- The address of its picture.
    cover: string?,
    -- Whether the person made it a favorite on the service; left out by a service that
    -- keeps no favorites.
    favorite: boolean?,
    -- Whether it is a video: the stream `stream` answers for it then carries a picture,
    -- which Rufin shows as it does a video file's.
    video: boolean?,
}
type ServiceAlbum = {
    id: ServiceId,
    title: string?,
    artists: { ServiceCredit }?,
    year: number?,
    genres: { string }?,
    compilation: boolean?,
    cover: string?,
    favorite: boolean?,
}
type ServiceArtist = {
    id: ServiceId,
    name: string?,
    cover: string?,
    favorite: boolean?,
}
type ServicePlaylist = {
    id: ServiceId,
    name: string?,
    cover: string?,
    -- Its tracks in order.
    tracks: { ServiceTrack }?,
}
-- One page of the person's library; `cursor` is where the next starts, none on the last.
type ServicePage = {
    tracks: { ServiceTrack }?,
    albums: { ServiceAlbum }?,
    artists: { ServiceArtist }?,
    playlists: { ServicePlaylist }?,
    cursor: ServiceId?,
}
-- `tracks`, `albums` and `artists` are the offsets to answer from, each left out for a kind
-- not asked for.
type ServiceQuery = {
    query: string,
    tracks: number?,
    albums: number?,
    artists: number?,
    limit: number,
}
type ServiceFound = {
    tracks: { ServiceTrack }?,
    albums: { ServiceAlbum }?,
    artists: { ServiceArtist }?,
    -- Of which kinds there is more.
    more: { tracks: boolean?, albums: boolean?, artists: boolean? }?,
}
-- `album(id)` answers `{ albums = { album }, tracks }`, `artist(id)` `{ artists = { artist },
-- albums }`.
type ServiceItems = {
    tracks: { ServiceTrack }?,
    albums: { ServiceAlbum }?,
    artists: { ServiceArtist }?,
}
-- The first page is asked without a cursor. A service without a library of the person's
-- answers nil.
type ServiceLibrary = (page: { cursor: string? }) -> ServicePage?
type ServiceFind = (query: ServiceQuery) -> ServiceFound?
type ServiceAlbumItems = (id: string) -> ServiceItems?
type ServiceArtistItems = (id: string) -> ServiceItems?
-- Where the track's audio is. An address without headers goes to the player as it is.
type ServiceStream = (id: string) -> DriveAddress?
type ServiceFavoriteChange = {
    kind: "track" | "album" | "artist",
    id: string,
    favorite: boolean,
}
type ServiceFavorite = (favorite: ServiceFavoriteChange) -> ()
-- Optional: a track's lyrics as the service keeps them, which Rufin takes as the source's own
-- (as a server's), answered as `lyrics_fetch` answers. Nothing when it has none.
type ServiceLyrics = (id: string) -> LyricsFetched?

-- adds `output`: renderers as outputs. `outputs()` names them; the rest drive one by its id.
type OutputOffer = {
    id: string,
    name: string,
    -- The renderer's host:port, so Rufin serves from a network that reaches it.
    address: string,
}
type OutputMedia = {
    output: string,
    url: string,
    content_type: string,
    -- Seconds into it to start.
    start: number?,
    title: string?,
    artist: string?,
    album: string?,
    picture: string?,
}
type OutputState = {
    state: "idle" | "buffering" | "playing" | "paused" | "ended",
    -- Seconds.
    position: number?,
    duration: number?,
    -- From 0 to 1.
    volume: number?,
    url: string?,
}
type Outputs = () -> { OutputOffer }
-- Plays the address, from `start`.
type OutputLoad = (media: OutputMedia) -> ()
-- `play(output)`, `pause(output)` and `stop(output)`.
type OutputControl = (output: string) -> ()
type OutputSeek = (seek: { output: string, position: number }) -> ()
type OutputVolume = (volume: { output: string, volume: number }) -> ()
type OutputStatus = (output: string) -> OutputState

-- adds `search`: `search(query)` answers rows for Search. A row's first action runs when it
-- is chosen; each calls the function of the script `call` names with the row as the script
-- answered it, fields of its own included.
type SearchRow = {
    title: string,
    subtitle: string?,
    -- The address of its picture.
    picture: string?,
    -- Seconds.
    duration: number?,
    actions: { { title: string, call: string } }?,
}
type Search = (query: string) -> { SearchRow }
type SearchAction = (row: any) -> ActionAnswer?

-- `[[action]]`: a row menu's action calls its `function` with the row.
type RowAction = (row: Row) -> ActionAnswer?

-- `[[setting]]`: a button's `action`, a choice's `from` (its list) and a label's `from` (its
-- words), asked when the page opens.
type ButtonAction = () -> ActionAnswer?
type ChoiceFrom = () -> { Choice }
type LabelFrom = () -> string

-- `[[timer]]`: its `function` runs on Rufin's clock; a run missed while Rufin was closed
-- happens when it next starts.
type Timer = (timer: { due: number }) -> ()

-- `[sign_in]`: `function` runs the sign-in step by step with the `rufin.sign_in` calls, an
-- error being why it failed; `out` signs out; `status` answers who is signed in, or nil.
type SignIn = () -> ()
type SignOut = () -> ()
type SignInStatus = () -> string?
