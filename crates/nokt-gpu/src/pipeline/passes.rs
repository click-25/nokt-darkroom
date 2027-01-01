use super::*;

fn write_develop(ctx: &GpuContext, buffer: &wgpu::Buffer, uniforms: &DevelopUniforms) {
    let (header, data) = uniforms.storage_bytes();
    ctx.queue().write_buffer(buffer, 0, header);
    if !data.is_empty() {
        ctx.queue().write_buffer(buffer, header.len() as u64, data);
    }
}

pub(super) fn develop_attachment(view: &wgpu::TextureView) -> wgpu::RenderPassColorAttachment<'_> {
    wgpu::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
            store: wgpu::StoreOp::Store,
        },
    }
}

impl DevelopPipeline {
    pub(super) fn draw_histogram(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        bindings: &wgpu::BindGroup,
        target: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("nokt-histogram-draw-pass"),
            color_attachments: &[Some(develop_attachment(target))],
            ..Default::default()
        });
        pass.set_pipeline(&self.histogram_draw_pipeline);
        pass.set_bind_group(0, bindings, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Renders the AI baseline (`proposal.base`) through the shared 16-bit develop pipeline.
    ///
    /// The result lives in its own `Rgba16Float` texture and never feeds the histogram.
    #[allow(clippy::too_many_arguments)]
    pub fn render_ai_baseline_pass(
        &self,
        ctx: &GpuContext,
        develop_bg: &DevelopBindings,
        develop_uniform_buffer: &wgpu::Buffer,
        ai_view: &wgpu::TextureView,
        coverage: &wgpu::TextureView,
        dimensions: ImageDimensions,
        base_params: &EditParams,
        lut_active: bool,
    ) {
        let aspect = dimensions.width as f32 / dimensions.height.max(1) as f32;
        let mut uniforms = DevelopUniforms::from_edit_params_with_aspect(base_params, aspect);
        uniforms.lut[1] = if lut_active { 1.0 } else { 0.0 };
        write_develop(ctx, develop_uniform_buffer, &uniforms);
        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nokt-ai-baseline-encoder"),
            });
        let input = self.correct_source(ctx, &mut encoder, develop_bg, &uniforms);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nokt-ai-baseline-develop-pass"),
                color_attachments: &[
                    Some(develop_attachment(ai_view)),
                    Some(develop_attachment(coverage)),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.develop_pipeline);
            pass.set_bind_group(0, input, &[]);
            pass.draw(0..3, 0..1);
        }
        ctx.queue().submit(std::iter::once(encoder.finish()));
    }

    /// Builds and caches all session bind groups once for zero-allocation per-frame rendering.
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn create_frame_bind_groups(
        &self,
        ctx: &GpuContext,
        source_view: &wgpu::TextureView,
        graded_view: &wgpu::TextureView,
        develop_uniform_buffer: &wgpu::Buffer,
        display_uniform_buffer: &wgpu::Buffer,
        histogram_buffer: &wgpu::Buffer,
        histogram_draw_uniform_buffer: &wgpu::Buffer,
        curve_draw_uniform_buffer: &wgpu::Buffer,
        lut_view: &wgpu::TextureView,
        ai_base_view: &wgpu::TextureView,
        coverage: &wgpu::TextureView,
    ) -> FrameBindGroups {
        let device = ctx.device();

        let develop_bg =
            self.create_develop_bind_group(ctx, source_view, develop_uniform_buffer, lut_view);

        let histogram_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nokt-histogram-bg"),
            layout: &self.histogram_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(graded_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: histogram_buffer.as_entire_binding(),
                },
            ],
        });

        // wgpu initializes the buffer to zero. Export jobs always keep this bypass.
        let monitor_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("nokt-monitor"),
            size: nokt_color::display::Monitor::BUFFER_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let display_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nokt-display-bg"),
            layout: &self.display_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(graded_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(source_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: display_uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: develop_uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: monitor_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(ai_base_view),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(coverage),
                },
            ],
        });

        let histogram_draw_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nokt-histogram-draw-bg"),
            layout: &self.histogram_draw_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: histogram_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: histogram_draw_uniform_buffer.as_entire_binding(),
                },
            ],
        });

        let curve_draw_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("nokt-curve-draw-bg"),
            layout: &self.curve_draw_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: histogram_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: develop_uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: curve_draw_uniform_buffer.as_entire_binding(),
                },
            ],
        });

        FrameBindGroups {
            coverage: coverage.clone(),
            develop_bg,
            histogram_bg,
            display_bg,
            monitor_buffer,
            histogram_draw_bg,
            curve_draw_bg,
        }
    }

    /// Executes all passes using pre-built [`FrameBindGroups`] and session-owned uniform buffers:
    /// 1. Pass 1 (`develop.wgsl`): `source` -> `graded (Rgba16Float)`
    /// 2. Compute Pass (`histogram.wgsl`): `graded` -> `histogram_buffer` (VRAM closed-loop)
    /// 3. Pass 2 (`display_transform.wgsl`): `graded` (+ optional `before` split) -> `display_view`
    /// 4. Optional Pass 3 (`histogram_draw.wgsl`): `histogram_buffer` -> `histogram_view`
    /// 5. Optional Pass 4 (`curve_draw.wgsl`): `curve_lut + histogram_buffer` -> `curve_view`
    #[allow(clippy::too_many_arguments)]
    pub fn render_with_bind_groups(
        &self,
        ctx: &GpuContext,
        bind_groups: &FrameBindGroups,
        develop_uniform_buffer: &wgpu::Buffer,
        display_uniform_buffer: &wgpu::Buffer,
        graded_view: &wgpu::TextureView,
        display_view: &wgpu::TextureView,
        histogram_view: Option<&wgpu::TextureView>,
        curve_view: Option<&wgpu::TextureView>,
        histogram_buffer: &wgpu::Buffer,
        dimensions: ImageDimensions,
        params: &EditParams,
        display_options: DisplayOptions,
        depth: nokt_types::OutputDepth,
        lut_active: bool,
    ) {
        let aspect = dimensions.width as f32 / dimensions.height.max(1) as f32;
        let mut uniforms = if display_options.embedded_preview {
            DevelopUniforms::from_edit_params_with_aspect(&EditParams::neutral(), aspect)
        } else {
            DevelopUniforms::from_edit_params_with_aspect(params, aspect)
        };
        uniforms.lut[1] = if lut_active { 1.0 } else { 0.0 };
        let mut disp_uniforms = DisplayUniforms::from_options(display_options);
        if display_options.mask_overlay == MaskOverlayMode::RubyOverlay && !depth.is_linear() {
            uniforms.mask_meta[3] = disp_uniforms.params[2];
        }
        disp_uniforms.warp = nokt_color::geometry::Warp::new(params.geometry, dimensions);
        disp_uniforms.output[1] = f32::from(depth.is_display_p3());
        disp_uniforms.output[0] = f32::from(depth.is_linear());
        disp_uniforms.output[2] = f32::from(display_options.clipping_warnings);
        write_develop(ctx, develop_uniform_buffer, &uniforms);
        ctx.queue().write_buffer(
            display_uniform_buffer,
            0,
            bytemuck::bytes_of(&disp_uniforms),
        );

        let mut encoder = ctx
            .device()
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("nokt-frame-encoder"),
            });

        let input = self.correct_source(ctx, &mut encoder, &bind_groups.develop_bg, &uniforms);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nokt-develop-linear-pass"),
                color_attachments: &[
                    Some(develop_attachment(graded_view)),
                    Some(develop_attachment(&bind_groups.coverage)),
                ],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.develop_pipeline);
            pass.set_bind_group(0, input, &[]);
            pass.draw(0..3, 0..1);
        }

        // Compute Pass: Direct VRAM histogram over Rgba16Float graded output (skipped on pure exports).
        if histogram_view.is_some() || curve_view.is_some() {
            encoder.clear_buffer(histogram_buffer, 0, None);
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("nokt-histogram-compute-pass"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&self.histogram_pipeline);
            cpass.set_bind_group(0, &bind_groups.histogram_bg, &[]);
            let groups_x = dimensions.width.div_ceil(16);
            let groups_y = dimensions.height.div_ceil(16);
            cpass.dispatch_workgroups(groups_x, groups_y, 1);
        }

        // Pass 2: Display output transform (+ Before/After Split Compare).
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nokt-display-transform-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: display_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(if !depth.is_16bit() {
                &self.display_pipeline
            } else {
                &self.display16_pipeline
            });
            pass.set_bind_group(0, &bind_groups.display_bg, &[]);
            pass.draw(0..3, 0..1);
        }

        // Pass 3: Zero-copy GPU histogram graph rendering (directly from VRAM bins).
        if let Some(hist_view) = histogram_view {
            self.draw_histogram(&mut encoder, &bind_groups.histogram_draw_bg, hist_view);
        }

        // Pass 4: Zero-copy GPU tone curve plot (directly from VRAM LUT + histogram).
        if let Some(c_view) = curve_view {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("nokt-curve-draw-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: c_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.curve_draw_pipeline);
            pass.set_bind_group(0, &bind_groups.curve_draw_bg, &[]);
            pass.draw(0..3, 0..1);
        }

        ctx.queue().submit(std::iter::once(encoder.finish()));
    }
}
