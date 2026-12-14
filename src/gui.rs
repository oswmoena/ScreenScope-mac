//! Ventanas con egui dibujadas con wgpu (Metal).
//!
//! La GPU (`Gpu`) se crea al abrir la primera ventana y se libera cuando se
//! cierran todas, para que la app en reposo use la menor memoria posible.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use egui_wgpu::wgpu;
use winit::event::WindowEvent;
use winit::window::Window;

pub struct Gpu {
    instance: wgpu::Instance,
    adapter: Option<wgpu::Adapter>,
    device: Option<(wgpu::Device, wgpu::Queue)>,
}

impl Gpu {
    pub fn new() -> Self {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::METAL;
        Self { instance: wgpu::Instance::new(desc), adapter: None, device: None }
    }

    /// Crea (la primera vez) el adaptador y el dispositivo compatibles con `surface`.
    fn ensure(&mut self, surface: &wgpu::Surface<'_>) -> Result<()> {
        if self.device.is_some() {
            return Ok(());
        }
        let adapter = pollster::block_on(self.instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .context("no se encontró una GPU compatible")?;
        let device = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("screenscope"),
            ..Default::default()
        }))
        .context("no se pudo inicializar la GPU")?;
        self.adapter = Some(adapter);
        self.device = Some(device);
        Ok(())
    }

    fn adapter(&self) -> &wgpu::Adapter {
        self.adapter.as_ref().expect("GPU inicializada")
    }

    fn device(&self) -> &wgpu::Device {
        &self.device.as_ref().expect("GPU inicializada").0
    }

    fn queue(&self) -> &wgpu::Queue {
        &self.device.as_ref().expect("GPU inicializada").1
    }
}

pub struct GuiWindow {
    pub window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    ctx: egui::Context,
    state: egui_winit::State,
    renderer: egui_wgpu::Renderer,
    /// Cuándo egui pidió volver a dibujar (para animaciones y mensajes temporales).
    pub repaint_at: Option<Instant>,
    shown: bool,
}

impl GuiWindow {
    pub fn new(gpu: &mut Gpu, window: Arc<Window>) -> Result<Self> {
        let surface = gpu
            .instance
            .create_surface(window.clone())
            .context("no se pudo crear la superficie de dibujo")?;
        gpu.ensure(&surface)?;

        let size = window.inner_size();
        let caps = surface.get_capabilities(gpu.adapter());
        let format = egui_wgpu::preferred_framebuffer_format(&caps.formats)
            .context("formato de pantalla no soportado")?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(gpu.device(), &config);

        let ctx = egui::Context::default();
        ctx.set_visuals(egui::Visuals::dark());
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(gpu.device().limits().max_texture_dimension_2d as usize),
        );
        let renderer = egui_wgpu::Renderer::new(gpu.device(), format, egui_wgpu::RendererOptions::default());

        Ok(Self { window, surface, config, ctx, state, renderer, repaint_at: None, shown: false })
    }

    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
    }

    /// Pasa un evento a egui. Devuelve `true` si hay que redibujar.
    pub fn on_event(&mut self, gpu: &Gpu, event: &WindowEvent) -> bool {
        if let WindowEvent::Resized(size) = event {
            self.config.width = size.width.max(1);
            self.config.height = size.height.max(1);
            self.surface.configure(gpu.device(), &self.config);
        }
        self.state.on_window_event(&self.window, event).repaint
    }

    /// Ejecuta la interfaz y la dibuja. La ventana se muestra tras el primer
    /// cuadro para evitar un destello negro.
    pub fn redraw(&mut self, gpu: &Gpu, mut run_ui: impl FnMut(&mut egui::Ui)) {
        let input = self.state.take_egui_input(&self.window);
        let mut output = self.ctx.run_ui(input, |ui| run_ui(ui));
        self.state.handle_platform_output(&self.window, output.platform_output);

        let ppp = output.pixels_per_point;
        let jobs = self.ctx.tessellate(output.shapes, ppp);
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: ppp,
        };
        let (device, queue) = (gpu.device(), gpu.queue());
        // egui exige procesar (y vaciar) todos los cambios de texturas de cada cuadro.
        let mut textures = std::mem::take(&mut output.textures_delta);
        for (id, deltas) in textures.set.drain() {
            for delta in &deltas {
                self.renderer.update_texture(device, queue, id, delta);
            }
        }

        let drawn = self.paint(gpu, &jobs, &screen);
        for id in textures.free.drain() {
            self.renderer.free_texture(&id);
        }
        // Mostrar tras el primer cuadro (o si una ventana oculta no recibe cuadros).
        if !self.shown {
            self.shown = true;
            self.window.set_visible(true);
        }
        if !drawn {
            self.window.request_redraw();
            return;
        }

        // ¿Cuándo quiere egui el próximo cuadro?
        let delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|v| v.repaint_delay)
            .unwrap_or(Duration::MAX);
        if delay.is_zero() {
            self.window.request_redraw();
            self.repaint_at = None;
        } else if delay < Duration::from_secs(3600) {
            self.repaint_at = Some(Instant::now() + delay);
        } else {
            self.repaint_at = None;
        }
    }

    /// Dibuja los triángulos de egui en la ventana. Devuelve `false` si no hubo cuadro disponible.
    fn paint(&mut self, gpu: &Gpu, jobs: &[egui::ClippedPrimitive], screen: &egui_wgpu::ScreenDescriptor) -> bool {
        let (device, queue) = (gpu.device(), gpu.queue());
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f) | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            other => {
                log::debug!("no se pudo obtener el cuadro: {other:?}");
                self.surface.configure(device, &self.config);
                return false;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let mut buffers = self.renderer.update_buffers(device, queue, &mut encoder, jobs, screen);
        {
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            self.renderer.render(&mut pass, jobs, screen);
        }
        buffers.push(encoder.finish());
        queue.submit(buffers);
        self.window.pre_present_notify();
        queue.present(frame);
        true
    }
}
