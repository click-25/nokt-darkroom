use super::*;

/// The plot can refresh independently of the photo, so it rotates its own texture pair.
#[derive(Debug)]
pub(super) struct HistogramPlot {
    pub uniforms: wgpu::Buffer,
    textures: [wgpu::Texture; 2],
    views: [wgpu::TextureView; 2],
    current: Option<usize>,
    pub light: bool,
}

impl HistogramPlot {
    pub fn new(
        ctx: &GpuContext,
        pipeline: &DevelopPipeline,
        dimensions: ImageDimensions,
    ) -> Result<Self, GpuError> {
        #[cfg(test)]
        let usage = wgpu::TextureUsages::COPY_SRC;
        #[cfg(not(test))]
        let usage = wgpu::TextureUsages::empty();
        let target = || pipeline.create_display_texture(ctx, HISTOGRAM_TEXTURE_DIMENSIONS, usage);
        let textures = [target()?, target()?];
        let views = textures
            .each_ref()
            .map(|t| t.create_view(&Default::default()));
        Ok(Self {
            uniforms: pipeline.create_plot_draw_uniform_buffer(
                ctx,
                "nokt-session-histogram-draw-uniforms",
                dimensions,
                HISTOGRAM_TEXTURE_DIMENSIONS,
            ),
            textures,
            views,
            current: None,
            light: false,
        })
    }

    pub fn next_target(&mut self) -> (&wgpu::TextureView, wgpu::Texture) {
        let slot = self.current.map_or(0, |i| 1 - i);
        self.current = Some(slot);
        (&self.views[slot], self.textures[slot].clone())
    }
}

impl ViewportSession {
    /// Repaint only the graph from the last computed bins. Before the first frame
    /// the palette is recorded without publishing a blank or stale graph.
    #[must_use]
    pub fn set_light_histogram(&mut self, light: bool) -> Option<wgpu::Texture> {
        let plot = &mut self.histogram;
        if plot.light == light {
            return None;
        }
        plot.light = light;
        // PlotDrawUniforms.params.w is the only lane that changes with the theme.
        self.ctx.queue().write_buffer(
            &plot.uniforms,
            3 * size_of::<f32>() as u64,
            bytemuck::bytes_of(&f32::from(light)),
        );
        plot.current?;
        let (view, texture) = plot.next_target();
        let mut encoder =
            self.ctx
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("nokt-histogram-theme"),
                });
        self.pipeline
            .draw_histogram(&mut encoder, &self.bind_groups.histogram_draw_bg, view);
        self.ctx.queue().submit([encoder.finish()]);
        Some(texture)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{readback_histogram, readback_texture_2d};

    #[test]
    fn theme_switch_reuses_bins_and_preserves_the_photo() -> Result<(), Box<dyn std::error::Error>>
    {
        let ctx = GpuContext::new_headless()?;
        let pipeline = Arc::new(DevelopPipeline::new(&ctx));
        let dims = ImageDimensions::new(3, 1);
        let channel = |bin: u8| f16::from_f32(nokt_color::srgb_to_linear(f32::from(bin) / 255.0));
        let source = [
            [f16::ZERO, f16::ZERO, f16::ZERO, f16::ONE],
            [channel(64), channel(128), channel(192), f16::ONE],
            [f16::ONE; 4],
        ];
        let mut session = ViewportSession::new(ctx.clone(), pipeline, dims, &source)?;
        let params = EditParams::neutral();
        let graph =
            |t: &wgpu::Texture| readback_texture_2d(&ctx, t, HISTOGRAM_TEXTURE_DIMENSIONS, 4);
        let initial = session.render_frame(&params, DisplayOptions::default());
        let photo = readback_texture_2d(&ctx, &initial.preview_texture, dims, 4)?;
        let bins = readback_histogram(&ctx, &session.histogram_buffer, dims)?;
        let dark = graph(&initial.histogram_texture)?;
        let light_tex = session
            .set_light_histogram(true)
            .ok_or("missing light graph")?;
        let light = graph(&light_tex)?;
        assert_eq!(graph(&initial.histogram_texture)?, dark);
        assert_eq!(
            readback_histogram(&ctx, &session.histogram_buffer, dims)?,
            bins
        );
        assert!(session.set_light_histogram(true).is_none());

        let pixel = |x: usize, y: usize| {
            let i = (y * HISTOGRAM_TEXTURE_DIMENSIONS.width as usize + x) * 4;
            [light[i], light[i + 1], light[i + 2]]
        };
        assert_eq!(pixel(10, 10), [255; 3]);
        assert!(pixel(0, 1)[2] > pixel(0, 1)[0]);
        assert!(pixel(255, 1)[0] > pixel(255, 1)[2]);
        for (x, channel) in [(64, 0), (128, 1), (192, 2)] {
            let rgb = pixel(x, 80);
            assert!(rgb[channel] > rgb[(channel + 1) % 3]);
            assert!(rgb[channel] > rgb[(channel + 2) % 3]);
        }

        let next = session.render_frame(&params, DisplayOptions::default());
        assert_eq!(
            readback_texture_2d(&ctx, &next.preview_texture, dims, 4)?,
            photo
        );
        assert_eq!(graph(&next.histogram_texture)?, light);
        session.replace_source_image(dims, &source)?;
        let replaced = session.render_frame(&params, DisplayOptions::default());
        assert_eq!(graph(&replaced.histogram_texture)?, light);
        let restored = session
            .set_light_histogram(false)
            .ok_or("missing dark graph")?;
        assert_eq!(graph(&restored)?, dark);
        Ok(())
    }
}
