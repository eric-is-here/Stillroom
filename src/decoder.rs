use crate::library::is_raw;
use image::{DynamicImage, ImageFormat, ImageReader, metadata::Orientation};
use memmap2::MmapOptions;
use rawler::{
    RawImage, RawImageData, RawlerError,
    decoders::RawDecodeParams,
    imgop::{Dim2, Point, Rect, develop::RawDevelop},
    rawimage::{BlackLevel, CFAConfig, RawPhotometricInterpretation, WhiteLevel},
    rawsource::RawSource,
};
use std::{
    fs::File,
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

const SENSOR_SOURCE: &str = "RAW sensor · sRGB";
const REDUCED_SENSOR_SOURCE: &str = "Reduced RAW sensor preview";
const EMBEDDED_SOURCE: &str = "Embedded preview";
const THUMBNAIL_EDGE: u32 = 96;

pub struct Preview {
    pub image: image::RgbaImage,
    pub width: u32,
    pub height: u32,
    pub camera: String,
    pub source: &'static str,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Review,
    Sensor,
}

pub fn decode(path: &Path, mode: RenderMode) -> Result<Preview, String> {
    catch_unwind(AssertUnwindSafe(|| decode_inner(path, mode))).unwrap_or_else(|_| {
        Err("The decoder encountered an unsupported or malformed image.".into())
    })
}

pub fn decode_thumbnail(path: &Path) -> Option<image::RgbaImage> {
    catch_unwind(AssertUnwindSafe(|| {
        let image = if is_raw(path) {
            mapped_file(path, embedded_thumbnail_from_bytes)
                .or_else(|| {
                    let source = RawSource::new(path).ok()?;
                    catch_unwind(AssertUnwindSafe(|| embedded_thumbnail(&source)))
                        .ok()
                        .flatten()
                })
                .or_else(|| {
                    let source = RawSource::new(path).ok()?;
                    Some(DynamicImage::ImageRgba8(decode_raw(&source).ok()?.image))
                })?
        } else {
            read_image(path).ok()?
        };
        Some(image.thumbnail(THUMBNAIL_EDGE, THUMBNAIL_EDGE).into_rgba8())
    }))
    .ok()
    .flatten()
}

fn embedded_thumbnail(source: &RawSource) -> Option<DynamicImage> {
    let bytes = source.buf();
    let (mut image, orientation) = if let Some(preview) =
        embedded_preview_image(bytes, THUMBNAIL_EDGE)
    {
        preview
    } else {
        let decoder = try_raw(|| rawler::get_decoder(source)).ok()?;
        let params = RawDecodeParams::default();
        let image = try_raw(|| decoder.thumbnail_image(source, &params))
            .ok()
            .flatten()
            .or_else(|| try_raw(|| decoder.preview_image(source, &params)).ok().flatten())
            .or_else(|| try_raw(|| decoder.full_image(source, &params)).ok().flatten())?;
        let orientation = try_raw(|| decoder.raw_metadata(source, &params))
            .ok()
            .and_then(|data| data.exif.orientation)
            .and_then(exif_orientation);
        (image, orientation)
    };
    let orientation = craft_raw::orientation(bytes)
        .and_then(exif_orientation)
        .or(orientation)
        .unwrap_or(Orientation::NoTransforms);
    image.apply_orientation(orientation);
    Some(image)
}

fn embedded_thumbnail_from_bytes(bytes: &[u8]) -> Option<DynamicImage> {
    if let Some((image, _)) = hasselblad_embedded_preview(bytes, THUMBNAIL_EDGE) {
        return Some(image);
    }
    let (mut image, jpeg_orientation) = embedded_preview_image(bytes, THUMBNAIL_EDGE)?;
    let orientation = craft_raw::orientation(bytes)
        .and_then(exif_orientation)
        .or(jpeg_orientation)
        .unwrap_or(Orientation::NoTransforms);
    image.apply_orientation(orientation);
    Some(image)
}

fn embedded_preview_image(
    bytes: &[u8],
    min_edge: u32,
) -> Option<(DynamicImage, Option<Orientation>)> {
    if let Some(jpeg) = craft_raw::embedded_jpeg_preview_covering(bytes, min_edge)
        && let Some((image, orientation)) = read_jpeg(jpeg)
        && image.width().max(image.height()) >= min_edge
    {
        return Some((image, orientation));
    }
    let preview = craft_raw::embedded_preview_covering(bytes, min_edge)?;
    let (image, orientation) = read_image_bytes(preview)?;
    (image.width().max(image.height()) >= min_edge).then_some((image, orientation))
}

fn mapped_file<T>(path: &Path, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
    let file = File::open(path).ok()?;
    let bytes = unsafe { MmapOptions::new().map(&file).ok()? };
    catch_unwind(AssertUnwindSafe(|| read(&bytes)))
        .ok()
        .flatten()
}

fn read_image(path: &Path) -> Result<DynamicImage, String> {
    let reader = ImageReader::open(path).map_err(|error| error.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let orientation =
        image::ImageDecoder::orientation(&mut decoder).unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn read_image_bytes(bytes: Vec<u8>) -> Option<(DynamicImage, Option<Orientation>)> {
    let reader = ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = image::ImageDecoder::orientation(&mut decoder).ok();
    Some((DynamicImage::from_decoder(decoder).ok()?, orientation))
}

fn decode_inner(path: &Path, mode: RenderMode) -> Result<Preview, String> {
    if !is_raw(path) {
        return Ok(preview(read_image(path)?, String::new(), "Full image"));
    }
    if mode == RenderMode::Review {
        let embedded = mapped_file(path, review_preview_from_bytes);
        if let Some(preview) = embedded {
            if preview.width.max(preview.height) >= 960 {
                return Ok(preview);
            }
            return Ok(mapped_file(path, dng_sensor_preview).unwrap_or(preview));
        }
    }
    if mode == RenderMode::Review && let Some(preview) = mapped_file(path, dng_sensor_preview) {
        return Ok(preview);
    }
    let source = RawSource::new(path).map_err(|error| error.to_string())?;
    decode_raw(&source)
}

fn review_preview_from_bytes(bytes: &[u8]) -> Option<Preview> {
    const MIN_REVIEW_EDGE: u32 = 960;
    if let Some(preview) = hasselblad_review_preview(bytes) {
        return Some(preview);
    }
    let (mut image, preview_orientation) = embedded_preview_image(bytes, 1440)
        .or_else(|| embedded_preview_image(bytes, MIN_REVIEW_EDGE))
        .or_else(|| embedded_preview_image(bytes, 1))?;
    let info = craft_raw::probe_info(bytes).ok();
    let camera = info
        .as_ref()
        .map(|info| {
            [info.camera.make.as_deref(), info.camera.model.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    let orientation = info
        .map(|info| info.orientation.to_exif())
        .and_then(exif_orientation)
        .or_else(|| craft_raw::orientation(bytes).and_then(exif_orientation));
    image.apply_orientation(
        orientation
            .or(preview_orientation)
            .unwrap_or(Orientation::NoTransforms),
    );
    Some(preview(image, camera, EMBEDDED_SOURCE))
}

fn dng_sensor_preview(bytes: &[u8]) -> Option<Preview> {
    if craft_raw::probe(bytes) != Some(craft_raw::RawFormat::Dng) {
        return None;
    }
    let raw = craft_raw::decode(bytes).ok()?;
    let cfa = raw.cfa.as_ref().filter(|cfa| cfa.is_bayer())?;
    if raw.cpp != 1 || raw.pixel_aspect != 1.0 {
        return None;
    }
    let active = raw.active_area.clipped(raw.width, raw.height);
    let crop = raw.crop.clipped(active.width, active.height);
    let area = if crop.width >= 2 && crop.height >= 2 {
        craft_raw::Rect::new(active.x + crop.x, active.y + crop.y, crop.width, crop.height)
    } else {
        active
    };
    if area.width < 2 || area.height < 2 {
        return None;
    }
    let stride = area.width.max(area.height).div_ceil(2400).max(2).div_ceil(2) * 2;
    let width = area.width / stride;
    let height = area.height / stride;
    if width == 0 || height == 0 {
        return None;
    }
    let neutral = raw.color.as_shot_neutral.unwrap_or([1.0; 3]);
    let forward = raw.color.forward_matrix.into_iter().flatten().next()?;
    let white = raw.white_at(0);
    let mut pixels = Vec::with_capacity(width.checked_mul(height)?.checked_mul(3)?);
    for row in 0..height {
        for column in 0..width {
            let x = area.x + column * stride;
            let y = area.y + row * stride;
            let mut channels = [0.0_f64; 3];
            let mut counts = [0_u8; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let color = usize::from(cfa.color_at(x + dx, y + dy));
                    let black = raw.black.at(x + dx - active.x, y + dy - active.y, 0, 1);
                    let sample = raw.data.get((y + dy) * raw.width + x + dx);
                    let value = ((sample - black) / (white - black).max(1.0)).max(0.0);
                    channels[color] += f64::from(value);
                    counts[color] += 1;
                }
            }
            for color in 0..3 {
                channels[color] /= f64::from(counts[color]) * neutral[color].max(0.00001);
            }
            let xyz = forward.map(|line| line[0] * channels[0] + line[1] * channels[1] + line[2] * channels[2]);
            let rgb = [
                3.1338561 * xyz[0] - 1.6168667 * xyz[1] - 0.4906146 * xyz[2],
                -0.9787684 * xyz[0] + 1.9161415 * xyz[1] + 0.0334540 * xyz[2],
                0.0719453 * xyz[0] - 0.2289914 * xyz[1] + 1.4052427 * xyz[2],
            ];
            for value in rgb {
                let value = value.max(0.0);
                let encoded = if value <= 0.0031308 { 12.92 * value } else { 1.055 * value.powf(1.0 / 2.4) - 0.055 };
                pixels.push((encoded.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    let mut image = DynamicImage::ImageRgb8(image::RgbImage::from_raw(width as u32, height as u32, pixels)?);
    image.apply_orientation(exif_orientation(raw.orientation.to_exif()).unwrap_or(Orientation::NoTransforms));
    let camera = [raw.camera.make, raw.camera.model].into_iter().flatten().collect::<Vec<_>>().join(" ");
    Some(preview(image, camera, REDUCED_SENSOR_SOURCE))
}

fn hasselblad_review_preview(bytes: &[u8]) -> Option<Preview> {
    let (image, camera) = hasselblad_embedded_preview(bytes, 1440)?;
    Some(preview(image, camera, EMBEDDED_SOURCE))
}

fn hasselblad_embedded_preview(bytes: &[u8], min_edge: u32) -> Option<(DynamicImage, String)> {
    use craft_tiff::{image::chunk_bytes, tags};

    let tiff = craft_tiff::Tiff::parse(bytes).ok()?;
    let ifd0 = tiff.ifds.first()?;
    let make = ifd0.string(tags::MAKE).unwrap_or_default();
    if !make.to_ascii_uppercase().starts_with("HASSELBLAD") {
        return None;
    }
    let candidates = tiff
        .all_ifds()
        .into_iter()
        .filter_map(|ifd| {
            let info = ifd.image().ok()?;
            if !matches!(info.compression, 6 | 7 | 34892)
                || !matches!(info.photometric, tags::photometric::RGB | tags::photometric::YCBCR)
                || info.samples_per_pixel != 3
                || !info.bits_per_sample.iter().all(|&bits| bits == 8)
                || info.planar != 1
                || info.sample_format != 1
            {
                return None;
            }
            let chunk = info.single_chunk(bytes.len() as u64)?;
            let jpeg = chunk_bytes(bytes, &chunk)?;
            jpeg.starts_with(&[0xff, 0xd8]).then_some((info.width, info.height, jpeg))
        })
        .collect::<Vec<_>>();
    let (largest_width, largest_height) = candidates
        .iter()
        .max_by_key(|(width, height, _)| u64::from(*width) * u64::from(*height))
        .map(|(width, height, _)| (*width, *height))?;
    let (_, _, jpeg) = candidates
        .into_iter()
        .filter(|(width, height, _)| {
            let edge = (*width).max(*height);
            let same_shape = u64::from(*width) * u64::from(largest_height);
            let expected = u64::from(*height) * u64::from(largest_width);
            edge >= min_edge && same_shape.abs_diff(expected).saturating_mul(100) <= same_shape
        })
        .min_by_key(|(width, height, _)| (*width).max(*height))?;
    let (mut image, jpeg_orientation) = read_jpeg(jpeg.to_vec())?;
    if image.width().max(image.height()) < min_edge {
        return None;
    }
    let model = ifd0.string(tags::MODEL);
    let camera = [Some(make.as_str()), model.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    let orientation = exif_orientation(ifd0.u16(tags::ORIENTATION).unwrap_or(1)).or(jpeg_orientation);
    image.apply_orientation(orientation.unwrap_or(Orientation::NoTransforms));
    Some((image, camera))
}

fn decode_raw(source: &RawSource) -> Result<Preview, String> {
    let decoder = try_raw(|| rawler::get_decoder(source));
    let params = RawDecodeParams::default();
    let metadata = decoder
        .as_ref()
        .ok()
        .and_then(|decoder| try_raw(|| decoder.raw_metadata(source, &params)).ok());
    let mut camera = metadata
        .as_ref()
        .map(|data| format!("{} {}", data.make, data.model))
        .unwrap_or_default();
    let mut orientation = metadata
        .as_ref()
        .and_then(|data| data.exif.orientation)
        .and_then(exif_orientation);
    let sensor = match &decoder {
        Ok(decoder) => try_raw(|| develop(&decoder.raw_image(source, &params, false)?)),
        Err(RawlerError::Unsupported {
            make, model, mode, ..
        }) if make == "SONY" && mode == "arw6" => {
            camera = format!("Sony {model}");
            try_raw(|| {
                let (image, raw_orientation) = decode_sony_arw6(source.buf(), make, model)?;
                orientation = raw_orientation;
                Ok(image)
            })
        }
        Err(error) => Err(error.to_string().into()),
    };
    let (mut image, decoded_from) = match sensor {
        Ok(image) => (image, SENSOR_SOURCE),
        Err(sensor_error) => {
            if let Some(preview) = dng_sensor_preview(source.buf()) {
                return Ok(preview);
            }
            let embedded = embedded_jpeg(source.buf()).or_else(|| {
                let decoder = decoder.as_ref().ok()?;
                try_raw(|| decoder.full_image(source, &params))
                    .ok()
                    .flatten()
                    .or_else(|| {
                        try_raw(|| decoder.preview_image(source, &params))
                            .ok()
                            .flatten()
                    })
                    .or_else(|| {
                        try_raw(|| decoder.thumbnail_image(source, &params))
                            .ok()
                            .flatten()
                    })
                    .map(|image| (image, None))
            });
            let (image, jpeg_orientation) = embedded.ok_or_else(|| {
                format!(
                    "RAW decoding failed: {sensor_error}. No readable embedded preview was found."
                )
            })?;
            orientation = orientation
                .or_else(|| craft_raw::orientation(source.buf()).and_then(exif_orientation))
                .or(jpeg_orientation);
            (image, EMBEDDED_SOURCE)
        }
    };
    image.apply_orientation(orientation.unwrap_or(Orientation::NoTransforms));
    Ok(preview(image, camera, decoded_from))
}

fn try_raw<T>(action: impl FnOnce() -> rawler::Result<T>) -> rawler::Result<T> {
    catch_unwind(AssertUnwindSafe(action))
        .unwrap_or_else(|_| Err("Sensor decoding is unavailable for this mode".into()))
}

fn decode_sony_arw6(
    bytes: &[u8],
    make: &str,
    model: &str,
) -> rawler::Result<(DynamicImage, Option<Orientation>)> {
    let mut limits = craft_raw::Limits::default();
    limits.max_samples = 75_000_000;
    let raw =
        craft_raw::decode_with(bytes, &limits).map_err(|error| format!("Sony ARW6: {error}"))?;
    if raw.format != craft_raw::RawFormat::Arw || raw.cpp != 1 {
        return Err("Expected a Sony Bayer RAW image".into());
    }
    let camera = rawler::global_loader()
        .get_cameras()
        .get(&(make.to_owned(), model.to_owned(), String::new()))
        .ok_or_else(|| format!("No color profile for {make} {model}"))?
        .clone();
    if raw
        .cfa
        .as_ref()
        .is_none_or(|cfa| cfa.name() != camera.cfa.name)
    {
        return Err("Sony ARW6 mosaic does not match the camera profile".into());
    }

    let orientation = exif_orientation(raw.orientation.to_exif());
    let [red, green, blue] = raw.wb_multipliers.unwrap_or([1.0; 3]);
    let black = BlackLevel::new(
        &raw.black
            .values
            .iter()
            .map(|level| *level as u32)
            .collect::<Vec<_>>(),
        raw.black.repeat_cols,
        raw.black.repeat_rows,
        1,
    );
    let white = WhiteLevel::new(vec![raw.white_at(0) as u32]);
    let craft_raw::RawData::U16(samples) = raw.data else {
        return Err("Expected integer Sony ARW6 sensor pixels".into());
    };
    let photometric = RawPhotometricInterpretation::Cfa(CFAConfig::new_from_camera(&camera));
    let mut image = RawImage::new_with_data(
        camera,
        RawImageData::Integer(samples),
        raw.width,
        raw.height,
        1,
        [red, green, blue, f32::NAN],
        photometric,
        Some(black),
        Some(white),
        false,
    );
    let active = raw.active_area;
    image.active_area = Some(Rect::new(
        Point::new(active.x, active.y),
        Dim2::new(active.width, active.height),
    ));
    let crop = raw.crop.clipped(active.width, active.height);
    if crop.width > 0 && crop.height > 0 {
        image.crop_area = Some(Rect::new(
            Point::new(active.x + crop.x, active.y + crop.y),
            Dim2::new(crop.width, crop.height),
        ));
    }
    Ok((develop(&image)?, orientation))
}

fn develop(raw: &RawImage) -> rawler::Result<DynamicImage> {
    RawDevelop::default()
        .develop_intermediate(raw)?
        .to_dynamic_image()
        .ok_or_else(|| "Could not develop sensor pixels".into())
}

fn embedded_jpeg(bytes: &[u8]) -> Option<(DynamicImage, Option<Orientation>)> {
    read_jpeg(craft_raw::embedded_jpeg_preview(bytes)?)
}

fn read_jpeg(jpeg: Vec<u8>) -> Option<(DynamicImage, Option<Orientation>)> {
    let reader = ImageReader::with_format(std::io::Cursor::new(jpeg), ImageFormat::Jpeg);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = image::ImageDecoder::orientation(&mut decoder).ok();
    Some((DynamicImage::from_decoder(decoder).ok()?, orientation))
}

fn exif_orientation(value: u16) -> Option<Orientation> {
    u8::try_from(value).ok().and_then(Orientation::from_exif)
}

fn preview(image: DynamicImage, camera: String, source: &'static str) -> Preview {
    let width = image.width();
    let height = image.height();
    let image = if width > 2400 || height > 2400 {
        image.thumbnail(2400, 2400)
    } else {
        image
    };
    Preview {
        image: image.to_rgba8(),
        width,
        height,
        camera,
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the Phase One IQ4 DNG sample"]
    fn phase_one_dng_uses_sensor_preview_when_thumbnail_is_small() {
        let path = Path::new("target/raw-samples/Phase-One-IQ4.dng");
        let source = RawSource::new(path).unwrap();
        let preview = dng_sensor_preview(source.buf()).unwrap();
        assert!(preview.image.width() >= 960);
        assert_eq!(preview.source, REDUCED_SENSOR_SOURCE);
        let result = decode(path, RenderMode::Review).unwrap();
        assert_eq!(result.source, REDUCED_SENSOR_SOURCE);
    }

    #[test]
    fn bounds_preview_size_and_preserves_source_dimensions() {
        let result = preview(
            DynamicImage::new_rgb8(3000, 100),
            "Sony".into(),
            "Full image",
        );
        assert_eq!((result.width, result.height), (3000, 100));
        assert_eq!(result.image.width(), 2400);
        assert!(result.image.height() <= 2400);
    }

    #[test]
    fn missing_file_returns_an_error() {
        assert!(decode(Path::new("does-not-exist.arw"), RenderMode::Review).is_err());
    }

    #[test]
    fn decodes_a_regular_photo_without_changing_the_original() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("photo.png");
        DynamicImage::new_rgb8(80, 60).save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        let result = decode(&path, RenderMode::Review).unwrap();
        assert_eq!((result.width, result.height), (80, 60));
        assert_eq!((result.image.width(), result.image.height()), (80, 60));
        assert_eq!(result.source, "Full image");
        assert_eq!(std::fs::read(&path).unwrap(), original);
    }

    #[test]
    fn malformed_raw_does_not_escape_as_a_panic() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("broken.arw");
        std::fs::write(&path, b"This is not a RAW photo").unwrap();
        assert!(decode(&path, RenderMode::Review).is_err());
    }

    #[test]
    fn embedded_jpeg_is_available_without_a_sensor_decoder() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(80, 60)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        let fields = [
            (256_u16, 4_u16, 80_u32),
            (257, 4, 60),
            (274, 3, 6),
            (513, 4, 74),
            (514, 4, jpeg.len() as u32),
        ];
        tiff.extend((fields.len() as u16).to_le_bytes());
        for (tag, kind, value) in fields {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(1_u32.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend(0_u32.to_le_bytes());
        tiff.extend(jpeg);
        let result = decode_raw(&RawSource::new_from_slice(&tiff)).unwrap();
        assert_eq!(result.source, EMBEDDED_SOURCE);
        assert_eq!((result.width, result.height), (60, 80));

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("embedded.arw");
        std::fs::write(&path, tiff).unwrap();
        let thumbnail = decode_thumbnail(&path).unwrap();
        assert_eq!(thumbnail.dimensions(), (72, 96));
    }

    #[test]
    fn review_uses_a_large_embedded_preview_when_no_full_size_copy_exists() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(1000, 750)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        let fields = [
            (256_u16, 4_u16, 1000_u32),
            (257, 4, 750),
            (274, 3, 1),
            (513, 4, 74),
            (514, 4, jpeg.len() as u32),
        ];
        tiff.extend((fields.len() as u16).to_le_bytes());
        for (tag, kind, value) in fields {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(1_u32.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend(0_u32.to_le_bytes());
        tiff.extend(jpeg);

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("preview.raf");
        std::fs::write(&path, tiff).unwrap();

        let result = decode(&path, RenderMode::Review).unwrap();
        assert_eq!(result.source, EMBEDDED_SOURCE);
        assert_eq!((result.width, result.height), (1000, 750));
    }

    #[test]
    fn review_accepts_a_small_embedded_preview_without_sensor_decoding() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(160, 120)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        let mut tiff = b"II\x2a\x00\x08\x00\x00\x00".to_vec();
        let fields = [
            (256_u16, 4_u16, 160_u32),
            (257, 4, 120),
            (274, 3, 1),
            (513, 4, 74),
            (514, 4, jpeg.len() as u32),
        ];
        tiff.extend((fields.len() as u16).to_le_bytes());
        for (tag, kind, value) in fields {
            tiff.extend(tag.to_le_bytes());
            tiff.extend(kind.to_le_bytes());
            tiff.extend(1_u32.to_le_bytes());
            tiff.extend(value.to_le_bytes());
        }
        tiff.extend(0_u32.to_le_bytes());
        tiff.extend(jpeg);

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("thumbnail.raf");
        std::fs::write(&path, tiff).unwrap();

        let result = decode(&path, RenderMode::Review).unwrap();
        assert_eq!(result.source, EMBEDDED_SOURCE);
        assert_eq!((result.width, result.height), (160, 120));
    }

    #[test]
    fn hasselblad_review_uses_its_embedded_jpeg_preview_directly() {
        use craft_tiff::{ByteOrder, ImageData, TiffWriter, Value, tags};

        let mut jpeg = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgb8(1440, 1080)
            .write_to(&mut jpeg, ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        let mut ifd = craft_tiff::IfdBuilder::new();
        ifd.set(tags::IMAGE_WIDTH, Value::Long(vec![1440]));
        ifd.set(tags::IMAGE_LENGTH, Value::Long(vec![1080]));
        ifd.set(tags::BITS_PER_SAMPLE, Value::Short(vec![8, 8, 8]));
        ifd.set(tags::SAMPLES_PER_PIXEL, Value::Short(vec![3]));
        ifd.set(tags::MAKE, Value::Ascii("Hasselblad".into()));
        ifd.set(tags::MODEL, Value::Ascii("X2D".into()));
        ifd.set(tags::PHOTOMETRIC, Value::Short(vec![tags::photometric::YCBCR]));
        ifd.set(tags::COMPRESSION, Value::Short(vec![tags::compression::JPEG]));
        ifd.set(tags::PLANAR_CONFIGURATION, Value::Short(vec![1]));
        ifd.set_image(ImageData::Strips { rows_per_strip: 1080, strips: vec![jpeg] });
        let bytes = TiffWriter::new(ByteOrder::Little, false)
            .write(&[ifd])
            .unwrap();

        let result = review_preview_from_bytes(&bytes).unwrap();
        assert_eq!(result.source, EMBEDDED_SOURCE);
        assert_eq!(result.camera, "Hasselblad X2D");
        assert_eq!((result.width, result.height), (1440, 1080));
        assert!(embedded_thumbnail_from_bytes(&bytes).is_some());
    }

    #[test]
    #[ignore = "requires the public Sony A7 V sample files"]
    fn sony_a7v_compression_modes_decode_sensor_pixels() {
        let root = std::env::var_os("STILLROOM_RAW_SAMPLES").expect("set STILLROOM_RAW_SAMPLES");
        for (sample, dimensions) in [
            ("a7v-compressed.arw", (7008, 4672)),
            ("a7v-compressed-hq.arw", (7008, 4672)),
            ("a7v-apsc-compressed.arw", (4608, 3072)),
            ("a7v-apsc-hq.arw", (4608, 3072)),
            ("a7v-lossless.arw", (7008, 4672)),
            ("a7v-apsc-lossless.arw", (4608, 3072)),
        ] {
            let path = Path::new(&root).join(sample);
            let thumbnail = decode_thumbnail(&path).unwrap();
            assert_eq!(thumbnail.width().max(thumbnail.height()), THUMBNAIL_EDGE);
            let first = thumbnail.get_pixel(0, 0);
            assert!(thumbnail.pixels().any(|pixel| pixel != first), "{sample}");
            let fast = decode(&path, RenderMode::Review).unwrap();
            assert_eq!(fast.source, EMBEDDED_SOURCE, "{sample}");
            assert!(fast.camera.contains("ILCE-7M5"), "{sample}");
            assert!(fast.image.width() >= 960, "{sample}");
            let result = decode(&path, RenderMode::Sensor).unwrap_or_else(|error| panic!("{sample}: {error}"));
            assert_eq!(result.source, SENSOR_SOURCE, "{sample}");
            assert_eq!(result.camera, "Sony ILCE-7M5", "{sample}");
            assert_eq!((result.width, result.height), dimensions, "{sample}");
            let mut pixels = result.image.pixels();
            let first = pixels.next().unwrap();
            assert!(pixels.any(|pixel| pixel != first), "{sample} is flat");
        }
    }
}
