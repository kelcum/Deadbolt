use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::{
    AnimationDecoder, Delay, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage, imageops,
};
use rquickjs::{Array, Ctx, Exception, Object, TypedArray};

const PIXELS: usize = 4096 * 4096;
const FRAMES: usize = 120;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub struct Slot;

impl Drop for Slot {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

pub enum Output {
    Frames(Vec<Frame>),
    Bytes(Vec<u8>),
}

pub enum Job {
    Decode(Vec<u8>),
    Canvas(u32, u32, Vec<(RgbaImage, i32, i32, u32, u32)>),
    Gif(Vec<Frame>),
    Png(RgbaImage),
}

fn size(width: u32, height: u32) -> Result<usize, &'static str> {
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
        return Err("Image dimensions must be between 1 and 4096 pixels.");
    }
    Ok(width as usize * height as usize)
}

fn copy(ctx: &Ctx<'_>, bytes: TypedArray<'_, u8>, limit: usize) -> rquickjs::Result<Vec<u8>> {
    // SAFETY: copy the buffer before calling back into QuickJS.
    let data = unsafe { bytes.as_bytes() }.unwrap_or_default();
    if data.is_empty() || data.len() > limit {
        return Err(Exception::throw_range(ctx, "Invalid image buffer length."));
    }
    Ok(data.to_vec())
}

impl Job {
    pub fn read<'js>(
        ctx: &Ctx<'js>,
        op: &str,
        args: Array<'js>,
        width: u32,
        height: u32,
    ) -> rquickjs::Result<(Slot, Self)> {
        let invalid = |message: &str| Exception::throw_range(ctx, message);
        ACTIVE
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 2).then_some(n + 1))
            .map_err(|_| invalid("Two image jobs are already running."))?;
        let slot = Slot;
        if op == "decode" {
            return Ok((slot, Self::Decode(copy(ctx, args.get(0)?, 8 << 20)?)));
        }
        let count = args.len();
        if count > FRAMES || (op != "canvas" && count == 0) {
            return Err(invalid("Expected up to 120 frames."));
        }
        let mut pixels = 0;
        let mut drawn = 0;
        let mut layers = Vec::new();
        let mut frames = Vec::new();
        if op == "canvas" {
            size(width, height).map_err(invalid)?;
        }
        for i in 0..count {
            let item: Object = args.get(i)?;
            let source: Object = if op == "canvas" {
                item.get("image")?
            } else {
                item.clone()
            };
            let w = source.get("width")?;
            let h = source.get("height")?;
            let area = size(w, h).map_err(invalid)?;
            pixels += area;
            if pixels > PIXELS {
                return Err(invalid("Too many input pixels."));
            }
            let data = copy(ctx, source.get("data")?, area * 4)?;
            let image = RgbaImage::from_raw(w, h, data).ok_or_else(|| invalid("Expected RGBA pixels."))?;
            match op {
                "png" => return Ok((slot, Self::Png(image))),
                "gif" => {
                    if (w, h) != (width, height) {
                        return Err(invalid("GIF frame sizes must match."));
                    }
                    let delay: u32 = item.get("delay")?;
                    if delay > 655350 {
                        return Err(invalid("GIF delay exceeds 655350 ms."));
                    }
                    frames.push(Frame::from_parts(
                        image,
                        0,
                        0,
                        Delay::from_numer_denom_ms((delay + 5) / 10 * 10, 1),
                    ));
                }
                "canvas" => {
                    let dw = item.get("width")?;
                    let dh = item.get("height")?;
                    drawn += size(dw, dh).map_err(invalid)?;
                    if drawn > PIXELS {
                        return Err(invalid("Too many canvas pixels."));
                    }
                    layers.push((image, item.get("x")?, item.get("y")?, dw, dh));
                }
                _ => return Err(invalid("Unknown image operation.")),
            }
        }
        Ok((
            slot,
            if op == "canvas" {
                Self::Canvas(width, height, layers)
            } else {
                Self::Gif(frames)
            },
        ))
    }

    pub fn run(self) -> Result<Output, Box<dyn std::error::Error>> {
        let mut bytes = Vec::new();
        match self {
            Self::Decode(data) => {
                let mut limits = Limits::default();
                limits.max_image_width = Some(4096);
                limits.max_image_height = Some(4096);
                limits.max_alloc = Some(64 << 20);
                let mut reader = ImageReader::new(Cursor::new(&data)).with_guessed_format()?;
                if reader.format() == Some(ImageFormat::Gif) {
                    let mut decoder = GifDecoder::new(Cursor::new(data))?;
                    decoder.set_limits(limits)?;
                    let (w, h) = decoder.dimensions();
                    let max = FRAMES.min(PIXELS / size(w, h)?);
                    let mut frames = Vec::new();
                    for frame in decoder.into_frames() {
                        if frames.len() == max {
                            return Err("GIF exceeds the frame or pixel limit.".into());
                        }
                        frames.push(frame?);
                    }
                    if frames.is_empty() {
                        return Err("GIF has no frames.".into());
                    }
                    return Ok(Output::Frames(frames));
                }
                reader.limits(limits);
                let image = reader.decode()?.into_rgba8();
                return Ok(Output::Frames(vec![Frame::new(image)]));
            }
            Self::Canvas(width, height, layers) => {
                let mut canvas = RgbaImage::new(width, height);
                for (image, x, y, w, h) in layers {
                    let image = if image.dimensions() == (w, h) {
                        image
                    } else {
                        RgbaImage::from_fn(w, h, |x, y| {
                            *image.get_pixel(
                                (2 * x + 1) * image.width() / (2 * w),
                                (2 * y + 1) * image.height() / (2 * h),
                            )
                        })
                    };
                    imageops::overlay(&mut canvas, &image, x.into(), y.into());
                }
                return Ok(Output::Frames(vec![Frame::new(canvas)]));
            }
            Self::Gif(frames) => {
                let mut encoder = GifEncoder::new_with_speed(&mut bytes, 20);
                encoder.set_repeat(Repeat::Infinite)?;
                encoder.encode_frames(frames)?;
            }
            Self::Png(image) => {
                DynamicImage::ImageRgba8(image).write_to(&mut Cursor::new(&mut bytes), ImageFormat::Png)?
            }
        }
        Ok(Output::Bytes(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_and_webp_decode_to_rgba() {
        for format in [ImageFormat::Jpeg, ImageFormat::WebP] {
            let mut bytes = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(2, 1).write_to(&mut bytes, format).unwrap();
            let Output::Frames(frames) = Job::Decode(bytes.into_inner()).run().unwrap() else {
                panic!()
            };
            assert_eq!(frames[0].buffer().as_raw(), &[0, 0, 0, 255, 0, 0, 0, 255]);
        }
    }

    #[test]
    fn a_gif_with_an_oversized_logical_screen_is_refused() {
        let Output::Bytes(mut bytes) = Job::Gif(vec![Frame::new(RgbaImage::new(1, 1))]).run().unwrap() else {
            panic!()
        };
        bytes[6..8].copy_from_slice(&4097u16.to_le_bytes());
        assert!(Job::Decode(bytes).run().is_err());
    }

    #[test]
    fn a_gif_past_the_frame_limit_is_refused_instead_of_truncated() {
        let Output::Bytes(bytes) = Job::Gif(vec![Frame::new(RgbaImage::new(1, 1)); 121]).run().unwrap() else {
            panic!()
        };
        assert!(Job::Decode(bytes).run().is_err());
    }
}
