//! Lazy per-source correction target shared by all downstream spatial taps.
use super::{passes::develop_attachment, *};
use std::sync::OnceLock;

#[derive(Debug)]
pub struct DevelopBindings {
    source: wgpu::TextureView,
    lut: wgpu::TextureView,
    buffer: wgpu::Buffer,
    direct: wgpu::BindGroup,
    corrected: OnceLock<(wgpu::TextureView, wgpu::BindGroup)>,
}

impl DevelopPipeline {
    #[must_use]
    pub fn create_develop_bind_group(
        &self,
        ctx: &GpuContext,
        source: &wgpu::TextureView,
        buffer: &wgpu::Buffer,
        lut: &wgpu::TextureView,
    ) -> DevelopBindings {
        DevelopBindings {
            source: source.clone(),
            lut: lut.clone(),
            buffer: buffer.clone(),
            direct: self.bind_input(ctx, source, buffer, lut, source),
            corrected: OnceLock::new(),
        }
    }

    fn bind_input(
        &self,
        ctx: &GpuContext,
        source_view: &wgpu::TextureView,
        develop_uniform_buffer: &wgpu::Buffer,
        lut_view: &wgpu::TextureView,
        input: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        ctx.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nokt-develop-bg"),
            layout: &self.develop_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(source_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: develop_uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.optical_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(lut_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(input),
                },
            ],
        })
    }

    /// Never sample a render attachment. Colour selections and the before view always
    /// see the original pixels, including when spatial filters use the corrected plane.
    pub(super) fn correct_source<'a>(
        &self,
        ctx: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        bindings: &'a DevelopBindings,
        uniforms: &DevelopUniforms,
    ) -> &'a wgpu::BindGroup {
        if uniforms.retouch.correction[..3] == [0.; 3] && uniforms.optics[..2] == [0.; 2] {
            return &bindings.direct;
        }
        let (view, group) = bindings.corrected.get_or_init(|| {
            let texture = ctx.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("nokt-corrected-linear"),
                size: bindings.source.texture().size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: LINEAR_WORKING_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let group = self.bind_input(
                ctx,
                &bindings.source,
                &bindings.buffer,
                &bindings.lut,
                &view,
            );
            (view, group)
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nokt-optical-correction"),
            color_attachments: &[Some(develop_attachment(view))],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.correction_pipeline);
        pass.set_bind_group(0, &bindings.direct, &[]);
        pass.draw(0..3, 0..1);
        group
    }
}
