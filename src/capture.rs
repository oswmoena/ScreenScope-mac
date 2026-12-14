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
    let capture = screenshot(&filter, &config, scale)?;
    Ok(DisplayCapture { frame, capture })
}

/// Toma la captura con un filtro y configuración ya preparados.
fn screenshot(filter: &SCContentFilter, config: &SCStreamConfiguration, scale: f64) -> Result<Capture> {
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
            filter,
            config,
            Some(&block),
        )
    };

    let (w, h, rgba) = rx
        .recv_timeout(TIMEOUT)
        .context("ScreenCaptureKit no respondió al capturar")?
        .map_err(|msg| anyhow!("falló la captura: {msg}"))?;
    Ok(Capture::from_rgba(w, h, rgba, scale)?)
}

fn error_message(error: *mut NSError) -> String {
    unsafe { Retained::retain(error) }
        .map(|e| e.localizedDescription().to_string())
        .unwrap_or_else(|| "error desconocido".into())
}

/// Una ventana visible, para el modo ventana del overlay.
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub id: u32,
    /// Posición en puntos, en coordenadas globales (origen arriba a la izquierda).
    pub frame: CGRect,
    pub app: String,
    pub title: String,
}

impl WindowInfo {
    pub fn label(&self) -> String {
        let title: String = self.title.chars().take(40).collect();
        match (self.app.is_empty(), title.is_empty()) {
            (false, false) => format!("{} — {title}", self.app),
            (false, true) => self.app.clone(),
            (true, false) => title,
            (true, true) => "Ventana".into(),
        }
    }
}

/// Ventanas normales visibles, de la más cercana a la más lejana.
/// Excluye las de ScreenScope, las del sistema (barra de menú, Dock) y las diminutas.
pub fn list_windows() -> Vec<WindowInfo> {
    use objc2::runtime::AnyObject;
    use objc2_core_graphics::{CGWindowListCopyWindowInfo, CGWindowListOption};
    use objc2_foundation::{NSDictionary, NSNumber, NSString, ns_string};

    let options = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else { return Vec::new() };
    // CFArray y NSArray son intercambiables ("toll-free bridging").
    let list: &NSArray<NSDictionary<NSString, AnyObject>> =
        unsafe { &*(&*list as *const _ as *const NSArray<NSDictionary<NSString, AnyObject>>) };

    let number = |d: &NSDictionary<NSString, AnyObject>, key: &NSString| -> Option<f64> {
        d.objectForKey(key)?.downcast_ref::<NSNumber>().map(|n| n.doubleValue())
    };
    let string = |d: &NSDictionary<NSString, AnyObject>, key: &NSString| -> String {
        d.objectForKey(key)
            .and_then(|o| o.downcast_ref::<NSString>().map(|s| s.to_string()))
            .unwrap_or_default()
    };
    let own_pid = std::process::id() as f64;

    list.iter()
        .filter_map(|d| {
            let layer = number(&d, ns_string!("kCGWindowLayer"))?;
            let alpha = number(&d, ns_string!("kCGWindowAlpha")).unwrap_or(1.0);
            let pid = number(&d, ns_string!("kCGWindowOwnerPID")).unwrap_or(0.0);
            if layer != 0.0 || alpha <= 0.0 || pid == own_pid {
                return None;
            }
            let bounds = d.objectForKey(ns_string!("kCGWindowBounds"))?;
            let bounds = bounds.downcast_ref::<NSDictionary>()?;
            // Las claves del diccionario de bounds son NSString; los valores, NSNumber.
            let bounds: &NSDictionary<NSString, AnyObject> = unsafe { &*(bounds as *const _ as *const _) };
            let (x, y) = (number(bounds, ns_string!("X"))?, number(bounds, ns_string!("Y"))?);
            let (w, h) = (number(bounds, ns_string!("Width"))?, number(bounds, ns_string!("Height"))?);
            if w < 40.0 || h < 40.0 {
                return None;
            }
            Some(WindowInfo {
                id: number(&d, ns_string!("kCGWindowNumber"))? as u32,
                frame: CGRect::new(objc2_core_foundation::CGPoint::new(x, y), objc2_core_foundation::CGSize::new(w, h)),
                app: string(&d, ns_string!("kCGWindowOwnerName")),
                title: string(&d, ns_string!("kCGWindowName")),
            })
        })
        .collect()
}

/// Captura una sola ventana (aunque otra la tape), con sus esquinas transparentes.
/// Bloquea el hilo actual.
pub fn capture_window(id: u32) -> Result<Capture> {
    let content = shareable_content()?;
    let windows = unsafe { content.windows() };
    let window = windows
        .iter()
        .find(|w| unsafe { w.windowID() } == id)
        .context("la ventana ya no existe")?;

    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
    };
    let scale = unsafe { filter.pointPixelScale() } as f64;
    let rect = unsafe { filter.contentRect() };
    let config = unsafe { SCStreamConfiguration::new() };
    unsafe {
        config.setWidth((rect.size.width * scale).round() as usize);
        config.setHeight((rect.size.height * scale).round() as usize);
        config.setShowsCursor(false);
        config.setIgnoreShadowsSingleWindow(true);
        config.setCaptureResolution(SCCaptureResolutionType::Best);
    }
    screenshot(&filter, &config, scale)
}
