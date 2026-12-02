use crate::library::is_raw;
use image::{DynamicImage, ImageFormat, ImageReader, metadata::Orientation};
use rawler::{
    RawImage, RawImageData, RawlerError,
    decoders::RawDecodeParams,
    imgop::{Dim2, Point, Rect, develop::RawDevelop},
    rawimage::{BlackLevel, CFAConfig, RawPhotometricInterpretation, WhiteLevel},
    rawsource::RawSource,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

const SENSOR_SOURCE: &str = "RAW sensor · sRGB";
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
            let source = RawSource::new(path).ok()?;
            match catch_unwind(AssertUnwindSafe(|| embedded_thumbnail(&source))) {
                Ok(Some(image)) => image,
                _ => DynamicImage::ImageRgba8(decode_raw(&source).ok()?.image),
            }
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
    let (mut image, orientation) = if let Some((image, orientation)) =
        craft_raw::embedded_jpeg_preview_covering(bytes, THUMBNAIL_EDGE).and_then(read_jpeg)
    {
        (image, orientation)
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

fn read_image(path: &Path) -> Result<DynamicImage, String> {
    let reader = ImageReader::open(path).map_err(|error| error.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|error| error.to_string())?;
    let orientation =
        image::ImageDecoder::orientation(&mut decoder).unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn decode_inner(path: &Path, mode: RenderMode) -> Result<Preview, String> {
    if !is_raw(path) {
        return Ok(preview(read_image(path)?, String::new(), "Full image"));
    }
    let source = RawSource::new(path).map_err(|error| error.to_string())?;
    if mode == RenderMode::Review
        && let Ok(Some(preview)) = catch_unwind(AssertUnwindSafe(|| review_preview(&source)))
    {
        return Ok(preview);
    }
    decode_raw(&source)
}

fn review_preview(source: &RawSource) -> Option<Preview> {
    let bytes = source.buf();
    let jpeg = craft_raw::embedded_jpeg_preview_covering(bytes, 1440)?;
    let (mut image, jpeg_orientation) = read_jpeg(jpeg)?;
    if image.width().max(image.height()) < 960 {
        return None;
    }
    let (camera, orientation) = if let Ok(info) = craft_raw::probe_info(bytes) {
        let camera = [info.camera.make, info.camera.model]
            .into_iter().flatten().collect::<Vec<_>>().join(" ");
        (camera, exif_orientation(info.orientation.to_exif()))
    } else {
        let metadata = try_raw(|| rawler::get_decoder(source)?.raw_metadata(source, &RawDecodeParams::default())).ok();
        let orientation = metadata.as_ref().and_then(|data| data.exif.orientation).and_then(exif_orientation)
            .or_else(|| craft_raw::orientation(bytes).and_then(exif_orientation));
        (metadata.map(|data| format!("{} {}", data.make, data.model)).unwrap_or_default(), orientation)
    };
    image.apply_orientation(orientation.or(jpeg_orientation).unwrap_or(Orientation::NoTransforms));
    Some(preview(image, camera, EMBEDDED_SOURCE))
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
