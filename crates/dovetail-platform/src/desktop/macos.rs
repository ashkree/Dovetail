//! The macOS pasteboard, through `arboard`.

use arboard::{Error, ImageData};

use super::{Clipboard, ClipboardError};

fn failed(e: impl std::fmt::Display) -> ClipboardError {
    ClipboardError::Failed(e.to_string())
}

pub(super) fn read() -> Result<Clipboard, ClipboardError> {
    let mut pasteboard = arboard::Clipboard::new().map_err(failed)?;
    match pasteboard.get_image() {
        Ok(image) => return png_bytes(&image).map(Clipboard::Png),
        Err(Error::ContentNotAvailable) => {}
        Err(e) => return Err(failed(e)),
    }
    match pasteboard.get_text() {
        Ok(text) if text.is_empty() => Err(ClipboardError::Empty),
        Ok(text) => Ok(Clipboard::Text(text)),
        Err(Error::ContentNotAvailable) => Err(ClipboardError::Empty),
        Err(e) => Err(failed(e)),
    }
}

pub(super) fn write(text: &str) -> Result<(), ClipboardError> {
    arboard::Clipboard::new()
        .and_then(|mut pasteboard| pasteboard.set_text(text))
        .map_err(failed)
}

/// Encodes RGBA pixels as a PNG file. An opaque image, such as a screenshot, goes without its
/// alpha channel: that keeps large ones under the attachment limit more often.
fn png_bytes(image: &ImageData<'_>) -> Result<Vec<u8>, ClipboardError> {
    let width = u32::try_from(image.width).map_err(failed)?;
    let height = u32::try_from(image.height).map_err(failed)?;
    let (pixels, _) = image.bytes.as_chunks::<4>();
    let opaque = pixels.iter().all(|[_, _, _, alpha]| *alpha == u8::MAX);
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_color(if opaque {
        png::ColorType::Rgb
    } else {
        png::ColorType::Rgba
    });
    let mut writer = encoder.write_header().map_err(failed)?;
    if opaque {
        let rgb: Vec<u8> = pixels
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b])
            .collect();
        writer.write_image_data(&rgb).map_err(failed)?;
    } else {
        writer.write_image_data(&image.bytes).map_err(failed)?;
    }
    writer.finish().map_err(failed)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The colour type and pixels of a PNG file.
    fn decode(bytes: &[u8]) -> (png::ColorType, Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
            .read_info()
            .expect("a PNG header");
        let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
        let info = reader.next_frame(&mut pixels).expect("pixels");
        pixels.truncate(info.buffer_size());
        (info.color_type, pixels)
    }

    fn image(bytes: &[u8]) -> ImageData<'_> {
        ImageData {
            width: 2,
            height: 1,
            bytes: bytes.into(),
        }
    }

    #[test]
    fn an_opaque_image_becomes_an_rgb_png() {
        let png = png_bytes(&image(&[1, 2, 3, 255, 4, 5, 6, 255])).expect("png");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert_eq!(decode(&png), (png::ColorType::Rgb, vec![1, 2, 3, 4, 5, 6]));
    }

    #[test]
    fn transparency_is_kept() {
        let pixels = [1, 2, 3, 0, 4, 5, 6, 255];
        let png = png_bytes(&image(&pixels)).expect("png");
        assert_eq!(decode(&png), (png::ColorType::Rgba, pixels.to_vec()));
    }

    /// Replaces the user's clipboard, so it runs only when asked for:
    /// `cargo test -p dovetail-platform -- --ignored`.
    #[test]
    #[ignore = "overwrites the clipboard"]
    fn text_and_images_come_back_from_the_pasteboard() {
        write("grüße\nzwei").expect("write");
        assert_eq!(read(), Ok(Clipboard::Text("grüße\nzwei".into())));

        let mut pasteboard = arboard::Clipboard::new().expect("pasteboard");
        pasteboard
            .set_image(image(&[255, 0, 0, 255, 0, 0, 255, 255]))
            .expect("set image");
        let Ok(Clipboard::Png(png)) = read() else {
            panic!("no image came back");
        };
        assert_eq!(decode(&png).1.len() % 3, 0);
    }
}
