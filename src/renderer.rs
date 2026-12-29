//! Контекст OpenGL, буферы кадра и отрисовка egui в текстуру.

use glow::HasContext as _;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::Unit;

/// Во сколько раз рисуем крупнее окна: сглаживает края линий и заливок.
/// Мордашка маленькая — ей можно побольше, настройкам хватает и 1.
pub(crate) fn supersample(kind: crate::Kind) -> u32 {
    match kind {
        crate::Kind::Mascot => 3,
        crate::Kind::Bubble => 2,
        crate::Kind::Settings => 2,
    }
}

pub(crate) struct Shared {
    _context: glutin::context::PossiblyCurrentContext,
    _surface: glutin::surface::Surface<glutin::surface::WindowSurface>,
    _helper: Window,
    pub(crate) gl: std::sync::Arc<glow::Context>,
}

impl Shared {
    /// Контекст создаётся на скрытом окне: рисуем всё равно в текстуру.
    pub(crate) fn new(event_loop: &ActiveEventLoop) -> Option<Self> {
        use glutin::context::{ContextAttributesBuilder, NotCurrentGlContext};
        use glutin::display::{DisplayApiPreference, GlDisplay};
        use glutin::prelude::*;
        use glutin::surface::{GlSurface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

        let helper = event_loop
            .create_window(
                Window::default_attributes()
                    .with_visible(false)
                    .with_title("morda-wow-gl")
                    .with_inner_size(winit::dpi::PhysicalSize::new(2, 2)),
            )
            .ok()?;
        unsafe {
            let window_handle = helper.window_handle().ok()?.as_raw();
            let display_handle = helper.display_handle().ok()?.as_raw();
            let display = glutin::display::Display::new(
                display_handle,
                DisplayApiPreference::Wgl(Some(window_handle)),
            )
            .ok()?;
            let template = glutin::config::ConfigTemplateBuilder::new()
                .with_alpha_size(8)
                .with_transparency(true)
                .build();
            let config = display
                .find_configs(template)
                .ok()?
                .reduce(|best, config| {
                    if config.num_samples() > best.num_samples() {
                        config
                    } else {
                        best
                    }
                })?;
            let attributes = ContextAttributesBuilder::new()
                .with_context_api(glutin::context::ContextApi::OpenGl(Some(
                    glutin::context::Version::new(3, 3),
                )))
                .build(Some(window_handle));
            let not_current = display.create_context(&config, &attributes).ok()?;
            let surface_attributes = SurfaceAttributesBuilder::<WindowSurface>::new().build(
                window_handle,
                std::num::NonZeroU32::new(2).unwrap(),
                std::num::NonZeroU32::new(2).unwrap(),
            );
            let surface = display
                .create_window_surface(&config, &surface_attributes)
                .ok()?;
            let context = not_current.make_current(&surface).ok()?;
            let _ = surface.set_swap_interval(&context, SwapInterval::DontWait);
            let gl = glow::Context::from_loader_function(|name| {
                let name = std::ffi::CString::new(name).unwrap();
                display.get_proc_address(name.as_c_str())
            });
            Some(Self {
                _context: context,
                _surface: surface,
                _helper: helper,
                gl: std::sync::Arc::new(gl),
            })
        }
    }
}

pub(crate) fn render_frame(
    gl: &std::sync::Arc<glow::Context>,
    unit: &mut Unit,
    output: &egui::FullOutput,
) -> Vec<u8> {
    let (width, height) = unit.size;
    let big_width = width * unit.ss;
    let big_height = height * unit.ss;
    let primitives = unit
        .ctx
        .tessellate(output.shapes.clone(), output.pixels_per_point);

    unsafe {
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(unit.framebuffer));

        gl.viewport(0, 0, big_width as i32, big_height as i32);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
    }
    unit.painter.paint_and_update_textures(
        [big_width, big_height],
        output.pixels_per_point,
        &primitives,
        &output.textures_delta,
    );
    let need = (big_width * big_height * 4) as usize;
    if unit.pixels.len() != need {
        unit.pixels.resize(need, 0);
    }
    unsafe {
        gl.read_pixels(
            0,
            0,
            big_width as i32,
            big_height as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut unit.pixels)),
        );
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    }
    downsample(&unit.pixels, big_width, height, width, unit.ss)
}

/// Уменьшает кадр в `factor` раз усреднением — так пропадают лесенки.
/// После усреднения текст чуть мягчает, поэтому добавляем лёгкое обострение.
fn downsample(big: &[u8], big_width: u32, height: u32, width: u32, factor: u32) -> Vec<u8> {
    if factor == 1 {
        return big.to_vec();
    }
    let factor = factor as usize;
    let sample_count = (factor * factor) as u32;
    let mut small = vec![0u8; (width * height * 4) as usize];
    for y in 0..height as usize {
        for x in 0..width as usize {
            let mut sum = [0u32; 4];
            for sy in 0..factor {
                for sx in 0..factor {
                    let bx = x * factor + sx;
                    let by = y * factor + sy;
                    if bx >= big_width as usize {
                        continue;
                    }
                    let index = (by * big_width as usize + bx) * 4;
                    for channel in 0..4 {
                        sum[channel] += big[index + channel] as u32;
                    }
                }
            }
            let out = (y * width as usize + x) * 4;
            for channel in 0..4 {
                small[out + channel] = (sum[channel] / sample_count) as u8;
            }
        }
    }
    sharpen(&mut small, width as usize, height as usize, 0.35);
    small
}

/// Небольшое обострение (unsharp mask): возвращает тексту края, не трогая альфу.
fn sharpen(pixels: &mut [u8], width: usize, height: usize, strength: f32) {
    if width < 3 || height < 3 {
        return;
    }
    let source = pixels.to_vec();
    let at = |x: usize, y: usize, channel: usize| -> f32 {
        source[(y * width + x) * 4 + channel] as f32
    };
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let index = (y * width + x) * 4;
            for channel in 0..3 {
                let sum = at(x - 1, y, channel)
                    + at(x + 1, y, channel)
                    + at(x, y - 1, channel)
                    + at(x, y + 1, channel);
                let blurred = sum / 4.0;
                let value = at(x, y, channel);
                let sharpened = value + (value - blurred) * strength;
                pixels[index + channel] = sharpened.clamp(0.0, 255.0) as u8;
            }
        }
    }
}

pub(crate) unsafe fn create_target(
    gl: &glow::Context,
    width: u32,
    height: u32,
    factor: u32,
) -> (glow::Framebuffer, glow::Texture) {
    let big_width = width * factor;
    let big_height = height * factor;
    let texture = gl.create_texture().expect("текстура");
    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
    gl.tex_image_2d(
        glow::TEXTURE_2D,
        0,
        glow::RGBA8 as i32,
        big_width as i32,
        big_height as i32,
        0,
        glow::RGBA,
        glow::UNSIGNED_BYTE,
        glow::PixelUnpackData::Slice(None),
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MIN_FILTER,
        glow::NEAREST as i32,
    );
    gl.tex_parameter_i32(
        glow::TEXTURE_2D,
        glow::TEXTURE_MAG_FILTER,
        glow::NEAREST as i32,
    );
    let framebuffer = gl.create_framebuffer().expect("фреймбуфер");
    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
    gl.framebuffer_texture_2d(
        glow::FRAMEBUFFER,
        glow::COLOR_ATTACHMENT0,
        glow::TEXTURE_2D,
        Some(texture),
        0,
    );
    gl.bind_framebuffer(glow::FRAMEBUFFER, None);
    (framebuffer, texture)
}

/// Освобождает буфер кадра и его текстуру: иначе они копятся при каждом
/// изменении размера или пересоздании окна.
pub(crate) unsafe fn release_target(
    gl: &glow::Context,
    framebuffer: glow::Framebuffer,
    texture: glow::Texture,
) {
    gl.delete_framebuffer(framebuffer);
    gl.delete_texture(texture);
}
