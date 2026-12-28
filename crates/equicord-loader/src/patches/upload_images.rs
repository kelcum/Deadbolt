use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageEncoder, ImageFormat, ImageReader, Limits};
use serde_json::{Value, json};

use crate::api::settings_model;
use crate::log;
use crate::plugins::natives;

const MOST_BYTES: u64 = 512 << 20;

static LIMIT: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(super) struct Batch {
    stripped: usize,
    messages: Vec<(String, &'static str)>,
}

impl Batch {
    pub(super) fn announce(self) {
        let stripped = match self.stripped {
            0 => None,
            1 => Some("Removed hidden photo info from 1 image.".to_owned()),
            count => Some(format!("Removed hidden photo info from {count} images.")),
        };
        for (text, variant) in stripped.map(|text| (text, "success")).into_iter().chain(self.messages) {
            let _ = natives::call("showToast", &json!([text, variant]));
        }
    }
}

pub(super) fn register() {
    natives::register("setImageUploadLimit", |args| {
        LIMIT.store(args[0].as_u64().unwrap_or(0), Ordering::Relaxed);
        Ok(Value::Bool(true))
    });
}

fn enabled(plugin: &str) -> bool {
    settings_model::get_or(&format!("plugins.{plugin}.enabled"), false)
}

fn toasts(plugin: &str) -> bool {
    settings_model::get_or(&format!("plugins.{plugin}.showToast"), true)
}

pub(super) fn active() -> bool {
    enabled("StripImageMetadata") || enabled("ImageAutoCompress") && LIMIT.load(Ordering::Relaxed) > 0
}

pub(super) fn prepare(path: &Path, into: &Path, batch: &mut Batch) -> std::io::Result<Option<PathBuf>> {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Ok(None);
    };
    let (_, extension) = name.rsplit_once('.').unwrap_or((name, ""));
    if !["jpg", "jpeg", "jfif", "pjpeg", "pjp", "png", "apng", "webp", "bmp"]
        .contains(&extension.to_ascii_lowercase().as_str())
    {
        return Ok(None);
    }
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() || metadata.len() > MOST_BYTES {
        return Ok(None);
    }
    let Some((name, data)) = clean(name, std::fs::read(path)?, batch) else {
        return Ok(None);
    };
    std::fs::create_dir_all(into)?;
    let target = into.join(name);
    std::fs::write(&target, data)?;
    Ok(Some(target))
}

pub(super) fn clean(name: &str, mut data: Vec<u8>, batch: &mut Batch) -> Option<(String, Vec<u8>)> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let full = data.len() as u64;
    let mut name = name.to_owned();
    let mut changed = false;
    if enabled("StripImageMetadata") {
        match strip(&data) {
            Ok(Some(clean)) => {
                data = clean;
                changed = true;
                batch.stripped += usize::from(toasts("StripImageMetadata"));
            }
            Ok(None) => {}
            Err(err) => {
                log(&format!("StripImageMetadata: an image was left as it is: {err}"));
                let text = format!(
                    "Couldn't remove hidden photo info from {name}. It can still hold details like your location."
                );
                batch.messages.push((text, "critical"));
            }
        }
    }
    let limit = LIMIT.load(Ordering::Relaxed);
    if enabled("ImageAutoCompress") && limit > 0 && data.len() as u64 > limit {
        let toast = toasts("ImageAutoCompress");
        match shrink(&data, limit) {
            Ok(Some((small, extension))) => {
                if toast {
                    let megabytes = |bytes: u64| format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0);
                    let text = format!(
                        "Shrunk {name} from {} to {} so it fits.",
                        megabytes(full),
                        megabytes(small.len() as u64)
                    );
                    batch.messages.push((text, "success"));
                }
                name = format!("{stem}.{extension}");
                data = small;
                changed = true;
            }
            result => {
                if let Err(err) = result {
                    log(&format!("ImageAutoCompress: an image could not be shrunk: {err}"));
                }
                if toast {
                    let text = format!("Couldn't shrink {name} enough to fit your upload limit.");
                    batch.messages.push((text, "critical"));
                }
            }
        }
    }
    changed.then_some((name, data))
}

fn shrink(data: &[u8], limit: u64) -> image::ImageResult<Option<(Vec<u8>, &'static str)>> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let format = reader.format();
    let animated = match format {
        Some(ImageFormat::Png) => memchr::memmem::find(data, b"acTL").is_some(),
        Some(ImageFormat::WebP) => memchr::memmem::find(data, b"ANIM").is_some(),
        Some(ImageFormat::Jpeg | ImageFormat::Bmp) => false,
        _ => return Ok(None),
    };
    if animated {
        return Ok(None);
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(512 << 20);
    reader.limits(limits);
    let mut decoder = reader.into_decoder()?;
    let orientation = decoder.orientation()?;
    let mut profile = decoder.icc_profile()?;
    let space = profile.as_deref().and_then(|profile| profile.get(16..20));
    if space == Some(b"CMYK") {
        return Ok(None);
    }
    if space != Some(b"RGB ") {
        profile = None;
    }
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    let jpeg = matches!(format, Some(ImageFormat::Jpeg | ImageFormat::Bmp))
        || !image.color().has_alpha()
        || image.to_rgba8().pixels().all(|pixel| pixel.0[3] == 255);
    let image = if jpeg {
        DynamicImage::ImageRgb8(image.into_rgb8())
    } else {
        DynamicImage::ImageRgba8(image.into_rgba8())
    };
    let mut scale = 1.0_f64;
    for attempt in 0..12 {
        let side = |length: u32| (f64::from(length) * scale).round().max(1.0) as u32;
        let resized;
        let frame = if scale < 1.0 {
            resized = image.resize_exact(side(image.width()), side(image.height()), FilterType::Triangle);
            &resized
        } else {
            &image
        };
        let mut out = Vec::new();
        if jpeg {
            let mut encoder = JpegEncoder::new_with_quality(&mut out, if attempt == 0 { 92 } else { 82 });
            if let Some(profile) = &profile {
                let _ = encoder.set_icc_profile(profile.clone());
            }
            frame.write_with_encoder(encoder)?;
        } else {
            let mut encoder = WebPEncoder::new_lossless(&mut out);
            if let Some(profile) = &profile {
                let _ = encoder.set_icc_profile(profile.clone());
            }
            frame.write_with_encoder(encoder)?;
        }
        if out.len() as u64 <= limit {
            return Ok(Some((out, if jpeg { "jpg" } else { "webp" })));
        }
        if attempt > 0 {
            scale *= 0.75;
        }
    }
    Ok(None)
}

type Stripped = Result<Option<Vec<u8>>, &'static str>;

fn strip(data: &[u8]) -> Stripped {
    if data.starts_with(&[0xff, 0xd8]) {
        strip_jpeg(data)
    } else if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        strip_png(data)
    } else if data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP") {
        strip_webp(data)
    } else {
        Ok(None)
    }
}

fn orientation(tiff: &[u8]) -> u8 {
    let little = tiff.starts_with(b"II");
    let short = |at: usize| {
        let bytes = tiff.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let found = || {
        let bytes = tiff.get(4..8)?.try_into().ok()?;
        let ifd = if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        } as usize;
        (0..usize::from(short(ifd)?))
            .map(|entry| ifd + 2 + entry * 12)
            .find(|&entry| short(entry) == Some(0x0112))
            .and_then(|entry| short(entry + 8))
    };
    match found() {
        Some(value @ 2..=8) => value as u8,
        _ => 1,
    }
}

fn orientation_tiff(value: u8) -> [u8; 26] {
    [
        0x4d, 0x4d, 0, 0x2a, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, 0, value, 0, 0, 0, 0, 0, 0,
    ]
}

fn strip_jpeg(data: &[u8]) -> Stripped {
    let mut out = data[..2].to_vec();
    let mut removed = false;
    let mut pos = 2;
    loop {
        let Some(&[0xff, marker]) = data.get(pos..pos + 2) else {
            return Err("the JPEG is damaged");
        };
        if marker == 0xff {
            pos += 1;
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let Some(&[high, low]) = data.get(pos + 2..pos + 4) else {
            return Err("the JPEG is cut short");
        };
        let end = pos + 2 + usize::from(u16::from_be_bytes([high, low]));
        let Some(segment) = data.get(pos..end).filter(|segment| segment.len() >= 4) else {
            return Err("the JPEG is cut short");
        };
        let body = &segment[4..];
        let private = marker == 0xfe
            || (0xe1..=0xef).contains(&marker)
                && marker != 0xee
                && !(marker == 0xe2 && body.starts_with(b"ICC_PROFILE"));
        if private {
            removed = true;
            let turned = body.strip_prefix(b"Exif\0\0").map_or(1, orientation);
            if marker == 0xe1 && turned > 1 {
                out.extend(b"\xff\xe1\0\x22Exif\0\0");
                out.extend(orientation_tiff(turned));
            }
        } else {
            out.extend(segment);
        }
        pos = end;
    }
    out.extend(&data[pos..]);
    Ok(removed.then_some(out))
}

fn strip_png(data: &[u8]) -> Stripped {
    let mut out = data[..8].to_vec();
    let mut removed = false;
    let mut pos = 8;
    loop {
        let Some(&[a, b, c, d, ref kind @ ..]) = data.get(pos..pos + 8) else {
            return Err("the PNG is cut short");
        };
        let end = pos + 12 + u32::from_be_bytes([a, b, c, d]) as usize;
        let Some(chunk) = data.get(pos..end) else {
            return Err("the PNG is cut short");
        };
        if matches!(kind, b"tEXt" | b"zTXt" | b"iTXt" | b"eXIf" | b"tIME") {
            removed = true;
            let turned = if kind == b"eXIf" {
                orientation(&chunk[8..chunk.len() - 4])
            } else {
                1
            };
            if turned > 1 {
                let mut body = b"eXIf".to_vec();
                body.extend(orientation_tiff(turned));
                out.extend(26_u32.to_be_bytes());
                out.extend(&body);
                out.extend(super::auto_zipper::crc32(0, &body).to_be_bytes());
            }
        } else {
            out.extend(chunk);
        }
        if kind == b"IEND" {
            return Ok(removed.then_some(out));
        }
        pos = end;
    }
}

fn strip_webp(data: &[u8]) -> Stripped {
    let mut out = data[..12].to_vec();
    let mut removed = false;
    let mut flags = None;
    let mut pos = 12;
    while pos < data.len() {
        let Some(&[ref kind @ .., a, b, c, d]) = data.get(pos..pos + 8) else {
            return Err("the WebP is cut short");
        };
        let size = u32::from_le_bytes([a, b, c, d]) as usize;
        let Some(chunk) = data.get(pos..pos + 8 + size + (size & 1)) else {
            return Err("the WebP is cut short");
        };
        match kind {
            b"EXIF" => {
                removed = true;
                let exif = &chunk[8..8 + size];
                let turned = orientation(exif.strip_prefix(b"Exif\0\0").unwrap_or(exif));
                if let Some(at) = flags
                    && turned > 1
                {
                    out[at] |= 0x08;
                    out.extend(b"EXIF\x1a\0\0\0");
                    out.extend(orientation_tiff(turned));
                }
            }
            b"XMP " => removed = true,
            b"VP8X" if size >= 10 => {
                let at = out.len() + 8;
                out.extend(chunk);
                out[at] &= !0x0c;
                flags = Some(at);
            }
            _ => out.extend(chunk),
        }
        pos += chunk.len();
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    Ok(removed.then_some(out))
}
