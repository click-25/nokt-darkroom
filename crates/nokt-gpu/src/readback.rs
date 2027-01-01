//! Striped GPU-to-CPU staging readback for full-resolution exports and headless tests only.
//!
//! Interactive preview paths must NEVER invoke functions in this module.

use std::sync::mpsc;

use nokt_types::{HistogramData, ImageDimensions};

use crate::{GpuContext, GpuError, HISTOGRAM_BIN_COUNT};

fn padded_bytes_per_row(width: u32, bytes_per_pixel: u32) -> u32 {
    let unpadded = width.saturating_mul(bytes_per_pixel);
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    unpadded.div_ceil(align).saturating_mul(align)
}

pub(crate) fn readback_texture_2d(
    ctx: &GpuContext,
    texture: &wgpu::Texture,
    dimensions: ImageDimensions,
    bytes_per_pixel: u32,
) -> Result<Vec<u8>, GpuError> {
    let unpadded_row = dimensions.width.saturating_mul(bytes_per_pixel);
    let padded_row = padded_bytes_per_row(dimensions.width, bytes_per_pixel);
    // Export and headless only. Large 16-bit frames can exceed max_buffer_size.
    let budget = ctx.device().limits().max_buffer_size.min(64 * 1024 * 1024);
    let stripe = (budget / u64::from(padded_row)) as u32;
    if stripe == 0 {
        return Err(GpuError::ReadbackFailed(
            "Row exceeds staging capacity".into(),
        ));
    }
    let total_size = u64::from(padded_row) * u64::from(stripe.min(dimensions.height));
    let staging = ctx.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("nokt-headless-texture-readback"),
        size: total_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut output =
        Vec::with_capacity((unpadded_row as usize).saturating_mul(dimensions.height as usize));
    for y in (0..dimensions.height).step_by(stripe as usize) {
        let rows = stripe.min(dimensions.height - y);
        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nokt-readback-encoder"),
            });

        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row),
                    rows_per_image: Some(rows),
                },
            },
            wgpu::Extent3d {
                width: dimensions.width,
                height: rows,
                depth_or_array_layers: 1,
            },
        );

        ctx.queue().submit(std::iter::once(encoder.finish()));

        let slice = staging.slice(..u64::from(rows) * u64::from(padded_row));
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = ctx.device().poll(wgpu::PollType::wait_indefinitely());

        rx.recv()
            .map_err(|err| GpuError::ReadbackFailed(err.to_string()))?
            .map_err(|err| GpuError::ReadbackFailed(err.to_string()))?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|err| GpuError::ReadbackFailed(err.to_string()))?;
        for row in 0..rows {
            let start = (row as usize).saturating_mul(padded_row as usize);
            let end = start.saturating_add(unpadded_row as usize);
            output.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        staging.unmap();
    }
    Ok(output)
}

pub(crate) fn readback_histogram(
    ctx: &GpuContext,
    histogram_buf: &wgpu::Buffer,
    dimensions: ImageDimensions,
) -> Result<HistogramData, GpuError> {
    let byte_size = (HISTOGRAM_BIN_COUNT * std::mem::size_of::<u32>()) as u64;
    let staging = ctx.device().create_buffer(&wgpu::BufferDescriptor {
        label: Some("nokt-headless-histogram-readback"),
        size: byte_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    let mut encoder = ctx
        .device()
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("nokt-histogram-readback-encoder"),
        });
    encoder.copy_buffer_to_buffer(histogram_buf, 0, &staging, 0, byte_size);
    ctx.queue().submit(std::iter::once(encoder.finish()));

    let slice = staging.slice(..);
    let (tx, rx) = mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |res| {
        let _ = tx.send(res);
    });
    let _ = ctx.device().poll(wgpu::PollType::wait_indefinitely());

    rx.recv()
        .map_err(|err| GpuError::ReadbackFailed(err.to_string()))?
        .map_err(|err| GpuError::ReadbackFailed(err.to_string()))?;

    let mapped = slice
        .get_mapped_range()
        .map_err(|err| GpuError::ReadbackFailed(err.to_string()))?;
    let words: &[u32] = bytemuck::cast_slice(&mapped);

    let mut data = HistogramData {
        total_pixels: dimensions.width.saturating_mul(dimensions.height),
        ..HistogramData::default()
    };
    data.red.copy_from_slice(&words[0..256]);
    data.green.copy_from_slice(&words[256..512]);
    data.blue.copy_from_slice(&words[512..768]);
    data.luma.copy_from_slice(&words[768..1024]);

    drop(mapped);
    staging.unmap();
    Ok(data)
}
