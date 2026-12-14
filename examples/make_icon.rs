//! Genera el ícono de la app (1024×1024) como PNG.
//! Uso: `cargo run --example make_icon -- salida.png`
//!
//! Se dibuja por código para no guardar binarios en el repo: un cuadrado
//! redondeado oscuro con degradado, un visor blanco y un punto azul.

use image::{Rgba, RgbaImage};

const SIZE: u32 = 1024;
// Cuadrícula de íconos de macOS: 824 px de contenido centrado, radio ~185 px.
const INSET: f32 = 100.0;
const RADIUS: f32 = 185.0;

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "AppIcon.png".into());
    let mut img = RgbaImage::new(SIZE, SIZE);
    let (lo, hi) = (INSET, SIZE as f32 - INSET);

    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let cov = rounded_rect_coverage(fx, fy, lo, hi, RADIUS);
            if cov <= 0.0 {
                continue;
            }
            // Degradado vertical azul noche → grafito.
            let t = (fy - lo) / (hi - lo);
            let top = [38.0, 52.0, 84.0];
            let bottom = [18.0, 20.0, 28.0];
            let c: Vec<f32> = (0..3).map(|i| top[i] + (bottom[i] - top[i]) * t).collect();
            img.put_pixel(x, y, Rgba([c[0] as u8, c[1] as u8, c[2] as u8, (cov * 255.0) as u8]));
        }
    }

    // Visor: cuatro esquinas blancas.
    let (a, b) = (290.0, SIZE as f32 - 290.0);
    let (arm, stroke) = (150.0, 46.0);
    let white = [245.0, 247.0, 250.0];
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let near = |v: f32, e: f32| (v - e).abs() <= stroke / 2.0;
            let in_arm = |v: f32| (v >= a - stroke / 2.0 && v <= a + arm) || (v <= b + stroke / 2.0 && v >= b - arm);
            let on = ((near(fx, a) || near(fx, b)) && in_arm(fy)) || ((near(fy, a) || near(fy, b)) && in_arm(fx));
            if on {
                blend(&mut img, x, y, white, 1.0);
            }
            // Punto central azul con borde suave.
            let d = ((fx - 512.0).powi(2) + (fy - 512.0).powi(2)).sqrt();
            let cov = (62.0 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(&mut img, x, y, [10.0, 132.0, 255.0], cov);
            }
        }
    }

    img.save(&out).expect("no se pudo guardar el ícono");
    println!("ícono guardado en {out}");
}

/// Cobertura (0..1) de un punto dentro de un cuadrado redondeado, con antialiasing de 1 px.
fn rounded_rect_coverage(x: f32, y: f32, lo: f32, hi: f32, r: f32) -> f32 {
    let cx = x.clamp(lo + r, hi - r);
    let cy = y.clamp(lo + r, hi - r);
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    (r - d + 0.5).clamp(0.0, 1.0)
}

fn blend(img: &mut RgbaImage, x: u32, y: u32, c: [f32; 3], a: f32) {
    let p = img.get_pixel_mut(x, y);
    for i in 0..3 {
        p.0[i] = (p.0[i] as f32 + (c[i] - p.0[i] as f32) * a).round() as u8;
    }
}
