use super::*;

impl DevelopPipeline {
    /// Allocates an isolated session-owned uniform buffer for [`DevelopUniforms`].
    #[must_use]
    pub(crate) fn create_develop_uniform_buffer(
        &self,
        ctx: &GpuContext,
        size: u64,
    ) -> wgpu::Buffer {
        ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("nokt-session-develop-uniforms"),
            size: size.max(DevelopUniforms::MIN_BYTES),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Allocates an isolated session-owned uniform buffer for [`DisplayUniforms`].
    #[must_use]
    pub fn create_display_uniform_buffer(&self, ctx: &GpuContext) -> wgpu::Buffer {
        let buf = ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("nokt-session-display-uniforms"),
            size: std::mem::size_of::<DisplayUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let init = DisplayUniforms::from_options(DisplayOptions::default());
        ctx.queue().write_buffer(&buf, 0, bytemuck::bytes_of(&init));
        buf
    }

    /// Allocates and initializes a session-owned uniform buffer for histogram or curve plots.
    #[must_use]
    pub fn create_plot_draw_uniform_buffer(
        &self,
        ctx: &GpuContext,
        label: &str,
        source_dimensions: ImageDimensions,
        plot_dimensions: ImageDimensions,
    ) -> wgpu::Buffer {
        let buf = ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: std::mem::size_of::<PlotDrawUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let payload = PlotDrawUniforms {
            params: [
                source_dimensions.pixel_count() as f32,
                plot_dimensions.width as f32,
                plot_dimensions.height as f32,
                0.0,
            ],
        };
        ctx.queue()
            .write_buffer(&buf, 0, bytemuck::bytes_of(&payload));
        buf
    }

    /// Uploads a scene-linear `Rgba16Float` pixel buffer to GPU VRAM.
    pub fn create_source_texture(
        &self,
        ctx: &GpuContext,
        dimensions: ImageDimensions,
        linear_f16_bytes: &[u8],
    ) -> Result<wgpu::Texture, GpuError> {
        if dimensions.is_empty()
            || dimensions.width.max(dimensions.height)
                > ctx.device().limits().max_texture_dimension_2d
        {
            return Err(GpuError::InvalidDimensions {
                width: dimensions.width,
                height: dimensions.height,
            });
        }
        let expected = dimensions.pixel_count().saturating_mul(8);
        if linear_f16_bytes.len() != expected {
            return Err(GpuError::BufferSizeMismatch {
                actual: linear_f16_bytes.len(),
                expected,
            });
        }

        let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("nokt-linear-source-f16"),
            size: wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: LINEAR_WORKING_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        ctx.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            linear_f16_bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(dimensions.width.saturating_mul(8)),
                rows_per_image: Some(dimensions.height),
            },
            wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
        );

        Ok(texture)
    }

    /// Allocates the intermediate scene-linear `Rgba16Float` graded render target.
    pub fn create_graded_texture(
        &self,
        ctx: &GpuContext,
        dimensions: ImageDimensions,
    ) -> Result<wgpu::Texture, GpuError> {
        if dimensions.is_empty()
            || dimensions.width.max(dimensions.height)
                > ctx.device().limits().max_texture_dimension_2d
        {
            return Err(GpuError::InvalidDimensions {
                width: dimensions.width,
                height: dimensions.height,
            });
        }

        Ok(ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("nokt-linear-graded-f16"),
            size: wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: LINEAR_WORKING_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        }))
    }

    /// One byte per source pixel. Only the display pass consumes the coverage plane.
    pub(crate) fn create_coverage_view(
        &self,
        ctx: &GpuContext,
        dimensions: ImageDimensions,
    ) -> Result<wgpu::TextureView, GpuError> {
        Ok(self
            .create_output(
                ctx,
                dimensions,
                wgpu::TextureUsages::empty(),
                wgpu::TextureFormat::R8Unorm,
            )?
            .create_view(&wgpu::TextureViewDescriptor::default()))
    }

    /// Allocates a display presentation texture (`Rgba8Unorm`) for zero-copy Slint import or export.
    pub fn create_display_texture(
        &self,
        ctx: &GpuContext,
        dimensions: ImageDimensions,
        extra_usage: wgpu::TextureUsages,
    ) -> Result<wgpu::Texture, GpuError> {
        self.create_output(ctx, dimensions, extra_usage, DISPLAY_TEXTURE_FORMAT)
    }
    pub(crate) fn create_output(
        &self,
        ctx: &GpuContext,
        dimensions: ImageDimensions,
        extra_usage: wgpu::TextureUsages,
        format: wgpu::TextureFormat,
    ) -> Result<wgpu::Texture, GpuError> {
        if dimensions.is_empty()
            || dimensions.width.max(dimensions.height)
                > ctx.device().limits().max_texture_dimension_2d
        {
            return Err(GpuError::InvalidDimensions {
                width: dimensions.width,
                height: dimensions.height,
            });
        }

        Ok(ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("nokt-display-output"),
            size: wgpu::Extent3d {
                width: dimensions.width,
                height: dimensions.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | extra_usage,
            view_formats: &[],
        }))
    }

    /// Allocates the 1024-bin (`4 x 256 u32`) GPU compute histogram storage buffer.
    #[must_use]
    pub fn create_histogram_buffer(&self, ctx: &GpuContext) -> wgpu::Buffer {
        ctx.device().create_buffer(&wgpu::BufferDescriptor {
            label: Some("nokt-histogram-vram-buffer"),
            size: (HISTOGRAM_BIN_COUNT * std::mem::size_of::<u32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    /// Allocates a 2D striped 3D LUT texture or a minimal identity texture when no LUT is loaded.
    #[must_use]
    pub fn create_lut_texture(
        &self,
        ctx: &GpuContext,
        lut: Option<&CubeLut>,
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let (size, pixels) = match lut {
            Some(lut) => (lut.size(), lut.texture_pixels()),
            None => (
                2,
                vec![
                    [0., 0., 0., 1.],
                    [1., 0., 0., 1.],
                    [0., 1., 0., 1.],
                    [1., 1., 0., 1.],
                    [0., 0., 1., 1.],
                    [1., 0., 1., 1.],
                    [0., 1., 1., 1.],
                    [1., 1., 1., 1.],
                ],
            ),
        };
        let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("nokt-lut-3d-strip"),
            size: wgpu::Extent3d {
                width: size,
                height: size * size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let bytes: &[u8] = bytemuck::cast_slice(&pixels);
        ctx.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size * 16),
                rows_per_image: Some(size * size),
            },
            wgpu::Extent3d {
                width: size,
                height: size * size,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        (texture, view)
    }
}
