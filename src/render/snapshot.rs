use eframe::egui::{self, ColorImage, Context, FullOutput, Vec2};
use eframe::egui_wgpu::{RenderState, Renderer, RendererOptions, ScreenDescriptor, wgpu};
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

pub const WINDOW_SIZE: [f32; 2] = [1440.0, 900.0];
pub const MIN_WINDOW_SIZE: [f32; 2] = [940.0, 650.0];

pub fn write(path: &Path, image: &ColorImage) -> Result<(), String> {
    write_png(
        path,
        image.as_raw(),
        image.resolution().map(|dimension| dimension as u32),
    )
}

fn write_png(path: &Path, rgba: &[u8], [width, height]: [u32; 2]) -> Result<(), String> {
    if let Some(parent) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    image::save_buffer_with_format(
        path,
        rgba,
        width,
        height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|error| error.to_string())
}

pub fn render(
    state: &RenderState,
    ctx: &Context,
    output: FullOutput,
    window_size: Vec2,
    path: &Path,
) -> Result<(), String> {
    let (rgba, size) = render_rgba(&state.device, &state.queue, ctx, output, window_size)?;
    write_png(path, &rgba, size)
}

/// Draws one frame offscreen and returns it as a PNG with its pixel size.
pub fn render_png(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    ctx: &Context,
    output: FullOutput,
    window_size: Vec2,
) -> Result<(Vec<u8>, [u32; 2]), String> {
    use image::ImageEncoder as _;
    let (rgba, [width, height]) = render_rgba(device, queue, ctx, output, window_size)?;
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|error| error.to_string())?;
    Ok((png, [width, height]))
}

struct ReadbackLayout {
    row_bytes: u32,
    stride: u32,
    buffer_size: u64,
}

fn readback_layout(
    [width, height]: [u32; 2],
    limits: &wgpu::Limits,
) -> Result<ReadbackLayout, String> {
    if width == 0 || height == 0 {
        return Err("Screenshot width and height must be at least one pixel.".into());
    }
    let max_side = limits.max_texture_dimension_2d;
    if width.max(height) > max_side {
        return Err(format!(
            "A {width} × {height} px screenshot exceeds the graphics device’s {max_side} px texture limit. Reduce the size or scale."
        ));
    }
    let row_bytes = width
        .checked_mul(4)
        .ok_or("The screenshot row is too wide for the graphics copy layout.")?;
    let stride = row_bytes
        .checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        .ok_or("The screenshot row is too wide for the graphics copy layout.")?;
    let buffer_size = u64::from(stride) * u64::from(height);
    if buffer_size > limits.max_buffer_size {
        return Err(format!(
            "A {width} × {height} px screenshot needs a {buffer_size}-byte readback buffer. The graphics device allows at most {} bytes. Reduce the size or scale.",
            limits.max_buffer_size
        ));
    }
    Ok(ReadbackLayout {
        row_bytes,
        stride,
        buffer_size,
    })
}

fn render_rgba(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    ctx: &Context,
    mut output: FullOutput,
    window_size: Vec2,
) -> Result<(Vec<u8>, [u32; 2]), String> {
    let scale = output.pixels_per_point;
    let width = (window_size.x * scale).round() as u32;
    let height = (window_size.y * scale).round() as u32;
    // A rejected frame still owns pending texture updates that must be discarded.
    let ReadbackLayout {
        row_bytes,
        stride,
        buffer_size,
    } = readback_layout([width, height], &device.limits())
        .inspect_err(|_| output.textures_delta.clear())?;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Screenshot target"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Screenshot readback"),
        size: buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut renderer = Renderer::new(device, format, RendererOptions::default());
    for (id, deltas) in output.textures_delta.set.drain() {
        for delta in deltas {
            renderer.update_texture(device, queue, id, &delta);
        }
    }
    output.textures_delta.clear();
    let primitives = ctx.tessellate(output.shapes, scale);
    let screen = ScreenDescriptor {
        size_in_pixels: [width, height],
        pixels_per_point: scale,
    };
    let prepared = renderer.update_buffers(device, queue, &mut encoder, &primitives, &screen);
    {
        let clear = egui::Rgba::from(crate::render::paint::BG).to_array();
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: clear[0].into(),
                        g: clear[1].into(),
                        b: clear[2].into(),
                        a: clear[3].into(),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        renderer.render(&mut pass.forget_lifetime(), &primitives, &screen);
    }
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: None,
            },
        },
        size,
    );
    let submission = queue.submit(prepared.into_iter().chain([encoder.finish()]));
    let slice = buffer.slice(..);
    let (sender, receiver) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    let timeout = Duration::from_secs(3);
    device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(timeout),
        })
        .map_err(|error| error.to_string())?;
    receiver
        .recv_timeout(timeout)
        .map_err(|error| error.to_string())?
        .map_err(|error| error.to_string())?;
    let mapped = slice
        .get_mapped_range()
        .map_err(|error| error.to_string())?;
    if stride == row_bytes {
        return Ok((mapped.to_vec(), [width, height]));
    }
    let row_bytes = row_bytes as usize;
    let mut rgba = Vec::with_capacity(row_bytes * height as usize);
    for row in mapped.chunks_exact(stride as usize) {
        rgba.extend_from_slice(&row[..row_bytes]);
    }
    Ok((rgba, [width, height]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_limits_include_both_texture_axes_and_aligned_readback_rows() {
        let mut limits = wgpu::Limits {
            max_texture_dimension_2d: 128,
            max_buffer_size: 1536,
            ..Default::default()
        };
        let layout = readback_layout([65, 3], &limits).unwrap();
        assert_eq!(
            (layout.row_bytes, layout.stride, layout.buffer_size),
            (260, 512, 1536)
        );
        limits.max_buffer_size -= 1;
        assert!(
            matches!(readback_layout([65, 3], &limits), Err(error) if error.contains("1536-byte readback"))
        );
        assert!(readback_layout([128, 1], &limits).is_ok());
        for size in [[129, 1], [1, 129]] {
            assert!(
                matches!(readback_layout(size, &limits), Err(error) if error.contains("128 px texture limit"))
            );
        }
        assert!(readback_layout([0, 1], &limits).is_err());
        assert!(readback_layout([1, 0], &limits).is_err());
    }
}
