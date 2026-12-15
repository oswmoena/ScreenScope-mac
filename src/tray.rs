//! Ícono y menú de la barra de menú de macOS.

use anyhow::Result;
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{CheckMenuItem, Menu, MenuId, MenuItem, PredefinedMenuItem},
};

/// Ids de los elementos del menú, para saber cuál se pulsó.
pub struct MenuIds {
    pub about: MenuId,
    pub capture_area: MenuId,
    pub capture_full: MenuId,
    pub capture_text: MenuId,
    pub capture_window: MenuId,
    pub open_folder: MenuId,
    pub launch_at_login: CheckMenuItem,
    pub quit: MenuId,
    /// "Buscar actualizaciones…": su texto muestra el resultado de la búsqueda.
    pub check_updates: MenuItem,
    /// "Actualizar a vX.Y.Z": solo está en el menú cuando hay una versión nueva.
    pub install_update: MenuItem,
    install_separator: PredefinedMenuItem,
    install_shown: bool,
    menu: Menu,
}

impl MenuIds {
    /// Muestra (u oculta) "Actualizar a vX.Y.Z" al principio del menú.
    pub fn show_update(&mut self, version: Option<&str>) {
        match version {
            Some(v) => {
                self.install_update.set_text(format!("Actualizar a v{v}…"));
                self.install_update.set_enabled(true);
                if !self.install_shown {
                    let _ = self.menu.insert_items(&[&self.install_update, &self.install_separator], 0);
                    self.install_shown = true;
                }
            }
            None if self.install_shown => {
                let _ = self.menu.remove(&self.install_update);
                let _ = self.menu.remove(&self.install_separator);
                self.install_shown = false;
            }
            None => {}
        }
    }
}

pub fn build() -> Result<(TrayIcon, MenuIds)> {
    let area = MenuItem::new("Capturar área            ⌘⇧2", true, None);
    let full = MenuItem::new("Capturar pantalla        ⌘⇧1", true, None);
    let text = MenuItem::new("Capturar texto (OCR)   ⌥⌘⇧2", true, None);
    let window = MenuItem::new("Capturar ventana        ⌘⇧2 y Espacio", true, None);
    let folder = MenuItem::new("Abrir carpeta de capturas", true, None);
    let login = CheckMenuItem::new(
        "Abrir al iniciar sesión",
        crate::macos::is_bundled(),
        crate::macos::launch_at_login(),
        None,
    );
    let quit = MenuItem::new("Salir de ScreenScope", true, None);
    let about = MenuItem::new("Acerca de ScreenScope", true, None);
    let check_updates = MenuItem::new("Buscar actualizaciones…", crate::updater::enabled(), None);
    let install_update = MenuItem::new("Actualizar", true, None);
    let menu = Menu::with_items(&[
        &about,
        &check_updates,
        &PredefinedMenuItem::separator(),
        &area,
        &window,
        &full,
        &text,
        &PredefinedMenuItem::separator(),
        &folder,
        &login,
        &PredefinedMenuItem::separator(),
        &quit,
    ])?;

    let tray = TrayIconBuilder::new()
        // "Template": macOS lo pinta en blanco/negro según el tema.
        .with_icon_templated(viewfinder_icon()?)
        .with_tooltip("ScreenScope · Full Metal Labs")
        .with_menu(Box::new(menu.clone()))
        .build()?;

    let ids = MenuIds {
        about: about.id().clone(),
        capture_area: area.id().clone(),
        capture_full: full.id().clone(),
        capture_text: text.id().clone(),
        capture_window: window.id().clone(),
        open_folder: folder.id().clone(),
        launch_at_login: login,
        quit: quit.id().clone(),
        check_updates,
        install_update,
        install_separator: PredefinedMenuItem::separator(),
        install_shown: false,
        menu,
    };
    Ok((tray, ids))
}

/// Dibuja un ícono de "visor" (cuatro esquinas y un punto) para no depender de archivos.
pub fn viewfinder_rgba(size: u32) -> Vec<u8> {
    let s = size as f32 / 36.0;
    let stroke = (3.0 * s).round().max(1.0) as u32;
    let arm = (11.0 * s).round() as u32;
    let pad = (4.0 * s).round() as u32;
    let dot = (2.0 * s).round() as u32;

    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let max = size - 1 - pad;
    for y in 0..size {
        for x in 0..size {
            let near = |v: u32, edge: u32| v.abs_diff(edge) < stroke;
            let in_arm = |v: u32| (pad..pad + arm).contains(&v) || (max + 1 - arm..=max).contains(&v);
            let inside = (pad..=max).contains(&x) && (pad..=max).contains(&y);
            let on_vertical = (near(x, pad) || near(x, max)) && in_arm(y);
            let on_horizontal = (near(y, pad) || near(y, max)) && in_arm(x);
            let center = x.abs_diff(size / 2) <= dot && y.abs_diff(size / 2) <= dot;
            if inside && (on_vertical || on_horizontal || center) {
                let i = ((y * size + x) * 4) as usize;
                rgba[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
    }
    rgba
}

fn viewfinder_icon() -> Result<Icon> {
    const SIZE: u32 = 36; // 18 pt @2x
    Ok(Icon::from_rgba(viewfinder_rgba(SIZE), SIZE, SIZE)?)
}
