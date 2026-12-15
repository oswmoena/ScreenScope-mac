//! ScreenScope para macOS: capturas de pantalla desde la barra de menú.
//!
//! Atajos globales:
//! - ⌘⇧2  Capturar área → editor
//! - ⌘⇧1  Capturar pantalla completa → editor
//! - ⌥⌘⇧2 Capturar texto de un área (OCR) → portapapeles
//!
//! En la selección, Espacio cambia a "modo ventana" (clic en una ventana para capturarla).

mod capture;
mod cgimage;
mod gui;
mod macos;
mod ocr;
mod snapshot;
mod tray;
mod updater;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use image::RgbaImage;
use screenscope_core::ui::about::{AboutOutput, AboutView};
use screenscope_core::ui::editor::{Editor, EditorOutput};
use screenscope_core::ui::overlay::{OverlayOutput, SelectionOverlay, WindowHint};
use screenscope_core::ui::pin::{PinOutput, PinView};
use screenscope_core::update::Manifest;
use screenscope_core::{Capture, export};
use tray_icon::{TrayIcon, menu::MenuEvent};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize},
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS, WindowAttributesExtMacOS},
    window::{Window, WindowAttributes, WindowId, WindowLevel},
};

use capture::DisplayCapture;
use gui::{Gpu, GuiWindow};

/// Qué hacer con la captura.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Seleccionar un área y abrir el editor (y copiar al portapapeles).
    Area,
    /// Seleccionar un área, reconocer el texto y copiarlo.
    Text,
    /// Pantalla completa (la del mouse), sin overlay.
    FullScreen,
    /// Elegir una ventana (overlay en modo ventana) y abrir el editor.
    Window,
}

/// Resultado de capturar todas las pantallas, con las ventanas visibles.
type Captured = Result<(Vec<DisplayCapture>, Vec<capture::WindowInfo>)>;

/// Eventos que llegan desde otros hilos al bucle principal.
enum AppEvent {
    HotKey(GlobalHotKeyEvent),
    Menu(MenuEvent),
    Captured(Mode, Captured),
    WindowCaptured(Mode, Result<Capture>),
    /// Resultado de buscar actualizaciones (`manual`: lo pidió el usuario desde el menú).
    UpdateChecked { manual: bool, result: Result<Option<Manifest>> },
    /// La actualización se descargó y verificó: el script hará el reemplazo.
    UpdateReady(Result<PathBuf>),
}

enum Content {
    About(AboutView),
    Overlay(SelectionOverlay),
    Editor(Editor),
    Pin(PinView),
}

struct Slot {
    gui: GuiWindow,
    content: Content,
}

struct Hotkeys {
    area: HotKey,
    full: HotKey,
    text: HotKey,
    /// Esc global: solo se registra mientras la selección está abierta.
    escape: HotKey,
}

struct App {
    proxy: EventLoopProxy<AppEvent>,
    hotkeys: Hotkeys,
    hotkey_manager: GlobalHotKeyManager,
    /// `true` mientras Esc está registrado como atajo global.
    escape_grabbed: bool,
    tray: Option<(TrayIcon, tray::MenuIds)>,
    gpu: Option<Gpu>,
    windows: HashMap<WindowId, Slot>,
    /// Modo de la selección en curso (mientras hay overlays abiertos).
    overlay_mode: Mode,
    capturing: bool,
    /// Imagen a abrir en el editor al iniciar (diagnóstico `--open`).
    open_on_start: Option<PathBuf>,
    /// Versión nueva disponible (verificada), si la hay.
    pending_update: Option<Manifest>,
    installing_update: bool,
}

/// Lo que pidió la interfaz de una ventana en este cuadro.
enum Action {
    About(AboutOutput),
    Overlay(OverlayOutput),
    Editor(EditorOutput),
    Pin(PinOutput),
}

impl App {
    fn start_capture(&mut self, mode: Mode) {
        if self.capturing || self.has_overlays() {
            return;
        }
        if !capture::has_permission() && !capture::request_permission() {
            log::warn!("sin permiso de Grabación de pantalla");
            open_permission_settings();
            return;
        }
        self.capturing = true;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            // La lista de ventanas se toma junto con la captura, para que coincidan.
            let windows = capture::list_windows();
            let result = capture::capture_all_displays().map(|d| (d, windows));
            let _ = proxy.send_event(AppEvent::Captured(mode, result));
        });
    }

    fn on_captured(&mut self, el: &ActiveEventLoop, mode: Mode, result: Captured) {
        self.capturing = false;
        let (displays, windows) = match result {
            Ok(d) => d,
            Err(err) => {
                log::error!("no se pudo capturar: {err:#}");
                if !capture::has_permission() {
                    open_permission_settings();
                }
                return;
            }
        };

        let mouse = macos::mouse_location();
        if mode == Mode::FullScreen {
            let idx = displays.iter().position(|d| d.contains(mouse)).unwrap_or(0);
            let capture = displays.into_iter().nth(idx).expect("índice válido").capture;
            self.finish_selection(el, mode, Arc::new(capture));
            return;
        }

        // Lo que se elija en modo ventana se trata igual que un área.
        self.overlay_mode = if mode == Mode::Window { Mode::Area } else { mode };
        macos::activate_app();
        for display in displays {
            let under_mouse = display.contains(mouse);
            let frame = display.frame;
            let hints = window_hints(&windows, frame);
            let attrs = Window::default_attributes()
                .with_title("ScreenScope")
                .with_decorations(false)
                .with_resizable(false)
                .with_visible(false)
                .with_has_shadow(false)
                .with_position(LogicalPosition::new(frame.origin.x, frame.origin.y))
                .with_inner_size(LogicalSize::new(frame.size.width, frame.size.height));
            let mut overlay = SelectionOverlay::new(Arc::new(display.capture)).with_windows(hints);
            overlay.set_window_mode(mode == Mode::Window);
            if let Some(id) = self.open_window(el, attrs, Content::Overlay(overlay)) {
                let window = &self.windows[&id].gui.window;
                macos::make_overlay(window, frame);
                if under_mouse {
                    window.focus_window();
                    macos::make_key(window);
                }
            }
        }
        // Esc cancela aunque el teclado siga en otra app.
        self.grab_escape(true);
    }

    /// Registra (o libera) Esc como atajo global. Se usa solo mientras hay overlays,
    /// para que Esc cancele la captura aunque macOS no le haya dado el foco a ScreenScope.
    fn grab_escape(&mut self, on: bool) {
        if on == self.escape_grabbed {
            return;
        }
        let result = if on {
            self.hotkey_manager.register(self.hotkeys.escape)
        } else {
            self.hotkey_manager.unregister(self.hotkeys.escape)
        };
        match result {
            Ok(()) => self.escape_grabbed = on,
            Err(err) => log::warn!("no se pudo {} Esc global: {err}", if on { "registrar" } else { "liberar" }),
        }
    }

    /// El usuario eligió un área (o se capturó la pantalla completa).
    fn finish_selection(&mut self, el: &ActiveEventLoop, mode: Mode, capture: Arc<Capture>) {
        match mode {
            Mode::Text => match ocr::recognize_text(&capture.image) {
                Ok(t) if !t.trim().is_empty() => {
                    copy_text(&t);
                    macos::play_sound("Pop");
                    log::info!("texto copiado ({} caracteres)", t.chars().count());
                }
                Ok(_) => {
                    macos::play_sound("Basso");
                    log::info!("no se encontró texto en el área");
                }
                Err(err) => log::error!("falló el OCR: {err:#}"),
            },
            Mode::Area | Mode::FullScreen | Mode::Window => {
                // Copiar de inmediato: lo más común es pegar la captura directamente.
                match export::copy_to_clipboard(&capture) {
                    Ok(()) => macos::play_sound("Pop"),
                    Err(err) => log::error!("no se pudo copiar: {err:#}"),
                }
                self.open_editor(el, capture);
            }
        }
    }

    fn open_editor(&mut self, el: &ActiveEventLoop, capture: Arc<Capture>) {
        let title = format!("ScreenScope — {} × {}", capture.width(), capture.height());
        let editor = Editor::new(capture);
        let mut size = editor.preferred_size();
        let (min_w, min_h) = (720.0, 360.0);
        if let Some(monitor) = el.primary_monitor() {
            let m = monitor.size().to_logical::<f32>(monitor.scale_factor());
            size.x = size.x.min(m.width * 0.9);
            size.y = size.y.min(m.height * 0.85);
        }
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(size.x.max(min_w), size.y.max(min_h)))
            .with_min_inner_size(LogicalSize::new(min_w, 300.0));
        if let Some(id) = self.open_window(el, attrs, Content::Editor(editor)) {
            macos::activate_app();
            self.windows[&id].gui.window.focus_window();
        }
    }

    fn on_update_checked(&mut self, manual: bool, result: Result<Option<Manifest>>) {
        let Some((_, ids)) = &mut self.tray else { return };
        ids.check_updates.set_enabled(true);
        match result {
            Ok(Some(manifest)) => {
                log::info!("nueva versión disponible: v{}", manifest.version);
                ids.show_update(Some(&manifest.version));
                ids.check_updates.set_text("Buscar actualizaciones…");
                self.pending_update = Some(manifest);
            }
            Ok(None) => {
                if manual {
                    ids.check_updates.set_text(format!("ScreenScope está al día (v{})", updater::current_version()));
                }
            }
            Err(err) => {
                // Sin conexión o GitHub no responde: se reintenta en la próxima ronda.
                log::warn!("no se pudo buscar actualizaciones: {err:#}");
                if manual {
                    ids.check_updates.set_text("No se pudo buscar actualizaciones (reintentar)");
                }
            }
        }
    }

    fn install_update(&mut self) {
        if self.installing_update {
            return;
        }
        let Some(manifest) = self.pending_update.clone() else { return };
        if let Some((_, ids)) = &self.tray {
            ids.install_update.set_text(format!("Descargando v{}…", manifest.version));
            ids.install_update.set_enabled(false);
        }
        self.installing_update = true;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = updater::prepare_install(&manifest);
            let _ = proxy.send_event(AppEvent::UpdateReady(result));
        });
    }

    fn update_failed(&mut self, err: &str) {
        log::error!("no se pudo actualizar: {err}");
        self.installing_update = false;
        if let Some((_, ids)) = &self.tray {
            ids.install_update.set_text("No se pudo actualizar — reintentar");
            ids.install_update.set_enabled(true);
        }
    }

    /// Ventana "Acerca de" (si ya está abierta, la trae al frente).
    fn open_about(&mut self, el: &ActiveEventLoop) {
        macos::activate_app();
        if let Some(slot) = self.windows.values().find(|s| matches!(s.content, Content::About(_))) {
            slot.gui.window.focus_window();
            return;
        }
        let size = AboutView::preferred_size();
        let attrs = Window::default_attributes()
            .with_title("Acerca de ScreenScope")
            .with_visible(false)
            .with_resizable(false)
            .with_inner_size(LogicalSize::new(size.x, size.y));
        let about = AboutView::new("ScreenScope", env!("CARGO_PKG_VERSION"));
        if let Some(id) = self.open_window(el, attrs, Content::About(about)) {
            self.windows[&id].gui.window.focus_window();
        }
    }

    fn open_pin(&mut self, el: &ActiveEventLoop, image: RgbaImage, scale: f64, near: Option<LogicalPosition<f64>>) {
        let mut size = LogicalSize::new(image.width() as f64 / scale, image.height() as f64 / scale);
        let max = 600.0;
        if size.width > max || size.height > max {
            let k = (max / size.width).min(max / size.height);
            size = LogicalSize::new(size.width * k, size.height * k);
        }
        let mut attrs = Window::default_attributes()
            .with_title("ScreenScope — fijada")
            .with_decorations(false)
            .with_resizable(true)
            .with_visible(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(size);
        if let Some(pos) = near {
            attrs = attrs.with_position(pos);
        }
        if let Some(id) = self.open_window(el, attrs, Content::Pin(PinView::new(image))) {
            macos::make_pin(&self.windows[&id].gui.window);
        }
    }

    fn open_window(&mut self, el: &ActiveEventLoop, attrs: WindowAttributes, content: Content) -> Option<WindowId> {
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                log::error!("no se pudo crear la ventana: {err}");
                return None;
            }
        };
        let gpu = self.gpu.get_or_insert_with(Gpu::new);
        match GuiWindow::new(gpu, window.clone()) {
            Ok(gui) => {
                let id = window.id();
                window.request_redraw();
                self.windows.insert(id, Slot { gui, content });
                Some(id)
            }
            Err(err) => {
                log::error!("no se pudo preparar la ventana: {err:#}");
                None
            }
        }
    }

    fn close_window(&mut self, id: WindowId) {
        self.windows.remove(&id);
        if self.windows.is_empty() {
            // Liberar la GPU: en reposo la app no necesita nada de esto.
            self.gpu = None;
        }
    }

    fn has_overlays(&self) -> bool {
        self.windows.values().any(|s| matches!(s.content, Content::Overlay(_)))
    }

    fn close_overlays(&mut self) {
        let ids: Vec<_> = self
            .windows
            .iter()
            .filter(|(_, s)| matches!(s.content, Content::Overlay(_)))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.close_window(id);
        }
        self.grab_escape(false);
    }

    fn redraw(&mut self, el: &ActiveEventLoop, id: WindowId) {
        let Some(gpu) = self.gpu.as_ref() else { return };
        let Some(Slot { gui, content }) = self.windows.get_mut(&id) else { return };

        let mut action = None;
        gui.redraw(gpu, |ui| {
            action = Some(match content {
                Content::About(a) => Action::About(a.ui(ui)),
                Content::Overlay(o) => Action::Overlay(o.ui(ui)),
                Content::Editor(e) => Action::Editor(e.ui(ui)),
                Content::Pin(p) => Action::Pin(p.ui(ui)),
            });
        });

        match action {
            None
            | Some(Action::About(AboutOutput::None))
            | Some(Action::Overlay(OverlayOutput::None))
            | Some(Action::Editor(EditorOutput::None))
            | Some(Action::Pin(PinOutput::None)) => {}
            Some(Action::About(AboutOutput::Close)) => self.close_window(id),
            Some(Action::Overlay(OverlayOutput::Cancel)) => self.close_overlays(),
            Some(Action::Overlay(OverlayOutput::SetWindowMode(on))) => {
                // Todas las pantallas cambian de modo a la vez.
                for slot in self.windows.values_mut() {
                    if let Content::Overlay(o) = &mut slot.content {
                        o.set_window_mode(on);
                        slot.gui.window.request_redraw();
                    }
                }
            }
            Some(Action::Overlay(OverlayOutput::Window(window_id))) => {
                let mode = self.overlay_mode;
                self.close_overlays();
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    let result = capture::capture_window(window_id as u32);
                    let _ = proxy.send_event(AppEvent::WindowCaptured(mode, result));
                });
            }
            Some(Action::Overlay(OverlayOutput::Selected(area))) => {
                let Some(Slot { content: Content::Overlay(o), .. }) = self.windows.get(&id) else { return };
                let cropped = o.capture().crop(area);
                let mode = self.overlay_mode;
                self.close_overlays();
                match cropped {
                    Ok(c) => self.finish_selection(el, mode, Arc::new(c)),
                    Err(err) => log::warn!("selección inválida: {err}"),
                }
            }
            Some(Action::Editor(out)) => self.on_editor_output(el, id, out),
            Some(Action::Pin(PinOutput::Close)) => self.close_window(id),
            Some(Action::Pin(PinOutput::StartDrag)) => {
                if let Some(s) = self.windows.get(&id) {
                    let _ = s.gui.window.drag_window();
                }
            }
            Some(Action::Pin(PinOutput::Copy(image))) => {
                match export::copy_to_clipboard(&Capture { image, scale: 1.0 }) {
                    Ok(()) => macos::play_sound("Pop"),
                    Err(err) => log::error!("no se pudo copiar: {err:#}"),
                }
            }
        }
    }

    fn on_editor_output(&mut self, el: &ActiveEventLoop, id: WindowId, out: EditorOutput) {
        let Some(slot) = self.windows.get_mut(&id) else { return };
        let Content::Editor(editor) = &mut slot.content else { return };
        let ctx = slot.gui.ctx().clone();
        let scale = slot.gui.window.scale_factor();

        match out {
            EditorOutput::None => {}
            EditorOutput::Close => self.close_window(id),
            EditorOutput::Copy(image) => match export::copy_to_clipboard(&Capture { image, scale }) {
                Ok(()) => {
                    editor.set_status("Copiado al portapapeles", &ctx);
                    macos::play_sound("Pop");
                }
                Err(err) => editor.set_status(format!("No se pudo copiar: {err}"), &ctx),
            },
            EditorOutput::Save(image) => match save_png(&image) {
                Ok(path) => editor.set_status(format!("Guardado en {}", path.display()), &ctx),
                Err(err) => editor.set_status(format!("No se pudo guardar: {err:#}"), &ctx),
            },
            EditorOutput::Ocr(image) => match ocr::recognize_text(&image) {
                Ok(t) if !t.trim().is_empty() => {
                    copy_text(&t);
                    let n = t.chars().count();
                    editor.set_status(format!("Texto copiado ({n} caracteres)"), &ctx);
                }
                Ok(_) => editor.set_status("No se encontró texto", &ctx),
                Err(err) => editor.set_status(format!("Falló el OCR: {err:#}"), &ctx),
            },
            EditorOutput::Pin(image) => {
                let near = slot
                    .gui
                    .window
                    .outer_position()
                    .ok()
                    .map(|p| p.to_logical::<f64>(scale))
                    .map(|p| LogicalPosition::new(p.x + 40.0, p.y + 40.0));
                self.close_window(id);
                self.open_pin(el, image, scale, near);
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        // En macOS el ícono de la barra de menú debe crearse con el bucle ya iniciado.
        if cause == StartCause::Init && self.tray.is_none() {
            match tray::build() {
                Ok(tray) => self.tray = Some(tray),
                Err(err) => log::error!("no se pudo crear el ícono de la barra de menú: {err:#}"),
            }
            // Pedir el permiso de Grabación de pantalla al abrir, no en la primera captura:
            // así ScreenScope aparece de inmediato en Ajustes y macOS muestra su aviso.
            // (macOS solo muestra el aviso una vez; después esta llamada no hace nada visible.)
            if !capture::has_permission() {
                log::info!("sin permiso de Grabación de pantalla: pidiéndolo");
                capture::request_permission();
            }
            // Buscar actualizaciones al abrir (con un pequeño margen) y cada 6 horas.
            if updater::enabled() {
                let proxy = self.proxy.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    loop {
                        let result = updater::check();
                        if proxy.send_event(AppEvent::UpdateChecked { manual: false, result }).is_err() {
                            break;
                        }
                        std::thread::sleep(updater::CHECK_EVERY);
                    }
                });
            }
            if let Some(path) = self.open_on_start.take() {
                match image::open(&path) {
                    Ok(img) => {
                        let capture = Capture { image: img.to_rgba8(), scale: 2.0 };
                        self.open_editor(el, Arc::new(capture));
                    }
                    Err(err) => log::error!("no se pudo abrir {}: {err}", path.display()),
                }
            }
        }
    }

    fn resumed(&mut self, _el: &ActiveEventLoop) {}

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => self.redraw(el, id),
            WindowEvent::CloseRequested => {
                if self.windows.get(&id).is_some_and(|s| matches!(s.content, Content::Overlay(_))) {
                    self.close_overlays();
                } else {
                    self.close_window(id);
                }
            }
            other => {
                let (Some(gpu), Some(slot)) = (self.gpu.as_ref(), self.windows.get_mut(&id)) else { return };
                if slot.gui.on_event(gpu, &other) {
                    slot.gui.window.request_redraw();
                }
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::HotKey(ev) if ev.state == HotKeyState::Pressed => {
                if ev.id == self.hotkeys.escape.id() {
                    self.close_overlays();
                    return;
                }
                let mode = if ev.id == self.hotkeys.area.id() {
                    Mode::Area
                } else if ev.id == self.hotkeys.full.id() {
                    Mode::FullScreen
                } else if ev.id == self.hotkeys.text.id() {
                    Mode::Text
                } else {
                    return;
                };
                self.start_capture(mode);
            }
            AppEvent::HotKey(_) => {}
            AppEvent::Menu(ev) => {
                let Some((_, ids)) = &self.tray else { return };
                if ev.id == ids.about {
                    self.open_about(el);
                } else if ev.id == *ids.check_updates.id() {
                    ids.check_updates.set_text("Buscando actualizaciones…");
                    ids.check_updates.set_enabled(false);
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        let result = updater::check();
                        let _ = proxy.send_event(AppEvent::UpdateChecked { manual: true, result });
                    });
                } else if ev.id == *ids.install_update.id() {
                    self.install_update();
                } else if ev.id == ids.capture_area {
                    self.start_capture(Mode::Area);
                } else if ev.id == ids.capture_full {
                    self.start_capture(Mode::FullScreen);
                } else if ev.id == ids.capture_text {
                    self.start_capture(Mode::Text);
                } else if ev.id == ids.capture_window {
                    self.start_capture(Mode::Window);
                } else if ev.id == ids.open_folder {
                    let dir = save_dir();
                    let _ = std::fs::create_dir_all(&dir);
                    let _ = std::process::Command::new("open").arg(dir).spawn();
                } else if ev.id == *ids.launch_at_login.id() {
                    // muda ya invirtió la marca; aplicamos el nuevo estado.
                    let wanted = ids.launch_at_login.is_checked();
                    match macos::set_launch_at_login(wanted) {
                        Ok(state) => ids.launch_at_login.set_checked(state),
                        Err(err) => {
                            log::warn!("no se pudo cambiar el inicio automático: {err}");
                            ids.launch_at_login.set_checked(!wanted);
                        }
                    }
                } else if ev.id == ids.quit {
                    el.exit();
                }
            }
            AppEvent::Captured(mode, result) => self.on_captured(el, mode, result),
            AppEvent::UpdateChecked { manual, result } => self.on_update_checked(manual, result),
            AppEvent::UpdateReady(result) => match result {
                Ok(script) => match updater::launch_installer(&script) {
                    // El script espera a que ScreenScope se cierre, reemplaza la app y la abre.
                    Ok(()) => el.exit(),
                    Err(err) => self.update_failed(&format!("{err:#}")),
                },
                Err(err) => self.update_failed(&format!("{err:#}")),
            },
            AppEvent::WindowCaptured(mode, result) => match result {
                Ok(capture) => self.finish_selection(el, mode, Arc::new(capture)),
                Err(err) => log::error!("no se pudo capturar la ventana: {err:#}"),
            },
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Despertar solo cuando alguna ventana pidió redibujar más tarde.
        let now = Instant::now();
        let mut next: Option<Instant> = None;
        for slot in self.windows.values_mut() {
            if let Some(at) = slot.gui.repaint_at {
                if at <= now {
                    slot.gui.repaint_at = None;
                    slot.gui.window.request_redraw();
                } else {
                    next = Some(next.map_or(at, |n| n.min(at)));
                }
            }
        }
        el.set_control_flow(match next {
            Some(at) => ControlFlow::WaitUntil(at),
            None => ControlFlow::Wait,
        });
    }
}

/// Ventanas que se ven en una pantalla, con su posición relativa a ella (en puntos).
fn window_hints(windows: &[capture::WindowInfo], display: objc2_core_foundation::CGRect) -> Vec<WindowHint> {
    let (dx, dy) = (display.origin.x, display.origin.y);
    let (dw, dh) = (display.size.width, display.size.height);
    windows
        .iter()
        .filter(|w| {
            let f = w.frame;
            f.origin.x < dx + dw
                && f.origin.x + f.size.width > dx
                && f.origin.y < dy + dh
                && f.origin.y + f.size.height > dy
        })
        .map(|w| WindowHint {
            id: w.id as u64,
            rect: egui::Rect::from_min_size(
                egui::pos2((w.frame.origin.x - dx) as f32, (w.frame.origin.y - dy) as f32),
                egui::vec2(w.frame.size.width as f32, w.frame.size.height as f32),
            ),
            label: w.label(),
        })
        .collect()
}

fn save_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Pictures").join("ScreenScope")
}

fn save_png(image: &RgbaImage) -> Result<PathBuf> {
    let dir = save_dir();
    std::fs::create_dir_all(&dir).with_context(|| format!("no se pudo crear {}", dir.display()))?;
    let name = chrono::Local::now().format("ScreenScope %Y-%m-%d a las %H.%M.%S.png").to_string();
    let path = dir.join(name);
    image.save_with_format(&path, image::ImageFormat::Png)?;
    Ok(path)
}

fn copy_text(text: &str) {
    if let Err(err) = export::copy_text_to_clipboard(text) {
        log::error!("no se pudo copiar el texto: {err}");
    }
}

fn open_permission_settings() {
    let url = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";
    let _ = std::process::Command::new("open").arg(url).spawn();
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    // Modo de diagnóstico: captura todas las pantallas, guarda PNG y sale.
    if let Some(dir) = std::env::args().skip_while(|a| a != "--test-capture").nth(1) {
        return test_capture(std::path::Path::new(&dir));
    }
    // Diagnóstico: dibuja una vista fuera de pantalla.
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--snapshot") {
        let get = |k: usize| args.get(i + k).map(String::as_str).context("uso: --snapshot editor|overlay|pin <entrada.png> <salida.png>");
        return snapshot::run(get(1)?, get(2)?, get(3)?);
    }
    // Diagnóstico: busca e instala una actualización sin pasar por el menú.
    if std::env::args().any(|a| a == "--test-update") {
        println!("versión actual: v{}", updater::current_version());
        match updater::check()? {
            None => println!("al día"),
            Some(m) => {
                println!("disponible: v{} (firma verificada)", m.version);
                let script = updater::prepare_install(&m)?;
                println!("preparada; instalador: {}", script.display());
                updater::launch_installer(&script)?;
            }
        }
        return Ok(());
    }
    // Diagnóstico: lista las ventanas visibles (de adelante hacia atrás).
    if std::env::args().any(|a| a == "--test-windows") {
        for w in capture::list_windows() {
            let f = w.frame;
            println!("{:>6}  {:>5.0},{:<5.0} {:>5.0}×{:<5.0}  {}", w.id, f.origin.x, f.origin.y, f.size.width, f.size.height, w.label());
        }
        return Ok(());
    }
    // Diagnóstico: OCR sobre un PNG.
    if let Some(path) = std::env::args().skip_while(|a| a != "--test-ocr").nth(1) {
        let img = image::open(&path).with_context(|| format!("no se pudo abrir {path}"))?.to_rgba8();
        println!("{}", ocr::recognize_text(&img)?);
        return Ok(());
    }
    // Diagnóstico: abre el editor con un PNG (sin capturar la pantalla).
    let demo_image = std::env::args().skip_while(|a| a != "--open").nth(1);

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        // Accessory = sin ícono en el Dock; solo el de la barra de menú.
        .with_activation_policy(ActivationPolicy::Accessory)
        .build()
        .context("no se pudo crear el bucle de eventos")?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let proxy = event_loop.create_proxy();
    let p = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |ev| {
        let _ = p.send_event(AppEvent::HotKey(ev));
    }));
    let p = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |ev| {
        let _ = p.send_event(AppEvent::Menu(ev));
    })));

    let manager = GlobalHotKeyManager::new().context("no se pudieron iniciar los atajos globales")?;
    let cmd_shift = Modifiers::META | Modifiers::SHIFT;
    let hotkeys = Hotkeys {
        area: HotKey::new(Some(cmd_shift), Code::Digit2),
        full: HotKey::new(Some(cmd_shift), Code::Digit1),
        text: HotKey::new(Some(cmd_shift | Modifiers::ALT), Code::Digit2),
        escape: HotKey::new(None, Code::Escape),
    };
    for (hk, name) in [(hotkeys.area, "⌘⇧2"), (hotkeys.full, "⌘⇧1"), (hotkeys.text, "⌥⌘⇧2")] {
        if let Err(err) = manager.register(hk) {
            log::warn!("no se pudo registrar {name} (¿lo usa otra app?): {err}");
        }
    }

    let mut app = App {
        proxy,
        hotkeys,
        hotkey_manager: manager,
        escape_grabbed: false,
        tray: None,
        gpu: None,
        windows: HashMap::new(),
        overlay_mode: Mode::Area,
        capturing: false,
        open_on_start: demo_image.map(PathBuf::from),
        pending_update: None,
        installing_update: false,
    };
    log::info!("ScreenScope listo. ⌘⇧2 área · ⌘⇧1 pantalla completa · ⌥⌘⇧2 texto (OCR)");
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn test_capture(dir: &std::path::Path) -> Result<()> {
    log::info!("permiso de grabación de pantalla: {}", capture::has_permission());
    let start = Instant::now();
    let displays = capture::capture_all_displays()?;
    log::info!("{} pantalla(s) capturada(s) en {:?}", displays.len(), start.elapsed());
    for (i, d) in displays.iter().enumerate() {
        let path = dir.join(format!("pantalla-{i}.png"));
        export::save_png(&d.capture, &path)?;
        log::info!(
            "  {} → {}x{} px, escala {}, marco {:?}",
            path.display(),
            d.capture.width(),
            d.capture.height(),
            d.capture.scale,
            d.frame
        );
    }
    Ok(())
}
