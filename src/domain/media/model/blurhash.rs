//! Blurhash: computed once from a picture when it is sent, decoded on this device into the tiny
//! placeholder rows carry (`placeholderDataUrl`), so no UI kit ships a decoder of its own.

use base64::Engine as _;

use crate::domain::content::Elem;
use crate::domain::content::model::message_elem::ImageInfoElem;
use crate::domain::media::ImageVariantPolicy;

/// Long edge of the placeholder decoded from a blurhash. A blurhash holds 4x3 waves; more pixels
/// only make the data URL longer, and kits draw it stretched and smoothed.
pub const PLACEHOLDER_EDGE: u32 = 16;

const BASE83: &[u8; 83] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

/// The blurhash of `rgb` (packed RGB8, `width * height * 3` bytes) with
/// [`ImageVariantPolicy::BLURHASH_COMPONENTS`]; empty when the pixels do not match the size.
pub fn blurhash(width: u32, height: u32, rgb: &[u8]) -> String {
    let (components_x, components_y) = ImageVariantPolicy::BLURHASH_COMPONENTS;
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || rgb.len() != w * h * 3 {
        return String::new();
    }
    let linear: Vec<f32> = rgb.iter().map(|&value| srgb_to_linear(value)).collect();
    let mut factors = Vec::with_capacity((components_x * components_y) as usize);
    for y in 0..components_y {
        for x in 0..components_x {
            let normalisation = if x == 0 && y == 0 { 1.0 } else { 2.0 };
            let mut sum = [0f32; 3];
            for j in 0..h {
                let basis_y = (std::f32::consts::PI * y as f32 * j as f32 / h as f32).cos();
                for i in 0..w {
                    let basis = normalisation
                        * (std::f32::consts::PI * x as f32 * i as f32 / w as f32).cos()
                        * basis_y;
                    let pixel = &linear[(j * w + i) * 3..][..3];
                    for (channel, value) in sum.iter_mut().zip(pixel) {
                        *channel += basis * value;
                    }
                }
            }
            let scale = 1.0 / (w * h) as f32;
            factors.push(sum.map(|channel| channel * scale));
        }
    }
    let (dc, ac) = factors
        .split_first()
        .map_or((&[0f32; 3], &[][..]), |(dc, ac)| (dc, ac));
    let mut hash = String::with_capacity(4 + 2 * factors.len());
    push_base83(&mut hash, (components_x - 1) + (components_y - 1) * 9, 1);
    let maximum = if ac.is_empty() {
        push_base83(&mut hash, 0, 1);
        1.0
    } else {
        let actual = ac
            .iter()
            .flatten()
            .fold(0f32, |max, value| max.max(value.abs()));
        let quantised = ((actual * 166.0 - 0.5).floor()).clamp(0.0, 82.0) as u32;
        push_base83(&mut hash, quantised, 1);
        (quantised + 1) as f32 / 166.0
    };
    let dc_value = dc.iter().fold(0u32, |value, &channel| {
        (value << 8) | linear_to_srgb(channel)
    });
    push_base83(&mut hash, dc_value, 4);
    for factor in ac {
        let quantise = |channel: f32| {
            let scaled = channel / maximum;
            (scaled.signum() * scaled.abs().sqrt() * 9.0 + 9.5)
                .floor()
                .clamp(0.0, 18.0) as u32
        };
        push_base83(
            &mut hash,
            quantise(factor[0]) * 19 * 19 + quantise(factor[1]) * 19 + quantise(factor[2]),
            2,
        );
    }
    hash
}

/// The packed RGB8 pixels of `hash` at `width` x `height`; `None` for a malformed hash.
pub fn decode_blurhash(hash: &str, width: u32, height: u32) -> Option<Vec<u8>> {
    let digits = hash.as_bytes();
    let size = decode_base83(digits.get(..1)?)?;
    let (components_x, components_y) = (size % 9 + 1, size / 9 + 1);
    let count = (components_x * components_y) as usize;
    if digits.len() != 4 + 2 * count || width == 0 || height == 0 {
        return None;
    }
    let maximum = (decode_base83(&digits[1..2])? + 1) as f32 / 166.0;
    let dc = decode_base83(&digits[2..6])?;
    let mut colors = Vec::with_capacity(count);
    colors.push([16, 8, 0].map(|shift| srgb_to_linear(((dc >> shift) & 0xFF) as u8)));
    for index in 1..count {
        let value = decode_base83(&digits[4 + index * 2..6 + index * 2])?;
        colors.push(
            [value / (19 * 19), value / 19 % 19, value % 19].map(|quantised| {
                let unit = (quantised as f32 - 9.0) / 9.0;
                unit.signum() * unit * unit * maximum
            }),
        );
    }
    let (w, h) = (width as usize, height as usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            let mut pixel = [0f32; 3];
            for j in 0..components_y as usize {
                let basis_y = (std::f32::consts::PI * y as f32 * j as f32 / h as f32).cos();
                for i in 0..components_x as usize {
                    let basis =
                        (std::f32::consts::PI * x as f32 * i as f32 / w as f32).cos() * basis_y;
                    let color = colors[i + j * components_x as usize];
                    for (channel, value) in pixel.iter_mut().zip(color) {
                        *channel += value * basis;
                    }
                }
            }
            rgb.extend(pixel.map(|channel| linear_to_srgb(channel) as u8));
        }
    }
    Some(rgb)
}

/// A `data:image/bmp;base64,…` URL of `hash` decoded at [`PLACEHOLDER_EDGE`] on the long edge,
/// shaped like the picture (`width` x `height`, 4:3 when unknown); `None` for a malformed hash.
pub fn blurhash_placeholder(hash: &str, width: i32, height: i32) -> Option<String> {
    let (width, height) = match (u32::try_from(width), u32::try_from(height)) {
        (Ok(width), Ok(height)) if width > 0 && height > 0 => (width, height),
        _ => (4, 3),
    };
    // Small pictures are scaled up to the edge too: the placeholder is drawn stretched anyway.
    let side = |length: u32| {
        let scaled = u64::from(length) * u64::from(PLACEHOLDER_EDGE) / u64::from(width.max(height));
        u32::try_from(scaled)
            .unwrap_or(PLACEHOLDER_EDGE)
            .clamp(1, PLACEHOLDER_EDGE)
    };
    let (w, h) = (side(width), side(height));
    let rgb = decode_blurhash(hash, w, h)?;
    Some(format!(
        "data:image/bmp;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bmp(w, h, &rgb))
    ))
}

/// A 24-bit BMP: every platform's image decoder reads it, and it needs no codec here.
fn bmp(width: u32, height: u32, rgb: &[u8]) -> Vec<u8> {
    let row = (width * 3).div_ceil(4) * 4;
    let pixels = row * height;
    let mut file = Vec::with_capacity(54 + pixels as usize);
    file.extend(b"BM");
    file.extend((54 + pixels).to_le_bytes());
    file.extend([0; 4]);
    file.extend(54u32.to_le_bytes());
    file.extend(40u32.to_le_bytes());
    file.extend(width.to_le_bytes());
    // Negative height: rows run top to bottom.
    file.extend((-(height as i32)).to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(24u16.to_le_bytes());
    file.extend([0; 4]);
    file.extend(pixels.to_le_bytes());
    file.extend([0; 16]);
    for line in rgb.chunks(width as usize * 3) {
        file.extend(
            line.chunks(3)
                .flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]),
        );
        file.extend(std::iter::repeat_n(0, (row - width * 3) as usize));
    }
    file
}

/// Fills `placeholder_data_url` on every picture of `content` that has a blurhash: picture and
/// thumbnail, album pictures, a video's cover, and the same inside a forwarded record's items.
pub fn fill_picture_placeholders(content: &mut Elem) {
    fn fill(info: &mut ImageInfoElem) {
        if !info.blurhash.is_empty() {
            info.placeholder_data_url =
                blurhash_placeholder(&info.blurhash, info.width, info.height);
        }
    }
    match content {
        Elem::Image(image) => image
            .source
            .iter_mut()
            .chain(image.thumbnail.iter_mut())
            .for_each(fill),
        Elem::ImageGroup(album) => album
            .images
            .iter_mut()
            .chain(
                album
                    .thumbnails
                    .iter_mut()
                    .map(|entry| &mut entry.thumbnail),
            )
            .for_each(fill),
        Elem::Video(video) => video.cover.iter_mut().for_each(fill),
        Elem::Forward(forward) => forward
            .items
            .iter_mut()
            .filter_map(|item| item.content.as_deref_mut())
            .for_each(fill_picture_placeholders),
        _ => {}
    }
}

fn decode_base83(digits: &[u8]) -> Option<u32> {
    digits.iter().try_fold(0u32, |value, digit| {
        let index = BASE83.iter().position(|candidate| candidate == digit)?;
        Some(value * 83 + index as u32)
    })
}

fn push_base83(hash: &mut String, value: u32, length: u32) {
    for digit in (0..length).rev() {
        let index = (value / 83u32.pow(digit)) % 83;
        hash.push(char::from(BASE83[index as usize]));
    }
}

fn srgb_to_linear(value: u8) -> f32 {
    let value = f32::from(value) / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f32) -> u32 {
    let value = value.clamp(0.0, 1.0);
    let srgb = if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0 + 0.5) as u32
}

#[cfg(test)]
#[path = "../../../../tests/unit/domain/media/model/blurhash/tests.rs"]
mod tests;
