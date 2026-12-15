//! Diagnóstico: dibuja una vista de egui fuera de pantalla y la guarda como PNG.
//! Sirve para revisar la interfaz sin abrir ventanas ni pedir permisos.
//!
//! Uso: `screenscope-mac --snapshot editor|overlay|pin <entrada.png> <salida.png>`

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use egui_wgpu::wgpu;
use screenscope_core::Capture;
use screenscope_core::ui::editor::Editor;
use screenscope_core::ui::overlay::SelectionOverlay;
use screenscope_core::ui::pin::PinView;

const PPP: f32 = 2.0;

type View = Box<dyn FnMut(&mut egui::Ui)>;

pub fn run(kind: &str, input: &str, output: &str) -> Result<()> {
    let image = image::open(input).with_context(|| format!("no se pudo abrir {input}"))?.to_rgba8();
    let capture = Arc::new(Capture { image, scale: PPP as f64 });

    let (size, mut view): (egui::Vec2, View) = match kind {
        "editor" | "editor-help" => {
            let mut editor = Editor::new(capture.clone());
            if let Ok(path) = std::env::var("SNAPSHOT_TEXT") {
                editor.add_annotation(screenscope_core::annotate::Annotation::Text {
                    pos: [60.0, 180.0],
                    text: path,
                    color: screenscope_core::annotate::Color::RED,
                    size: 72.0,
                });
            }
            let size = editor.preferred_size().max(egui::vec2(720.0, 360.0));
            (size, Box::new(move |ui| {
                let _ = editor.ui(ui);
            }))
        }
        "overlay" | "overlay-window" => {
            let mut overlay = SelectionOverlay::new(capture.clone()).with_windows(vec![
                screenscope_core::ui::overlay::WindowHint {
                    id: 1,
                    rect: egui::Rect::from_min_size(egui::pos2(60.0, 40.0), egui::vec2(160.0, 110.0)),
                    label: "Safari — Apple".into(),
                },
                screenscope_core::ui::overlay::WindowHint {
                    id: 2,
                    rect: egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(280.0, 160.0)),
                    label: "Terminal".into(),
                },
            ]);
            overlay.set_window_mode(kind == "overlay-window");
            let size = screenscope_core::ui::natural_size(&capture);
            (size, Box::new(move |ui| {
                let _ = overlay.ui(ui);
            }))
        }
        "about" => {
            let mut about = screenscope_core::ui::about::AboutView::new("ScreenScope", env!("CARGO_PKG_VERSION"));
            (screenscope_core::ui::about::AboutView::preferred_size(), Box::new(move |ui| {
                let _ = about.ui(ui);
            }))
        }
        "pin" => {
            let mut pin = PinView::new(capture.image.clone());
            let size = screenscope_core::ui::natural_size(&capture);
            (size, Box::new(move |ui| {
                let _ = pin.ui(ui);
            }))
        }
        other => bail!("vista desconocida: {other} (usa editor, editor-help, overlay, overlay-window, pin o about)"),
    };

    let (w, h) = ((size.x * PPP).round() as u32, (size.y * PPP).round() as u32);
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))?;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))?;
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let mut renderer = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());

    let ctx = egui::Context::default();
    ctx.set_visuals(egui::Visuals::dark());
    let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [w, h], pixels_per_point: PPP };
    let mut raw = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        ..Default::default()
    };
    raw.viewports.entry(egui::ViewportId::ROOT).or_default().native_pixels_per_point = Some(PPP);
    // Simular el mouse en el centro (para ver la lupa del overlay).
    raw.events.push(egui::Event::PointerMoved(egui::pos2(size.x * 0.45, size.y * 0.4)));
    if kind == "editor-help" {
        raw.events.push(egui::Event::Key {
            key: egui::Key::F1,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
    }

    // Varios cuadros: el primero carga texturas y fuentes.
    let mut jobs = Vec::new();
    for _ in 0..30 {
        let mut out = ctx.run_ui(raw.clone(), |ui| view(ui));
        raw.events.clear();
        let mut textures = std::mem::take(&mut out.textures_delta);
        for (id, deltas) in textures.set.drain() {
            for d in &deltas {
                renderer.update_texture(&device, &queue, id, d);
            }
        }
        for id in textures.free.drain() {
            renderer.free_texture(&id);
        }
        jobs = ctx.tessellate(out.shapes, PPP);
    }

    let view_tex = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let mut cmds = renderer.update_buffers(&device, &queue, &mut encoder, &jobs, &screen);
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view_tex,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &jobs, &screen);
    }

    // Copiar a un buffer legible (las filas deben estar alineadas a 256 bytes).
    let padded = (w * 4).div_ceil(256) * 256;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (padded * h) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: Some(h) },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    cmds.push(encoder.finish());
    queue.submit(cmds);

    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device.poll(wgpu::PollType::wait_indefinitely())?;
    let data = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("no se pudo leer la imagen: {e:?}"))?;
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for row in 0..h {
        let start = (row * padded) as usize;
        rgba.extend_from_slice(&data[start..start + (w * 4) as usize]);
    }
    drop(data);
    image::RgbaImage::from_raw(w, h, rgba).context("buffer inválido")?.save(output)?;
    println!("guardado en {output} ({w}x{h})");
    Ok(())
}
