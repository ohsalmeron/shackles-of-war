//! Offscreen scene post-processing and Dual Kawase bloom renderer.

use crate::context::RenderContext;
use crate::shader_params::{PARAM_CAPACITY, number_value, prepare_shader};
use blade_graphics as gpu;
use blade_macros::ShaderData;

const LUT_SIZE: u32 = 16;
const LUT_ROWS: u32 = 4;
const LUT_WIDTH: u32 = LUT_SIZE * LUT_SIZE; // 256
const LUT_HEIGHT: u32 = LUT_SIZE * LUT_ROWS; // 64
const LUT_BYTES_PER_ROW: u32 = LUT_WIDTH * 4; // 1024 (256-byte aligned)

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
struct BloomGlobals {
    texel_size: [f32; 2],
    threshold: f32,
    knee: f32,
    radius: f32,
    is_unorm_source: f32,
    _pad0: f32,
    _pad1: f32,
}

#[derive(ShaderData)]
struct BloomShaderData {
    bloom: BloomGlobals,
    src_texture: gpu::TextureView,
    src_sampler: gpu::Sampler,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Zeroable, bytemuck::Pod)]
struct PostGlobals {
    screen_size: [f32; 2],
    time: f32,
    tabletop: f32,
    is_unorm_source: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
    shader_params: [[f32; 4]; PARAM_CAPACITY],
}

#[derive(ShaderData)]
struct PostShaderData {
    globals: PostGlobals,
    scene_texture: gpu::TextureView,
    bloom_texture: gpu::TextureView,
    lut_texture: gpu::TextureView,
    linear_sampler: gpu::Sampler,
}

pub struct PostProcessRenderer {
    surface_format: gpu::TextureFormat,
    width: u32,
    height: u32,
    scene_texture: gpu::Texture,
    scene_view: gpu::TextureView,
    bloom_half_texture: gpu::Texture,
    bloom_half_view: gpu::TextureView,
    bloom_quarter_texture: gpu::Texture,
    bloom_quarter_view: gpu::TextureView,
    bloom_eighth_texture: gpu::Texture,
    bloom_eighth_view: gpu::TextureView,
    lut_texture: gpu::Texture,
    lut_view: gpu::TextureView,
    lut_buffer: gpu::Buffer,
    lut_uploaded: bool,
    targets_initialized: bool,
    linear_sampler: gpu::Sampler,
    bloom_prefilter_pipeline: gpu::RenderPipeline,
    bloom_down_pipeline: gpu::RenderPipeline,
    bloom_up_pipeline: gpu::RenderPipeline,
    post_pipeline: gpu::RenderPipeline,
}

impl PostProcessRenderer {
    pub fn new(
        context: &gpu::Context,
        surface_format: gpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);

        let (scene_texture, scene_view) =
            create_rt_texture(context, "post_scene", surface_format, width, height);
        let half_w = (width / 2).max(1);
        let half_h = (height / 2).max(1);
        let (bloom_half_texture, bloom_half_view) = create_rt_texture(
            context,
            "post_bloom_half",
            gpu::TextureFormat::Rgba8Unorm,
            half_w,
            half_h,
        );
        let quarter_w = (half_w / 2).max(1);
        let quarter_h = (half_h / 2).max(1);
        let (bloom_quarter_texture, bloom_quarter_view) = create_rt_texture(
            context,
            "post_bloom_quarter",
            gpu::TextureFormat::Rgba8Unorm,
            quarter_w,
            quarter_h,
        );
        let eighth_w = (quarter_w / 2).max(1);
        let eighth_h = (quarter_h / 2).max(1);
        let (bloom_eighth_texture, bloom_eighth_view) = create_rt_texture(
            context,
            "post_bloom_eighth",
            gpu::TextureFormat::Rgba8Unorm,
            eighth_w,
            eighth_h,
        );

        let lut_data = build_lut_atlas();
        let lut_texture = context.create_texture(gpu::TextureDesc {
            name: "post_lut_atlas",
            format: gpu::TextureFormat::Rgba8Unorm,
            size: gpu::Extent {
                width: LUT_WIDTH,
                height: LUT_HEIGHT,
                depth: 1,
            },
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: gpu::TextureDimension::D2,
            usage: gpu::TextureUsage::RESOURCE | gpu::TextureUsage::COPY,
            external: None,
        });
        let lut_view = context.create_texture_view(
            lut_texture,
            gpu::TextureViewDesc {
                name: "post_lut_atlas_view",
                format: gpu::TextureFormat::Rgba8Unorm,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );
        let lut_buffer = context.create_buffer(gpu::BufferDesc {
            name: "post_lut_upload",
            size: lut_data.len() as u64,
            memory: gpu::Memory::Upload,
        });
        unsafe {
            std::ptr::copy_nonoverlapping(lut_data.as_ptr(), lut_buffer.data(), lut_data.len());
        }
        context.sync_buffer(lut_buffer, 0, lut_data.len() as u64);

        let linear_sampler = context.create_sampler(gpu::SamplerDesc {
            name: "post_linear_sampler",
            min_filter: gpu::FilterMode::Linear,
            mag_filter: gpu::FilterMode::Linear,
            address_modes: [gpu::AddressMode::ClampToEdge; 3],
            ..Default::default()
        });

        let bloom_shader = context.create_shader(gpu::ShaderDesc {
            source: include_str!("shaders/post_bloom.wgsl"),
            naga_module: None,
        });
        assert_eq!(
            std::mem::size_of::<BloomGlobals>(),
            bloom_shader.get_struct_size("BloomGlobals") as usize,
            "BloomGlobals must match WGSL layout"
        );
        let bloom_layout = <BloomShaderData as gpu::ShaderData>::layout();
        let make_bloom_pipeline = |name: &'static str, fs_entry: &'static str| {
            context.create_render_pipeline(gpu::RenderPipelineDesc {
                name,
                data_layouts: &[&bloom_layout],
                vertex: bloom_shader.at("vs_main"),
                vertex_fetches: &[],
                primitive: gpu::PrimitiveState {
                    topology: gpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                fragment: Some(bloom_shader.at(fs_entry)),
                color_targets: &[gpu::ColorTargetState {
                    format: gpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: gpu::ColorWrites::default(),
                }],
                multisample_state: gpu::MultisampleState::default(),
            })
        };
        let bloom_prefilter_pipeline =
            make_bloom_pipeline("post_bloom_prefilter", "fs_prefilter_down");
        let bloom_down_pipeline = make_bloom_pipeline("post_bloom_down", "fs_down");
        let bloom_up_pipeline = make_bloom_pipeline("post_bloom_up", "fs_up");

        let post_source = prepare_shader("POST_", include_str!("shaders/post_process.wgsl"));
        let post_shader = context.create_shader(gpu::ShaderDesc {
            source: &post_source,
            naga_module: None,
        });
        assert_eq!(
            std::mem::size_of::<PostGlobals>(),
            post_shader.get_struct_size("PostGlobals") as usize,
            "PostGlobals must match WGSL layout"
        );
        let post_layout = <PostShaderData as gpu::ShaderData>::layout();
        let post_fs = if matches!(surface_format, gpu::TextureFormat::Rgba8Unorm) {
            "fs_main_srgb"
        } else {
            "fs_main"
        };
        let post_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "post_process_pipeline",
            data_layouts: &[&post_layout],
            vertex: post_shader.at("vs_main"),
            vertex_fetches: &[],
            primitive: gpu::PrimitiveState {
                topology: gpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            fragment: Some(post_shader.at(post_fs)),
            color_targets: &[gpu::ColorTargetState {
                format: surface_format,
                blend: None,
                write_mask: gpu::ColorWrites::default(),
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        Self {
            surface_format,
            width,
            height,
            scene_texture,
            scene_view,
            bloom_half_texture,
            bloom_half_view,
            bloom_quarter_texture,
            bloom_quarter_view,
            bloom_eighth_texture,
            bloom_eighth_view,
            lut_texture,
            lut_view,
            lut_buffer,
            lut_uploaded: false,
            targets_initialized: false,
            linear_sampler,
            bloom_prefilter_pipeline,
            bloom_down_pipeline,
            bloom_up_pipeline,
            post_pipeline,
        }
    }

    pub fn scene_view(&self) -> gpu::TextureView {
        self.scene_view
    }

    pub fn resize(&mut self, context: &gpu::Context, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        if self.width == width && self.height == height {
            return;
        }
        context.destroy_texture_view(self.scene_view);
        context.destroy_texture(self.scene_texture);
        context.destroy_texture_view(self.bloom_half_view);
        context.destroy_texture(self.bloom_half_texture);
        context.destroy_texture_view(self.bloom_quarter_view);
        context.destroy_texture(self.bloom_quarter_texture);
        context.destroy_texture_view(self.bloom_eighth_view);
        context.destroy_texture(self.bloom_eighth_texture);

        self.width = width;
        self.height = height;
        let (scene_texture, scene_view) =
            create_rt_texture(context, "post_scene", self.surface_format, width, height);
        let half_w = (width / 2).max(1);
        let half_h = (height / 2).max(1);
        let (bloom_half_texture, bloom_half_view) = create_rt_texture(
            context,
            "post_bloom_half",
            gpu::TextureFormat::Rgba8Unorm,
            half_w,
            half_h,
        );
        let quarter_w = (half_w / 2).max(1);
        let quarter_h = (half_h / 2).max(1);
        let (bloom_quarter_texture, bloom_quarter_view) = create_rt_texture(
            context,
            "post_bloom_quarter",
            gpu::TextureFormat::Rgba8Unorm,
            quarter_w,
            quarter_h,
        );
        let eighth_w = (quarter_w / 2).max(1);
        let eighth_h = (quarter_h / 2).max(1);
        let (bloom_eighth_texture, bloom_eighth_view) = create_rt_texture(
            context,
            "post_bloom_eighth",
            gpu::TextureFormat::Rgba8Unorm,
            eighth_w,
            eighth_h,
        );
        self.scene_texture = scene_texture;
        self.scene_view = scene_view;
        self.bloom_half_texture = bloom_half_texture;
        self.bloom_half_view = bloom_half_view;
        self.bloom_quarter_texture = bloom_quarter_texture;
        self.bloom_quarter_view = bloom_quarter_view;
        self.bloom_eighth_texture = bloom_eighth_texture;
        self.bloom_eighth_view = bloom_eighth_view;
        self.targets_initialized = false;
    }

    pub fn prepare_targets(&mut self, encoder: &mut gpu::CommandEncoder) {
        if !self.targets_initialized {
            encoder.init_texture(self.scene_texture);
            encoder.init_texture(self.bloom_half_texture);
            encoder.init_texture(self.bloom_quarter_texture);
            encoder.init_texture(self.bloom_eighth_texture);
            self.targets_initialized = true;
        }
        if !self.lut_uploaded {
            encoder.init_texture(self.lut_texture);
            let mut transfer = encoder.transfer("post_lut_upload");
            transfer.copy_buffer_to_texture(
                self.lut_buffer.into(),
                LUT_BYTES_PER_ROW,
                self.lut_texture.into(),
                gpu::Extent {
                    width: LUT_WIDTH,
                    height: LUT_HEIGHT,
                    depth: 1,
                },
            );
            self.lut_uploaded = true;
        }
    }

    /// Runs optional Dual Kawase bloom passes and composites `scene_view` into `target_view`.
    /// Returns the number of GPU render passes recorded (1 without bloom, 6 with bloom).
    pub fn draw(
        &mut self,
        encoder: &mut gpu::CommandEncoder,
        target_view: gpu::TextureView,
        time: f32,
        tabletop: bool,
        shader_params: [[f32; 4]; PARAM_CAPACITY],
    ) -> u32 {
        let is_unorm_source = if matches!(self.surface_format, gpu::TextureFormat::Rgba8Unorm) {
            1.0
        } else {
            0.0
        };
        let bloom_strength = number_value(&shader_params, "post.bloom.strength");
        let mut passes = 0u32;

        if bloom_strength > 0.001 {
            let threshold = number_value(&shader_params, "post.bloom.threshold");
            let knee = number_value(&shader_params, "post.bloom.knee");
            let radius = number_value(&shader_params, "post.bloom.radius");
            let half_w = (self.width / 2).max(1);
            let half_h = (self.height / 2).max(1);
            let quarter_w = (half_w / 2).max(1);
            let quarter_h = (half_h / 2).max(1);
            let eighth_w = (quarter_w / 2).max(1);
            let eighth_h = (quarter_h / 2).max(1);

            {
                let mut pass = encoder.render(
                    "post_bloom_prefilter",
                    gpu::RenderTargetSet {
                        colors: &[gpu::RenderTarget {
                            view: self.bloom_half_view,
                            init_op: gpu::InitOp::DontCare,
                            finish_op: gpu::FinishOp::Store,
                        }],
                        depth_stencil: None,
                    },
                );
                let mut rc = pass.with(&self.bloom_prefilter_pipeline);
                rc.bind(
                    0,
                    &BloomShaderData {
                        bloom: BloomGlobals {
                            texel_size: [1.0 / self.width as f32, 1.0 / self.height as f32],
                            threshold,
                            knee,
                            radius,
                            is_unorm_source,
                            _pad0: 0.0,
                            _pad1: 0.0,
                        },
                        src_texture: self.scene_view,
                        src_sampler: self.linear_sampler,
                    },
                );
                rc.draw(0, 3, 0, 1);
            }
            {
                let mut pass = encoder.render(
                    "post_bloom_down_q",
                    gpu::RenderTargetSet {
                        colors: &[gpu::RenderTarget {
                            view: self.bloom_quarter_view,
                            init_op: gpu::InitOp::DontCare,
                            finish_op: gpu::FinishOp::Store,
                        }],
                        depth_stencil: None,
                    },
                );
                let mut rc = pass.with(&self.bloom_down_pipeline);
                rc.bind(
                    0,
                    &BloomShaderData {
                        bloom: BloomGlobals {
                            texel_size: [1.0 / half_w as f32, 1.0 / half_h as f32],
                            threshold,
                            knee,
                            radius,
                            is_unorm_source: 0.0,
                            _pad0: 0.0,
                            _pad1: 0.0,
                        },
                        src_texture: self.bloom_half_view,
                        src_sampler: self.linear_sampler,
                    },
                );
                rc.draw(0, 3, 0, 1);
            }
            {
                let mut pass = encoder.render(
                    "post_bloom_down_e",
                    gpu::RenderTargetSet {
                        colors: &[gpu::RenderTarget {
                            view: self.bloom_eighth_view,
                            init_op: gpu::InitOp::DontCare,
                            finish_op: gpu::FinishOp::Store,
                        }],
                        depth_stencil: None,
                    },
                );
                let mut rc = pass.with(&self.bloom_down_pipeline);
                rc.bind(
                    0,
                    &BloomShaderData {
                        bloom: BloomGlobals {
                            texel_size: [1.0 / quarter_w as f32, 1.0 / quarter_h as f32],
                            threshold,
                            knee,
                            radius,
                            is_unorm_source: 0.0,
                            _pad0: 0.0,
                            _pad1: 0.0,
                        },
                        src_texture: self.bloom_quarter_view,
                        src_sampler: self.linear_sampler,
                    },
                );
                rc.draw(0, 3, 0, 1);
            }
            {
                let mut pass = encoder.render(
                    "post_bloom_up_q",
                    gpu::RenderTargetSet {
                        colors: &[gpu::RenderTarget {
                            view: self.bloom_quarter_view,
                            init_op: gpu::InitOp::DontCare,
                            finish_op: gpu::FinishOp::Store,
                        }],
                        depth_stencil: None,
                    },
                );
                let mut rc = pass.with(&self.bloom_up_pipeline);
                rc.bind(
                    0,
                    &BloomShaderData {
                        bloom: BloomGlobals {
                            texel_size: [1.0 / eighth_w as f32, 1.0 / eighth_h as f32],
                            threshold,
                            knee,
                            radius,
                            is_unorm_source: 0.0,
                            _pad0: 0.0,
                            _pad1: 0.0,
                        },
                        src_texture: self.bloom_eighth_view,
                        src_sampler: self.linear_sampler,
                    },
                );
                rc.draw(0, 3, 0, 1);
            }
            {
                let mut pass = encoder.render(
                    "post_bloom_up_h",
                    gpu::RenderTargetSet {
                        colors: &[gpu::RenderTarget {
                            view: self.bloom_half_view,
                            init_op: gpu::InitOp::DontCare,
                            finish_op: gpu::FinishOp::Store,
                        }],
                        depth_stencil: None,
                    },
                );
                let mut rc = pass.with(&self.bloom_up_pipeline);
                rc.bind(
                    0,
                    &BloomShaderData {
                        bloom: BloomGlobals {
                            texel_size: [1.0 / quarter_w as f32, 1.0 / quarter_h as f32],
                            threshold,
                            knee,
                            radius,
                            is_unorm_source: 0.0,
                            _pad0: 0.0,
                            _pad1: 0.0,
                        },
                        src_texture: self.bloom_quarter_view,
                        src_sampler: self.linear_sampler,
                    },
                );
                rc.draw(0, 3, 0, 1);
            }
            passes += 5;
        }

        {
            let mut pass = encoder.render(
                "post_process",
                gpu::RenderTargetSet {
                    colors: &[gpu::RenderTarget {
                        view: target_view,
                        init_op: gpu::InitOp::DontCare,
                        finish_op: gpu::FinishOp::Store,
                    }],
                    depth_stencil: None,
                },
            );
            let mut rc = pass.with(&self.post_pipeline);
            rc.bind(
                0,
                &PostShaderData {
                    globals: PostGlobals {
                        screen_size: [self.width as f32, self.height as f32],
                        time,
                        tabletop: if tabletop { 1.0 } else { 0.0 },
                        is_unorm_source,
                        _pad0: 0.0,
                        _pad1: 0.0,
                        _pad2: 0.0,
                        shader_params,
                    },
                    scene_texture: self.scene_view,
                    bloom_texture: self.bloom_half_view,
                    lut_texture: self.lut_view,
                    linear_sampler: self.linear_sampler,
                },
            );
            rc.draw(0, 3, 0, 1);
        }
        passes + 1
    }

    pub fn destroy(&mut self, render_ctx: &RenderContext) {
        let ctx = &render_ctx.context;
        ctx.destroy_render_pipeline(&mut self.bloom_prefilter_pipeline);
        ctx.destroy_render_pipeline(&mut self.bloom_down_pipeline);
        ctx.destroy_render_pipeline(&mut self.bloom_up_pipeline);
        ctx.destroy_render_pipeline(&mut self.post_pipeline);
        ctx.destroy_texture_view(self.scene_view);
        ctx.destroy_texture(self.scene_texture);
        ctx.destroy_texture_view(self.bloom_half_view);
        ctx.destroy_texture(self.bloom_half_texture);
        ctx.destroy_texture_view(self.bloom_quarter_view);
        ctx.destroy_texture(self.bloom_quarter_texture);
        ctx.destroy_texture_view(self.bloom_eighth_view);
        ctx.destroy_texture(self.bloom_eighth_texture);
        ctx.destroy_texture_view(self.lut_view);
        ctx.destroy_texture(self.lut_texture);
        ctx.destroy_buffer(self.lut_buffer);
        ctx.destroy_sampler(self.linear_sampler);
    }
}

fn create_rt_texture(
    context: &gpu::Context,
    name: &'static str,
    format: gpu::TextureFormat,
    width: u32,
    height: u32,
) -> (gpu::Texture, gpu::TextureView) {
    // Combine TARGET | RESOURCE so Blade GLES creates a sampleable TEXTURE_2D
    // instead of a non-sampleable RENDERBUFFER.
    let texture = context.create_texture(gpu::TextureDesc {
        name,
        format,
        size: gpu::Extent {
            width,
            height,
            depth: 1,
        },
        array_layer_count: 1,
        mip_level_count: 1,
        sample_count: 1,
        dimension: gpu::TextureDimension::D2,
        usage: gpu::TextureUsage::TARGET | gpu::TextureUsage::RESOURCE,
        external: None,
    });
    let view = context.create_texture_view(
        texture,
        gpu::TextureViewDesc {
            name,
            format,
            dimension: gpu::ViewDimension::D2,
            subresources: &gpu::TextureSubresources::default(),
        },
    );
    (texture, view)
}

#[inline]
fn s_curve(x: f32, amount: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let smooth = x * x * (3.0 - 2.0 * x);
    x + (smooth - x) * amount
}

#[inline]
fn grade_lut_sample(preset: u32, r: f32, g: f32, b: f32) -> [f32; 3] {
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let shadow = (1.0 - luma).powi(2);
    let highlight = luma * luma;
    let mid = (4.0 * luma * (1.0 - luma)).clamp(0.0, 1.0);
    // Keep pure black and pure white anchors clean while gently shaping shoulder above 0.90.
    let end_fade = (4.0 * luma * (1.0 - luma)).clamp(0.0, 1.0);

    let (mut nr, mut ng, mut nb) = match preset {
        // Row 0: Civ VI Painterly — sunlit ivory highlights, clean deep navy shadows,
        // gentle painterly S-curve, lush lifted greens/teals, endpoint-preserving shoulder.
        0 => {
            let sr = s_curve(r, 0.22);
            let sg = s_curve(g, 0.22);
            let sb = s_curve(b, 0.22);
            let nr = sr + highlight * end_fade * 0.065 + mid * 0.014 - shadow * end_fade * 0.025;
            let ng = sg + highlight * end_fade * 0.036 + mid * 0.024 - shadow * end_fade * 0.008;
            let nb = sb - highlight * end_fade * 0.028 + mid * 0.010 + shadow * end_fade * 0.058;
            let roll = |c: f32| {
                let c = c.clamp(0.0, 1.0);
                if c > 0.90 {
                    let t = (c - 0.90) / 0.10;
                    0.90 + 0.10 * (t * (2.0 - t) * 0.35 + t * 0.65)
                } else {
                    c
                }
            };
            (roll(nr), roll(ng), roll(nb))
        }
        // Row 1: Warm Atlas — sun-drenched golden-parchment highlights, warm crisp shadows,
        // minimal desaturation (0.06) so oceans stay clean and land stays rich.
        1 => {
            let sr = s_curve(r, 0.18);
            let sg = s_curve(g, 0.18);
            let sb = s_curve(b, 0.18);
            let desat = 0.06;
            let l = 0.2126 * sr + 0.7152 * sg + 0.0722 * sb;
            let dr = sr + (l - sr) * desat;
            let dg = sg + (l - sg) * desat;
            let db = sb + (l - sb) * desat;
            (
                dr + highlight * end_fade * 0.085 + mid * 0.022 + shadow * end_fade * 0.012,
                dg + highlight * end_fade * 0.048 + mid * 0.010 + shadow * end_fade * 0.005,
                db - highlight * end_fade * 0.042 - mid * 0.018 + shadow * end_fade * 0.004,
            )
        }
        // Row 2: Cinema Teal & Gold — teal-indigo shadows, amber-gold mid-highs, crisp S-curve,
        // vibrant midtones without muddy highlight compression.
        2 => {
            let sr = s_curve(r, 0.30);
            let sg = s_curve(g, 0.30);
            let sb = s_curve(b, 0.30);
            let nr = sr + highlight * end_fade * 0.095 + mid * 0.028 - shadow * end_fade * 0.040;
            let ng = sg + highlight * end_fade * 0.038 + mid * 0.014 + shadow * end_fade * 0.010;
            let nb = sb - highlight * end_fade * 0.068 - mid * 0.010 + shadow * end_fade * 0.072;
            (nr, ng, nb)
        }
        // Row 3: Crisp Tactical — clean neutral whites, cool deep shadow contrast, high clarity
        // S-curve with subtle saturation lift on midtones.
        _ => {
            let sr = s_curve(r, 0.28);
            let sg = s_curve(g, 0.28);
            let sb = s_curve(b, 0.28);
            let l = 0.2126 * sr + 0.7152 * sg + 0.0722 * sb;
            let boost = 1.0 + mid * 0.08;
            let dr = l + (sr - l) * boost;
            let dg = l + (sg - l) * boost;
            let db = l + (sb - l) * boost;
            (
                dr - shadow * end_fade * 0.030 - mid * 0.006,
                dg - shadow * end_fade * 0.006 + mid * 0.004,
                db + shadow * end_fade * 0.052 + mid * 0.018,
            )
        }
    };

    nr = nr.clamp(0.0, 1.0);
    ng = ng.clamp(0.0, 1.0);
    nb = nb.clamp(0.0, 1.0);
    [nr, ng, nb]
}

fn build_lut_atlas() -> Vec<u8> {
    let mut bytes = vec![0u8; (LUT_WIDTH * LUT_HEIGHT * 4) as usize];
    for row in 0..LUT_ROWS {
        for g in 0..LUT_SIZE {
            let gf = g as f32 / (LUT_SIZE - 1) as f32;
            let y = row * LUT_SIZE + g;
            for b in 0..LUT_SIZE {
                let bf = b as f32 / (LUT_SIZE - 1) as f32;
                for r in 0..LUT_SIZE {
                    let rf = r as f32 / (LUT_SIZE - 1) as f32;
                    let x = b * LUT_SIZE + r;
                    let [out_r, out_g, out_b] = grade_lut_sample(row, rf, gf, bf);
                    let idx = ((y * LUT_WIDTH + x) * 4) as usize;
                    bytes[idx] = (out_r * 255.0).round() as u8;
                    bytes[idx + 1] = (out_g * 255.0).round() as u8;
                    bytes[idx + 2] = (out_b * 255.0).round() as u8;
                    bytes[idx + 3] = 255;
                }
            }
        }
    }
    bytes
}
