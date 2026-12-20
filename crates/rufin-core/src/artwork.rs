//! The artwork items clients name: bindings, requests, loaded images and their helpers, and the
//! covers Rufin hands to readers outside it.
use std::path::PathBuf;

pub use ::artwork::{
    Animation, Artwork, ArtworkBinding, ArtworkKey, ArtworkLoad, ArtworkOutcome, ArtworkRequest,
    DecodedImage, ExternalPolicy, RgbaImage, decode_cover, decode_rgba, image_mime, showcase_band,
};

/// A cover already in the cache, as a file, for a reader that cannot wait for one to be
/// found: the system's media controls and notifications. `external` is the settings'
/// `artwork_policy()`.
pub fn cached_cover(
    artwork: &Artwork,
    external: ExternalPolicy,
    binding: &[u8],
    size: u32,
) -> Option<PathBuf> {
    artwork.cache_only_file(
        &ArtworkRequest::new(ArtworkBinding::opaque(binding), size).with_external(external),
    )
}

/// How a cover handed outside Rufin is encoded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CoverFormat {
    /// JPEG, or PNG when the picture is transparent.
    Fitting,
    /// PNG always, for a file whose name says so.
    Png,
}

/// A cover as an image file's bytes, scaled to cover `size`, found as `external` (the
/// settings' `artwork_policy()`) allows: for readers outside Rufin, such as Android's media
/// session and now playing files. None when it has none.
pub async fn cover_image(
    artwork: &Artwork,
    external: ExternalPolicy,
    binding: &[u8],
    size: u32,
    format: CoverFormat,
) -> Result<Option<Vec<u8>>, String> {
    let request =
        ArtworkRequest::new(ArtworkBinding::opaque(binding), size).with_external(external);
    let image = match artwork.load(request).finish().await {
        ArtworkOutcome::Ready(image) => image,
        ArtworkOutcome::Missing => return Ok(None),
        ArtworkOutcome::Failed(message) => return Err(message.to_string()),
    };
    tokio::task::spawn_blocking(move || {
        let pixels = image.pixels().resized_to_cover(size)?;
        match format {
            CoverFormat::Fitting => pixels.encode(),
            CoverFormat::Png => pixels.encode_png(),
        }
    })
    .await
    .map_err(|error| error.to_string())?
    .map(Some)
    .map_err(|error| error.to_string())
}
