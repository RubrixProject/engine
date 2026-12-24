//! PNG and JPEG files as images of our own.

use std::io::Cursor;

use assets::{Image, Texture};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::{Error, error};

const SIDE: usize = Texture::MAX_SIDE as usize;

pub(crate) fn decode(bytes: &[u8]) -> Result<Image, Error> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => png(bytes),
        [0xFF, 0xD8, 0xFF, ..] => jpeg(bytes),
        _ => error("an image is neither PNG nor JPEG"),
    }
}

/// The size is checked before anything takes memory for the pixels.
fn check(width: usize, height: usize) -> Result<(), Error> {
    if width == 0 || height == 0 || width > SIDE || height > SIDE {
        return error(format!("an image has {width}x{height} pixels, allowed is 1 to {SIDE}"));
    }
    Ok(())
}

fn png(bytes: &[u8]) -> Result<Image, Error> {
    let what = |e: png::DecodingError| Error(format!("damaged PNG image: {e}"));
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    decoder.set_limits(png::Limits { bytes: 1 << 30 });
    let mut reader = decoder.read_info().map_err(what)?;
    let (width, height) = reader.info().size();
    check(width as usize, height as usize)?;
    let mut raw = vec![0; reader.output_buffer_size().ok_or_else(|| Error("a PNG image is too large".into()))?];
    let frame = reader.next_frame(&mut raw).map_err(what)?;
    // The checksums at the end too, or half of a file would look complete.
    reader.finish().map_err(what)?;
    let pixels: Vec<[u8; 4]> = match frame.color_type {
        png::ColorType::Grayscale => raw.iter().map(|g| [*g, *g, *g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => raw.as_chunks().0.iter().map(|[g, a]| [*g, *g, *g, *a]).collect(),
        png::ColorType::Rgb => raw.as_chunks().0.iter().map(|[r, g, b]| [*r, *g, *b, 255]).collect(),
        png::ColorType::Rgba => raw.as_chunks().0.to_vec(),
        png::ColorType::Indexed => return error("a PNG image has a palette that nobody resolved"),
    };
    Ok(Image::new(width, height, pixels)?)
}

fn jpeg(bytes: &[u8]) -> Result<Image, Error> {
    let what = |e: zune_jpeg::errors::DecodeErrors| Error(format!("damaged JPEG image: {e}"));
    let options = DecoderOptions::default()
        .set_max_width(SIDE)
        .set_max_height(SIDE)
        .set_strict_mode(true)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(what)?;
    let (width, height) = decoder.dimensions().unwrap_or((0, 0));
    check(width, height)?;
    let raw = decoder.decode().map_err(what)?;
    // `check` made sure that both fit.
    Ok(Image::new(width as u32, height as u32, raw.as_chunks().0.to_vec())?)
}
