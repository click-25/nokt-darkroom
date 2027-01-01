use super::*;

pub(super) fn develop(
    device: &wgpu::Device,
) -> (
    wgpu::BindGroupLayout,
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
    wgpu::Sampler,
) {
    let develop_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nokt-develop-linear-wgsl"),
        source: wgpu::ShaderSource::Wgsl(DEVELOP_WGSL.into()),
    });
    let develop_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nokt-develop-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(DevelopUniforms::MIN_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let optical_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("nokt-optical-sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });

    let develop_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nokt-develop-pipeline-layout"),
        bind_group_layouts: &[Some(&develop_bgl)],
        immediate_size: 0,
    });

    let targets = [
        Some(wgpu::ColorTargetState {
            format: LINEAR_WORKING_FORMAT,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::R8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::RED,
        }),
    ];
    let build = |label, entry_point, targets| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(&develop_layout),
            vertex: wgpu::VertexState {
                module: &develop_shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &develop_shader,
                entry_point: Some(entry_point),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets,
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };

    let develop = build(
        "nokt-develop-linear-pipeline",
        "fs_develop_linear",
        &targets,
    );
    let correction = build("nokt-correct-source", "fs_correct_source", &targets[..1]);
    (develop_bgl, develop, correction, optical_sampler)
}

pub(super) fn display(
    device: &wgpu::Device,
) -> (
    wgpu::BindGroupLayout,
    wgpu::RenderPipeline,
    wgpu::RenderPipeline,
) {
    let display_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nokt-display-transform-wgsl"),
        source: wgpu::ShaderSource::Wgsl(DISPLAY_TRANSFORM_WGSL.into()),
    });
    let display_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nokt-display-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<DisplayUniforms>() as u64
                    ),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 3,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(DevelopUniforms::MIN_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 4,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        nokt_color::display::Monitor::BUFFER_BYTES,
                    ),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 6,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });

    let display_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nokt-display-pipeline-layout"),
        bind_group_layouts: &[Some(&display_bgl)],
        immediate_size: 0,
    });

    let create_display = |format, entry| {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("nokt-display-transform-pipeline"),
            layout: Some(&display_layout),
            vertex: wgpu::VertexState {
                module: &display_shader,
                entry_point: Some("vs_fullscreen"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &display_shader,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        })
    };

    let display_pipeline = create_display(DISPLAY_TEXTURE_FORMAT, "fs_display_srgb");
    let display16_pipeline = create_display(wgpu::TextureFormat::Rgba16Uint, "fs_display16");
    (display_bgl, display_pipeline, display16_pipeline)
}

pub(super) fn histogram(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::ComputePipeline) {
    let histogram_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nokt-histogram-compute-wgsl"),
        source: wgpu::ShaderSource::Wgsl(HISTOGRAM_WGSL.into()),
    });
    let histogram_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nokt-histogram-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        (HISTOGRAM_BIN_COUNT * std::mem::size_of::<u32>()) as u64,
                    ),
                },
                count: None,
            },
        ],
    });

    let histogram_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nokt-histogram-pipeline-layout"),
        bind_group_layouts: &[Some(&histogram_bgl)],
        immediate_size: 0,
    });

    let histogram_pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("nokt-histogram-compute-pipeline"),
        layout: Some(&histogram_layout),
        module: &histogram_shader,
        entry_point: Some("cs_histogram"),
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });

    (histogram_bgl, histogram_pipeline)
}

pub(super) fn histogram_draw(
    device: &wgpu::Device,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let histogram_draw_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nokt-histogram-draw-wgsl"),
        source: wgpu::ShaderSource::Wgsl(HISTOGRAM_DRAW_WGSL.into()),
    });
    let histogram_draw_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nokt-histogram-draw-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        (HISTOGRAM_BIN_COUNT * std::mem::size_of::<u32>()) as u64,
                    ),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<PlotDrawUniforms>() as u64,
                    ),
                },
                count: None,
            },
        ],
    });

    let histogram_draw_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nokt-histogram-draw-pipeline-layout"),
        bind_group_layouts: &[Some(&histogram_draw_bgl)],
        immediate_size: 0,
    });

    let histogram_draw_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nokt-histogram-draw-pipeline"),
        layout: Some(&histogram_draw_layout),
        vertex: wgpu::VertexState {
            module: &histogram_draw_shader,
            entry_point: Some("vs_fullscreen"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &histogram_draw_shader,
            entry_point: Some("fs_draw_histogram"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: DISPLAY_TEXTURE_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    (histogram_draw_bgl, histogram_draw_pipeline)
}

pub(super) fn curve_draw(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let curve_draw_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("nokt-curve-draw-wgsl"),
        source: wgpu::ShaderSource::Wgsl(CURVE_DRAW_WGSL.into()),
    });
    let curve_draw_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("nokt-curve-draw-bgl"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        (HISTOGRAM_BIN_COUNT * std::mem::size_of::<u32>()) as u64,
                    ),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(DevelopUniforms::MIN_BYTES),
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(
                        std::mem::size_of::<PlotDrawUniforms>() as u64,
                    ),
                },
                count: None,
            },
        ],
    });

    let curve_draw_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("nokt-curve-draw-pipeline-layout"),
        bind_group_layouts: &[Some(&curve_draw_bgl)],
        immediate_size: 0,
    });

    let curve_draw_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("nokt-curve-draw-pipeline"),
        layout: Some(&curve_draw_layout),
        vertex: wgpu::VertexState {
            module: &curve_draw_shader,
            entry_point: Some("vs_fullscreen"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &curve_draw_shader,
            entry_point: Some("fs_draw_curve"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: DISPLAY_TEXTURE_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    });

    (curve_draw_bgl, curve_draw_pipeline)
}
