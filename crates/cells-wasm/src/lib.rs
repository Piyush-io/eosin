//! The cell counter for the browser, over WebAssembly's plain numbers and shared memory.
//!
//! The page asks for room with [`cells_alloc`], writes an RGBA image there, calls
//! [`cells_count`], and reads the answer at the returned address, as 32-bit little-endian words:
//!
//! - whether the stain is a brown marker (1) or H&E (0), then the number of cells;
//! - for each cell: positive (1 or 0), its number of points, then each point's x and y as floats,
//!   in the image's pixels.
//!
//! Then it hands the answer back with [`cells_free`]. `scripts/build-cells-wasm.sh` builds it.

use wsi_cells::{Settings, Stain, count, guess};
use wsi_image::RgbaImage;

/// Room for `bytes` bytes, for the image that [`cells_count`] takes.
#[unsafe(no_mangle)]
pub extern "C" fn cells_alloc(bytes: usize) -> *mut u8 {
    Box::into_raw(vec![0u8; bytes].into_boxed_slice()).cast()
}

/// Outlines the cells with a nucleus's shape whose centre lies in `x0..x1, y0..y1` of the image, which is `width` by
/// `height` at [`wsi_cells::UM_PER_PX`] and reaches [`wsi_cells::MARGIN_UM`] further where the
/// slide does. Takes the image back. The answer's first word is its length in words, that one
/// left out; the address returned is that word's.
///
/// # Safety
/// `pixels` must come from [`cells_alloc`], for `width * height * 4` bytes, and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cells_count(pixels: *mut u8, width: u32, height: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> *mut u32 {
    let bytes = width as usize * height as usize * 4;
    // SAFETY: the caller's promise: a boxed slice of exactly this length, given up here.
    let data = unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(pixels, bytes)) }.into_vec();
    let words = answer(&RgbaImage { width, height, data }, [x0, y0, x1, y1]);
    Box::into_raw(words.into_boxed_slice()).cast()
}

/// Takes back an answer of [`cells_count`].
///
/// # Safety
/// `answer` must come from [`cells_count`], and not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cells_free(answer: *mut u32) {
    // SAFETY: the caller's promise; the first word is the length less one.
    unsafe {
        let words = *answer as usize + 1;
        drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(answer, words)));
    }
}

fn answer(img: &RgbaImage, area: [u32; 4]) -> Vec<u32> {
    let stain = guess(img);
    let c = count(img, area, stain, &Settings::of(stain));
    let mut words = vec![0, (stain == Stain::Dab) as u32, 0];
    for (cell, shape) in c.cells.iter().zip(&c.shapes).filter(|(_, s)| s.rounded) {
        words[2] += 1;
        words.extend([cell.positive as u32, shape.points.len() as u32]);
        words.extend(shape.points.iter().flatten().map(|v| v.to_bits()));
    }
    words[0] = words.len() as u32 - 1;
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_through_the_memory_interface() {
        let (w, h) = (120u32, 100u32);
        let p = cells_alloc((w * h * 4) as usize);
        // One brown nucleus on pale glass.
        for i in 0..w * h {
            let inside = ((i % w) as f32 - 60.0).hypot((i / w) as f32 - 50.0) <= 7.0;
            let px: [u8; 4] = if inside { [120, 70, 40, 255] } else { [240, 240, 245, 255] };
            unsafe { p.add(i as usize * 4).cast::<[u8; 4]>().write(px) };
        }
        unsafe {
            let a = cells_count(p, w, h, 0, 0, w, h);
            let words = std::slice::from_raw_parts(a, *a as usize + 1).to_vec();
            cells_free(a);
            assert_eq!(words[1..4], [1, 1, 1], "brown stain, one cell, positive");
            assert_eq!(words.len(), 5 + words[4] as usize * 2);
            let x: Vec<f32> = words[5..].iter().step_by(2).map(|v| f32::from_bits(*v)).collect();
            assert!(x.iter().all(|x| (50.0..=70.0).contains(x)), "{x:?}");
        }
    }
}
