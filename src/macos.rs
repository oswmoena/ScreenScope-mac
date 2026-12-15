//! Pequeños ajustes nativos de AppKit que winit no expone.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{
    NSApplication, NSEvent, NSScreen, NSScreenSaverWindowLevel, NSSound, NSView, NSWindow,
    NSWindowCollectionBehavior,
};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

fn ns_window(window: &Window) -> Option<Retained<NSWindow>> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
        return None;
    };
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    view.window()
}

/// Alto de la pantalla principal en puntos (para convertir coordenadas de Cocoa).
fn primary_height(mtm: MainThreadMarker) -> f64 {
    NSScreen::screens(mtm).firstObject().map(|s| s.frame().size.height).unwrap_or(0.0)
}

/// Convierte el overlay en una ventana que cubre la pantalla entera, por encima
/// de la barra de menú y del Dock, también sobre apps a pantalla completa.
/// `frame` está en coordenadas globales con origen arriba a la izquierda.
pub fn make_overlay(window: &Window, frame: CGRect) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(ns) = ns_window(window) else { return };
    ns.setLevel(NSScreenSaverWindowLevel);
    ns.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    ns.setHasShadow(false);
    // Cocoa usa origen abajo a la izquierda de la pantalla principal.
    let y = primary_height(mtm) - frame.origin.y - frame.size.height;
    let rect = NSRect::new(NSPoint::new(frame.origin.x, y), NSSize::new(frame.size.width, frame.size.height));
    ns.setFrame_display(rect, true);
}

/// Hace que una ventana flotante (pin) se vea en todos los escritorios.
pub fn make_pin(window: &Window) {
    if let Some(ns) = ns_window(window) {
        ns.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }
}

/// Trae la app al frente (necesario para recibir teclado siendo app de barra de menú).
///
/// `activate()` (macOS 14+) es "cooperativo" y macOS puede ignorarlo si otra app
/// está activa; por eso también se usa `activateIgnoringOtherApps`, que sí fuerza
/// el cambio (está obsoleto, pero sigue funcionando).
pub fn activate_app() {
    if let Some(mtm) = MainThreadMarker::new() {
        let app = NSApplication::sharedApplication(mtm);
        #[allow(deprecated)]
        app.activateIgnoringOtherApps(true);
        app.activate();
    }
}

/// Convierte la ventana en la ventana "key" (la que recibe el teclado).
pub fn make_key(window: &Window) {
    if let Some(ns) = ns_window(window) {
        ns.makeKeyAndOrderFront(None);
    }
}

/// Posición del mouse en coordenadas globales con origen arriba a la izquierda.
pub fn mouse_location() -> (f64, f64) {
    let Some(mtm) = MainThreadMarker::new() else { return (0.0, 0.0) };
    let p = NSEvent::mouseLocation();
    (p.x, primary_height(mtm) - p.y)
}

/// Sonido corto del sistema como confirmación (p. ej. "Pop", "Glass", "Tink").
pub fn play_sound(name: &str) {
    if let Some(sound) = NSSound::soundNamed(&NSString::from_str(name)) {
        sound.play();
    }
}

/// `true` si la app corre dentro de un bundle `.app` (necesario para "abrir al iniciar sesión").
pub fn is_bundled() -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
}

/// Estado de "abrir al iniciar sesión".
pub fn launch_at_login() -> bool {
    use objc2_service_management::{SMAppService, SMAppServiceStatus};
    is_bundled() && unsafe { SMAppService::mainAppService().status() } == SMAppServiceStatus::Enabled
}

/// Activa o desactiva "abrir al iniciar sesión". Devuelve el estado final.
pub fn set_launch_at_login(enabled: bool) -> Result<bool, String> {
    use objc2_service_management::SMAppService;
    if !is_bundled() {
        return Err("solo funciona desde ScreenScope.app".into());
    }
    let service = unsafe { SMAppService::mainAppService() };
    let result = unsafe {
        if enabled { service.registerAndReturnError() } else { service.unregisterAndReturnError() }
    };
    result.map_err(|e| e.localizedDescription().to_string())?;
    Ok(launch_at_login())
}
