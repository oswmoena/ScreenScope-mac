//! Conversión entre `CGImage` (CoreGraphics) y buffers RGBA8.

use std::ffi::c_void;

use anyhow::{Context, Result};
use image::RgbaImage;
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext, CGImage,
    CGImageAlphaInfo, CGImageByteOrderInfo, kCGColorSpaceSRGB,
};

const BITMAP_INFO: u32 = CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0;

fn srgb() -> Result<CFRetained<CGColorSpace>> {
    CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB })).context("no se pudo crear el espacio de color sRGB")
}

/// Dibuja un CGImage en un buffer RGBA8 sRGB propio.
pub fn to_rgba(image: &CGImage) -> Result<(u32, u32, Vec<u8>)> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    let bytes_per_row = width * 4;
    let mut buffer = vec![0u8; bytes_per_row * height];

    let color_space = srgb()?;
    let ctx = unsafe {
        CGBitmapContextCreate(
            buffer.as_mut_ptr() as *mut c_void,
            width,
            height,
            8,
            bytes_per_row,
            Some(&color_space),
            BITMAP_INFO,
        )
    }
    .context("no se pudo crear el contexto de dibujo")?;

    let rect = CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64));
    CGContext::draw_image(Some(&ctx), rect, Some(image));
    // El contexto escribe en `buffer`; hay que soltarlo antes de devolverlo.
    drop(ctx);
    // CoreGraphics entrega alfa premultiplicado; el resto de la app usa RGBA "recto"
    // (importa en las esquinas transparentes de las capturas de ventanas).
    screenscope_core::annotate::unpremultiply(&mut buffer);
    Ok((width as u32, height as u32, buffer))
}

/// Crea un CGImage a partir de una imagen RGBA (copia los píxeles).
pub fn from_rgba(image: &RgbaImage) -> Result<CFRetained<CGImage>> {
    let (w, h) = (image.width() as usize, image.height() as usize);
    let mut buffer = image.as_raw().clone();
    screenscope_core::annotate::premultiply(&mut buffer);
    let color_space = srgb()?;
    let ctx = unsafe {
        CGBitmapContextCreate(
            buffer.as_mut_ptr() as *mut c_void,
            w,
            h,
            8,
            w * 4,
            Some(&color_space),
            BITMAP_INFO,
        )
    }
    .context("no se pudo crear el contexto de dibujo")?;
    // CreateImage copia los datos, así que `buffer` puede liberarse después.
    CGBitmapContextCreateImage(Some(&ctx)).context("no se pudo crear la imagen")
}
