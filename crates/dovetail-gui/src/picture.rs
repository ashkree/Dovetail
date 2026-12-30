//! Pasted pictures for the page, which asks for them by name: `picture://localhost/<name>` is the
//! picture as it was pasted, and with `?small` a preview of it.
//!
//! An address, and not a view or an event, because `<img>` then does the work: the bytes go
//! straight to the web engine, only for what is on the screen, and it drops them again by itself.
//! The core checks each name and that the file is a picture ([`dovetail_core::read_picture`]).

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use dovetail_api::conversation::ImageType;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, ImageResult};
use tauri::http::{Response, StatusCode, Uri, header};

/// The first part of the addresses. The window's content rules (`tauri.conf.json`) allow it for
/// pictures only.
pub const SCHEME: &str = "picture";

/// The size of a preview: twice `Picture.css`, for a sharp screen.
const SMALL: (u32, u32) = (192, 144);

/// How many previews are kept. Each is at most about 100 KB, most are far smaller.
const KEPT: usize = 100;

/// The most memory (bytes) one picture may take while it is made small. A small file can claim to
/// be a huge picture; this is enough for 60 megapixels.
const MOST: u64 = 256 * 1024 * 1024;

/// The pictures in one folder.
pub struct Pictures {
    dir: PathBuf,
    /// Previews by name. A file never changes once it is saved. Locked while one is made, so that
    /// a chat full of pictures never has two of them open in full.
    small: Mutex<BTreeMap<String, Vec<u8>>>,
}

impl Pictures {
    /// The ones in `dir`.
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            small: Mutex::default(),
        }
    }

    /// What the page gets for `uri`: a picture, or nothing at all.
    pub fn answer(&self, uri: &Uri) -> Response<Vec<u8>> {
        // Names are the core's own and need no escapes; one that has some leads nowhere.
        let name = uri.path().trim_start_matches('/');
        let found = match uri.query() {
            Some("small") => self.small(name).map(|bytes| (ImageType::Png, bytes)),
            _ => dovetail_core::read_picture(&self.dir, name),
        };
        let mut response = Response::default();
        let headers = response.headers_mut();
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            header::HeaderValue::from_static("nosniff"),
        );
        match found {
            Some((kind, bytes)) => {
                headers.insert(
                    header::CONTENT_TYPE,
                    header::HeaderValue::from_static(kind.mime()),
                );
                *response.body_mut() = bytes;
            }
            None => *response.status_mut() = StatusCode::NOT_FOUND,
        }
        response
    }

    fn small(&self, name: &str) -> Option<Vec<u8>> {
        let mut kept = self.small.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(bytes) = kept.get(name) {
            return Some(bytes.clone());
        }
        let (kind, bytes) = dovetail_core::read_picture(&self.dir, name)?;
        match shrink(kind, &bytes) {
            Ok(small) => {
                if kept.len() >= KEPT {
                    kept.clear();
                }
                kept.insert(name.to_owned(), small.clone());
                Some(small)
            }
            Err(e) => {
                tracing::warn!("no preview of {name}: {e}");
                None
            }
        }
    }
}

/// A PNG that fills [`SMALL`], cut from the middle; a picture that is smaller stays as it is.
fn shrink(kind: ImageType, bytes: &[u8]) -> ImageResult<Vec<u8>> {
    let format = match kind {
        ImageType::Png => ImageFormat::Png,
        ImageType::Jpeg => ImageFormat::Jpeg,
        ImageType::Gif => ImageFormat::Gif,
        ImageType::Webp => ImageFormat::WebP,
    };
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MOST);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits.clone());
    let mut decoder = reader.into_decoder()?;
    limits.reserve(decoder.total_bytes())?;
    // A photo may lie on its side and say so.
    let turned = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turned);
    let (wide, high) = SMALL;
    if picture.width() > wide || picture.height() > high {
        picture = picture.resize_to_fill(wide, high, FilterType::Triangle);
    }
    let mut small = Cursor::new(Vec::new());
    // Eight bits a colour: some PNGs have sixteen.
    picture.to_rgba8().write_to(&mut small, ImageFormat::Png)?;
    Ok(small.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat full of big pictures must cost the page only their previews.
    #[test]
    fn the_page_gets_a_small_preview_and_the_whole_picture_only_when_it_asks() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let mut kinds = vec![(ImageFormat::Png, "image/png")];
        kinds.push((ImageFormat::Jpeg, "image/jpeg"));
        kinds.push((ImageFormat::Gif, "image/gif"));
        kinds.push((ImageFormat::WebP, "image/webp"));
        let pictures = Pictures::new(dir.path().to_owned());
        for (format, mime) in kinds {
            let mut file = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(1200, 500)
                .write_to(&mut file, format)
                .expect("a picture");
            std::fs::write(dir.path().join("a"), file.get_ref()).expect("a file");
            pictures.small.lock().expect("the previews").clear();

            let ask = |uri: &str| pictures.answer(&uri.parse().expect("an address"));
            let whole = ask("picture://localhost/a");
            assert_eq!(whole.headers()[header::CONTENT_TYPE], mime);
            assert_eq!(whole.body(), file.get_ref());
            let small = ask("picture://localhost/a?small");
            assert_eq!(small.headers()[header::CONTENT_TYPE], "image/png");
            let small = image::load_from_memory(small.body()).expect("a preview");
            assert_eq!((small.width(), small.height()), SMALL, "{mime}");
        }
        for uri in ["picture://localhost/", "picture://localhost/%2e%2e%2fa"] {
            let none = pictures.answer(&uri.parse().expect("an address"));
            assert_eq!(none.status(), StatusCode::NOT_FOUND);
            assert!(none.body().is_empty());
        }
    }
}
