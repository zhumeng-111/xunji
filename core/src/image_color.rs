use std::path::Path;

use anyhow::{Context, Result};
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, RgbaImage};

pub const COLOR_NAMES: [&str; 12] = [
    "red", "orange", "yellow", "green", "cyan", "blue", "purple", "pink", "brown", "white",
    "gray", "black",
];

const QUERY_COLORS: &[(&str, &str)] = &[
    ("红", "red"),
    ("橙", "orange"),
    ("黄", "yellow"),
    ("绿", "green"),
    ("青", "cyan"),
    ("蓝", "blue"),
    ("紫", "purple"),
    ("粉", "pink"),
    ("棕", "brown"),
    ("褐", "brown"),
    ("白", "white"),
    ("灰", "gray"),
    ("黑", "black"),
];

pub fn color_index(name: &str) -> Option<usize> {
    COLOR_NAMES.iter().position(|item| *item == name)
}

pub fn border_profile_file(path: &Path) -> Result<Vec<f32>> {
    let image = ImageReader::open(path)
        .with_context(|| format!("打开图片失败：{}", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("无法判断图片格式：{}", path.display()))?
        .decode()
        .with_context(|| format!("解码图片失败：{}", path.display()))?;
    Ok(border_profile(&image))
}

pub fn border_profile(image: &DynamicImage) -> Vec<f32> {
    let rgba = flatten_on_white(&image.to_rgba8());
    let (width, height) = rgba.dimensions();
    let longest = width.max(height);
    let rgba = if longest > 512 {
        let scale = 512.0 / longest as f32;
        let new_width = ((width as f32 * scale).round() as u32).max(1);
        let new_height = ((height as f32 * scale).round() as u32).max(1);
        image::imageops::resize(&rgba, new_width, new_height, FilterType::Triangle)
    } else {
        rgba
    };
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return vec![0.0; COLOR_NAMES.len()];
    }
    let border = ((width.min(height) as f32 * 0.05).round() as u32).max(2);
    let mut counts = [0u32; 12];
    let mut total = 0u32;
    for y in 0..height {
        for x in 0..width {
            if x >= border && x + border < width && y >= border && y + border < height {
                continue;
            }
            let pixel = rgba.get_pixel(x, y);
            let index = classify(pixel[0], pixel[1], pixel[2]);
            counts[index] += 1;
            total += 1;
        }
    }
    if total == 0 {
        return vec![0.0; COLOR_NAMES.len()];
    }
    counts
        .iter()
        .map(|count| *count as f32 / total as f32)
        .collect()
}

pub fn background_color_for_query(query: &str) -> Option<usize> {
    let mut best: Option<(usize, usize)> = None;
    for (term, name) in QUERY_COLORS {
        let Some(index) = color_index(name) else {
            continue;
        };
        for suffix in ["色背景", "背景", "底色", "底图", "色底", "底"] {
            let pattern = format!("{term}{suffix}");
            if let Some(position) = query.find(&pattern) {
                if best.map_or(true, |(best_position, _)| position < best_position) {
                    best = Some((position, index));
                }
            }
        }
    }
    if let Some((_, index)) = best {
        return Some(index);
    }
    if query.contains("背景") || query.contains("底色") {
        for (term, name) in QUERY_COLORS {
            let Some(index) = color_index(name) else {
                continue;
            };
            if let Some(position) = query.find(term) {
                if best.map_or(true, |(best_position, _)| position < best_position) {
                    best = Some((position, index));
                }
            }
        }
    }
    best.map(|(_, index)| index)
}

fn flatten_on_white(image: &RgbaImage) -> RgbaImage {
    let mut out = image.clone();
    for pixel in out.pixels_mut() {
        let alpha = pixel[3] as u16;
        if alpha < 255 {
            for channel in 0..3 {
                let value = pixel[channel] as u16;
                pixel[channel] = ((value * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    out
}

fn classify(r: u8, g: u8, b: u8) -> usize {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let saturation = if max > 0.0 { delta / max } else { 0.0 };
    let value = max;
    if saturation < 0.18 {
        if value < 0.18 {
            return color_index("black").unwrap();
        }
        if value > 0.82 {
            return color_index("white").unwrap();
        }
        return color_index("gray").unwrap();
    }
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    if (10.0..45.0).contains(&hue) && value < 0.55 {
        return color_index("brown").unwrap();
    }
    let name = if hue < 10.0 || hue >= 345.0 {
        "red"
    } else if hue < 40.0 {
        "orange"
    } else if hue < 70.0 {
        "yellow"
    } else if hue < 160.0 {
        "green"
    } else if hue < 195.0 {
        "cyan"
    } else if hue < 255.0 {
        "blue"
    } else if hue < 290.0 {
        "purple"
    } else {
        "pink"
    };
    color_index(name).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    #[test]
    fn detects_background_color_phrases() {
        assert_eq!(
            background_color_for_query("蓝色背景"),
            color_index("blue")
        );
        assert_eq!(
            background_color_for_query("白底黑字的文档"),
            color_index("white")
        );
        assert_eq!(
            background_color_for_query("红色背景的图片"),
            color_index("red")
        );
        assert_eq!(
            background_color_for_query("背景是绿色"),
            color_index("green")
        );
        assert_eq!(background_color_for_query("蓝色裙子"), None);
    }

    #[test]
    fn blue_border_is_detected() {
        let mut image = RgbaImage::from_pixel(64, 64, Rgba([0, 0, 255, 255]));
        for y in 20..44 {
            for x in 20..44 {
                image.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
        let profile = border_profile(&DynamicImage::ImageRgba8(image));
        assert!(profile[color_index("blue").unwrap()] > 0.75);
    }
}
