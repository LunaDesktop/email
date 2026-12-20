//! Pobieranie i dekodowanie zdalnych obrazów z wiadomości.
//!
//! Pobieranie odbywa się tylko po jawnej zgodzie użytkownika (przycisk
//! „Wczytaj zdjęcia”), w osobnym wątku, z limitem rozmiaru i czasu. Wspieramy
//! PNG i JPEG — najczęstsze formaty obrazów w mailach.

use std::sync::mpsc;
use std::time::Duration;

use libluna_platform::WakeHandle;
use libluna_render::ImageData;

/// Maksymalny rozmiar pobieranego obrazu.
const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;
/// Maksymalny bok po zdekodowaniu (oszczędza pamięć i czas rysowania).
const MAX_IMAGE_SIDE: u32 = 1600;
/// Globalny limit czasu jednego żądania.
const TIMEOUT: Duration = Duration::from_secs(15);
const USER_AGENT: &str = concat!("LunaMail/", env!("CARGO_PKG_VERSION"));

/// Wynik pobierania obrazów wysyłany do wątku UI.
pub enum ImageReply {
    Loaded {
        url: String,
        image: std::sync::Arc<ImageData>,
    },
    Failed {
        url: String,
        error: String,
    },
    Done,
}

/// Uruchamia pobieranie listy adresów w tle; zwraca kanał wyników.
pub fn spawn_download(urls: Vec<String>, waker: Option<WakeHandle>) -> mpsc::Receiver<ImageReply> {
    let (sender, receiver) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("luna-email-images".to_owned())
        .spawn(move || {
            for url in urls {
                let reply = match fetch(&url) {
                    Ok(image) => ImageReply::Loaded {
                        url,
                        image: std::sync::Arc::new(image),
                    },
                    Err(error) => ImageReply::Failed { url, error },
                };
                if sender.send(reply).is_err() {
                    return;
                }
                if let Some(waker) = &waker {
                    waker.wake();
                }
            }
            let _ = sender.send(ImageReply::Done);
            if let Some(waker) = &waker {
                waker.wake();
            }
        });
    receiver
}

fn fetch(url: &str) -> Result<ImageData, String> {
    let lower = url.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err("unsupported URL".to_owned());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "image/*,*/*;q=0.1")
        .call()
        .map_err(|error| error.to_string())?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_IMAGE_BYTES)
        .read_to_vec()
        .map_err(|error| error.to_string())?;
    decode(&bytes).ok_or_else(|| "unsupported image format".to_owned())
}

/// Dekoduje PNG/JPEG do [`ImageData`] i ogranicza wymiary.
pub fn decode(bytes: &[u8]) -> Option<ImageData> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let image = libluna_render::wallpaper::decode_png(bytes)?;
        return Some(fit(image, MAX_IMAGE_SIDE));
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let image = decode_jpeg(bytes)?;
        return Some(fit(image, MAX_IMAGE_SIDE));
    }
    None
}

fn decode_jpeg(bytes: &[u8]) -> Option<ImageData> {
    use jpeg_decoder::PixelFormat;
    let mut decoder = jpeg_decoder::Decoder::new(bytes);
    decoder.read_info().ok()?;
    let info = decoder.info()?;
    if info.width > MAX_IMAGE_SIDE as u16 || info.height > MAX_IMAGE_SIDE as u16 {
        let scale = MAX_IMAGE_SIDE as f32 / info.width.max(info.height) as f32;
        let _ = decoder.scale(
            (info.width as f32 * scale).max(1.0) as u16,
            (info.height as f32 * scale).max(1.0) as u16,
        );
    }
    let pixels = decoder.decode().ok()?;
    let info = decoder.info()?;
    let (width, height) = (info.width as usize, info.height as usize);
    let mut rgba = Vec::with_capacity(width * height * 4);
    match info.pixel_format {
        PixelFormat::RGB24 => {
            for px in pixels.chunks_exact(3) {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 0xff]);
            }
        }
        PixelFormat::L8 => {
            for value in pixels {
                rgba.extend_from_slice(&[value, value, value, 0xff]);
            }
        }
        PixelFormat::CMYK32 => {
            for px in pixels.chunks_exact(4) {
                let (c, m, y, k) = (px[0] as u16, px[1] as u16, px[2] as u16, px[3] as u16);
                let r = ((255 - c) * (255 - k) / 255) as u8;
                let g = ((255 - m) * (255 - k) / 255) as u8;
                let b = ((255 - y) * (255 - k) / 255) as u8;
                rgba.extend_from_slice(&[r, g, b, 0xff]);
            }
        }
        PixelFormat::L16 => return None,
    }
    Some(ImageData::new(info.width as u32, info.height as u32, rgba))
}

fn fit(image: ImageData, max: u32) -> ImageData {
    let (w, h) = (image.width.max(1), image.height.max(1));
    if w <= max && h <= max {
        return image;
    }
    let scale = max as f64 / w.max(h) as f64;
    let nw = (w as f64 * scale).round().max(1.0) as u32;
    let nh = (h as f64 * scale).round().max(1.0) as u32;
    let mut out = vec![0u8; nw as usize * nh as usize * 4];
    for y in 0..nh {
        let sy = (y as u64 * h as u64 / nh as u64) as usize;
        for x in 0..nw {
            let sx = (x as u64 * w as u64 / nw as u64) as usize;
            let src = (sy * w as usize + sx) * 4;
            let dst = (y as usize * nw as usize + x as usize) * 4;
            out[dst..dst + 4].copy_from_slice(&image.rgba[src..src + 4]);
        }
    }
    ImageData::new(nw, nh, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_image_and_unknown_formats() {
        assert!(decode(b"to nie jest obraz").is_none());
        assert!(decode(&[0xff, 0xd8, 0x00]).is_none());
    }
}
