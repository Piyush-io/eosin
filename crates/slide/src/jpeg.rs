//! The pyramid cache's tile codec.

use crate::image::RgbaImage;
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

/// Visually lossless for H&E and IHC at the zoomed-out levels the cache holds; about 0.1-0.2
/// bytes a pixel.
pub const QUALITY: u8 = 88;

pub fn encode(img: &RgbaImage) -> Result<Vec<u8>, String> {
    let w = u16::try_from(img.width).map_err(|_| "tile too wide")?;
    let h = u16::try_from(img.height).map_err(|_| "tile too tall")?;
    let mut out = Vec::with_capacity(img.width as usize * img.height as usize / 4);
    let enc = jpeg_encoder::Encoder::new(&mut out, QUALITY);
    enc.encode(&img.data, w, h, jpeg_encoder::ColorType::Rgba).map_err(|e| e.to_string())?;
    Ok(out)
}

pub fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), opts);
    let data = dec.decode().map_err(|e| e.to_string())?;
    let info = dec.info().ok_or("no JPEG header")?;
    let (width, height) = (info.width as u32, info.height as u32);
    if data.len() != width as usize * height as usize * 4 {
        return Err(format!("decoded {} bytes for {width}x{height}", data.len()));
    }
    Ok(RgbaImage { width, height, data })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_keeps_size_and_colour() {
        let img = RgbaImage::filled(37, 19, [200, 120, 160, 255]);
        let back = decode(&encode(&img).unwrap()).unwrap();
        assert_eq!((back.width, back.height), (37, 19));
        let px = &back.data[0..4];
        assert!(px.iter().zip([200u8, 120, 160, 255]).all(|(a, b)| a.abs_diff(b) <= 3), "{px:?}");
    }
}
