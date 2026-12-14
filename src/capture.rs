//! Captura de pantalla con ScreenCaptureKit (macOS 14+).
//!
//! Usa `SCScreenshotManager` para capturas puntuales: no se mantiene ningún
//! stream abierto, así que no consume nada mientras no se captura.

use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use block2::RcBlock;
use objc2::AllocAnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::CGRect;
use objc2_core_graphics::{CGImage, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use objc2_foundation::{NSArray, NSError};
use objc2_screen_capture_kit::{
    SCCaptureResolutionType, SCContentFilter, SCDisplay, SCScreenshotManager, SCShareableContent,
    SCStreamConfiguration,
};
use screenscope_core::Capture;

use crate::cgimage;

const TIMEOUT: Duration = Duration::from_secs(5);

/// Una pantalla capturada junto con su posición en el escritorio.
pub struct DisplayCapture {
    /// Posición y tamaño de la pantalla en puntos, en coordenadas globales
    /// (origen arriba a la izquierda de la pantalla principal).
    pub frame: CGRect,
    pub capture: Capture,
}

impl DisplayCapture {
    pub fn contains(&self, (x, y): (f64, f64)) -> bool {
        let f = self.frame;
        x >= f.origin.x && x < f.origin.x + f.size.width && y >= f.origin.y && y < f.origin.y + f.size.height
    }
}

/// Devuelve `true` si la app ya tiene permiso de Grabación de pantalla.
pub fn has_permission() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Pide el permiso (macOS muestra el diálogo solo la primera vez).
pub fn request_permission() -> bool {
    CGRequestScreenCaptureAccess()
}

/// Captura todas las pantallas conectadas. Bloquea el hilo actual, así que
/// debe llamarse fuera del hilo principal.
pub fn capture_all_displays() -> Result<Vec<DisplayCapture>> {
    let content = shareable_content()?;
    let displays = unsafe { content.displays() };
    if displays.is_empty() {
        bail!("no se encontró ninguna pantalla");
    }
    displays.iter().map(|d| capture_display(&d)).collect()
}

/// Envoltorio para mover objetos de Objective-C entre hilos. Los objetos de
/// ScreenCaptureKit que usamos son inmutables, así que es seguro.
struct SendPtr<T>(T);
unsafe impl<T> Send for SendPtr<T> {}

fn shareable_content() -> Result<Retained<SCShareableContent>> {
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        let result = match unsafe { Retained::retain(content) } {
            Some(content) => Ok(content),
            None => Err(error_message(error)),
        };
        let _ = tx.send(SendPtr(result));
    });
    unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };

    let SendPtr(result) = rx
        .recv_timeout(TIMEOUT)
        .context("ScreenCaptureKit no respondió al listar pantallas")?;
    result.map_err(|msg| anyhow!("no se pudieron listar las pantallas: {msg}"))
}

fn capture_display(display: &SCDisplay) -> Result<DisplayCapture> {
    let frame = unsafe { display.frame() };
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            display,
            &NSArray::new(),
        )
    };
    let scale = unsafe { filter.pointPixelScale() } as f64;
    let width = (frame.size.width * scale).round() as usize;
    let height = (frame.size.height * scale).round() as usize;

    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth(width);
        config.setHeight(height);
        config.setShowsCursor(false);
        config.setCaptureResolution(SCCaptureResolutionType::Best);
    }

    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        let result = if image.is_null() {
            Err(error_message(error))
        } else {
            // Convertimos aquí mismo, mientras la imagen sigue viva.
            cgimage::to_rgba(unsafe { &*image }).map_err(|e| e.to_string())
        };
        let _ = tx.send(result);
    });
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            &filter,
            &config,
            Some(&block),
        )
    };

    let (w, h, rgba) = rx
        .recv_timeout(TIMEOUT)
        .context("ScreenCaptureKit no respondió al capturar")?
        .map_err(|msg| anyhow!("falló la captura: {msg}"))?;
    let capture = Capture::from_rgba(w, h, rgba, scale)?;
    Ok(DisplayCapture { frame, capture })
}

fn error_message(error: *mut NSError) -> String {
    unsafe { Retained::retain(error) }
        .map(|e| e.localizedDescription().to_string())
        .unwrap_or_else(|| "error desconocido".into())
}
