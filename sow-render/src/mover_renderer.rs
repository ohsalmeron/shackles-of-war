use crate::context::RenderContext;
use crate::sprite_atlas::{SpriteAtlas, UnitAtlasImages};
use blade_graphics as gpu;
use bytemuck::{Pod, Zeroable};

pub const MAX_SPRITE_INSTANCES: usize = 16_384;
pub const MAX_TRAIL_SEGMENTS: usize = 65_536;
pub const MAX_RIBBON_SEGMENTS: usize = 32_768;
const VERTS_PER_QUAD: u32 = 6;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct MoverGlobals {
    pub camera_pos: [f32; 2],
    pub zoom: f32,
    pub sprite_count: u32,
    pub screen_size: [f32; 2],
    pub trail_count: u32,
    /// Seconds on a short wrapping clock; animates plume and beam trails.
    pub time: f32,
    pub shader_params: [[f32; 4]; crate::shader_params::PARAM_CAPACITY],
}

/// One mover sprite. Uploaded as a single instance into an instanced vertex
/// buffer (divisor = 1); the quad corners are generated in the vertex shader
/// from `@builtin(vertex_index)`. No storage buffers, so this runs on WebGL2 /
/// GLES 3.0 (old Android) as well as native Vulkan.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, blade_macros::Vertex)]
pub struct MoverInstanceGpu {
    pub world_pos: [f32; 2],
    pub size: f32,
    pub rotation: f32,
    pub color: [f32; 4],
    pub uv_rect: [f32; 4],
    pub height: f32,
    /// Reentry glow intensity (0 = plain atlas sprite, >0 = warhead heat/shock ring).
    pub fx: f32,
}

/// Flat ribbon in `color` (routes, rings, aim lines).
pub const TRAIL_STYLE_FLAT: f32 = 0.0;
/// Exhaust plume: soft body, hot core, churning smoke that thins as `color.a` drops.
pub const TRAIL_STYLE_PLUME: f32 = 1.0;
/// Energy beam: white-hot filament inside a `color` glow.
pub const TRAIL_STYLE_BEAM: f32 = 2.0;

/// One trail segment, expanded to a quad in the vertex shader. Instanced.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, blade_macros::Vertex)]
pub struct TrailSegmentGpu {
    pub p0: [f32; 2],
    pub p1: [f32; 2],
    pub width: f32,
    pub color: [f32; 4],
    /// One of the `TRAIL_STYLE_*` values.
    pub style: f32,
}

/// One stretch of a wide trail: a warship's wake or a bomb's exhaust. Neighbours share their
/// direction at the joint, so bends neither gap nor overlap. The shader paints foam, smoke and
/// flame from the age and the distance alone. Instanced.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, blade_macros::Vertex)]
pub struct RibbonSegmentGpu {
    pub p0: [f32; 2],
    pub p1: [f32; 2],
    pub t0: [f32; 2],
    pub t1: [f32; 2],
    pub age: [f32; 2],
    pub behind: [f32; 2],
    pub color: [f32; 4],
    pub look: [f32; 4],
}

/// A joint of a ribbon, already projected onto the board.
#[derive(Clone, Copy, Debug)]
pub struct RibbonPoint {
    pub at: [f32; 2],
    /// Seconds since the ship or bomb was here.
    pub age: f32,
}

/// What leaves a ribbon behind. The order is the shader's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RibbonKind {
    /// Foam on the water, drawn under the ships.
    Wake,
    Atom,
    Hydrogen,
    /// The MIRV bus, three engines.
    Mirv,
    /// A MIRV warhead falling.
    Warhead,
}

impl RibbonKind {
    /// Seconds until its foam or smoke is gone. Keep in step with `mover_ribbons.wgsl`.
    pub const fn secs(self) -> f32 {
        match self {
            Self::Wake => 2.6,
            Self::Atom => 2.6,
            Self::Hydrogen => 3.2,
            Self::Mirv => 2.8,
            Self::Warhead => 0.9,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RibbonLook {
    pub kind: RibbonKind,
    /// Sprite that leaves it, in screen pixels.
    pub size: f32,
    /// Size of its foam or puffs on the map, in tiles. Kept to powers of two, so the pattern
    /// stays put while the camera zooms.
    pub grain: f32,
    pub color: [f32; 4],
    /// Foam and puffs, or a plain soft streak.
    pub detail: bool,
    /// Whether the foam and smoke churn.
    pub moving: bool,
    /// Whether the engine still burns at its head.
    pub burning: bool,
}

#[derive(blade_macros::ShaderData)]
struct MoverSpriteShaderData {
    globals: MoverGlobals,
    sprite_atlas: gpu::TextureView,
    sprite_sampler: gpu::Sampler,
}

#[derive(blade_macros::ShaderData)]
struct MoverTrailShaderData {
    globals: MoverGlobals,
}

pub struct MoverRenderer {
    pub atlas: SpriteAtlas,
    sprite_pipeline: gpu::RenderPipeline,
    trail_pipeline: gpu::RenderPipeline,
    wake_pipeline: gpu::RenderPipeline,
    smoke_pipeline: gpu::RenderPipeline,
    sprite_buffers: [crate::UploadRingSlot; crate::RENDER_UPLOAD_RING_LEN],
    trail_buffers: [crate::UploadRingSlot; crate::RENDER_UPLOAD_RING_LEN],
    ribbon_buffers: [crate::UploadRingSlot; crate::RENDER_UPLOAD_RING_LEN],
    sprite_slot: usize,
    trail_slot: usize,
    ribbon_slot: usize,
    sampler: gpu::Sampler,
    sprite_upload: Vec<MoverInstanceGpu>,
    trail_upload: Vec<TrailSegmentGpu>,
    wake_upload: Vec<RibbonSegmentGpu>,
    nuke_trail_upload: Vec<TrailSegmentGpu>,
    nuke_smoke_upload: Vec<RibbonSegmentGpu>,
    nuke_sprite_upload: Vec<MoverInstanceGpu>,
}

/// `f32::hypot` is a library call on the web; ribbons measure thousands of joints a frame.
#[inline]
fn length([x, y]: [f32; 2]) -> f32 {
    (x * x + y * y).sqrt()
}

/// The nearest power of two, for the same reason.
#[inline]
fn power_of_two(x: f32) -> f32 {
    f32::from_bits((x * std::f32::consts::SQRT_2).to_bits() & 0xFF80_0000)
}

/// Joint and direction `u` of the way along a bend, on the curve that leaves `a` and reaches `b`
/// in their own directions.
fn curve_joint(
    a: RibbonPoint,
    a_t: [f32; 2],
    b: RibbonPoint,
    b_t: [f32; 2],
    u: f32,
) -> (RibbonPoint, [f32; 2]) {
    let span = length([b.at[0] - a.at[0], b.at[1] - a.at[1]]);
    let (u2, u3) = (u * u, u * u * u);
    let axis = |i: usize| {
        let (m0, m1) = (a_t[i] * span, b_t[i] * span);
        (
            (2.0 * u3 - 3.0 * u2 + 1.0) * a.at[i]
                + (u3 - 2.0 * u2 + u) * m0
                + (3.0 * u2 - 2.0 * u3) * b.at[i]
                + (u3 - u2) * m1,
            (6.0 * u2 - 6.0 * u) * (a.at[i] - b.at[i])
                + (3.0 * u2 - 4.0 * u + 1.0) * m0
                + (3.0 * u2 - 2.0 * u) * m1,
        )
    };
    let ((x, dx), (y, dy)) = (axis(0), axis(1));
    let point = RibbonPoint {
        at: [x, y],
        age: a.age + (b.age - a.age) * u,
    };
    (point, [dx, dy])
}

/// Copies both lists, one after the other, into the next buffer of the ring.
fn upload_pair<T: Pod>(
    context: &gpu::Context,
    ring: &mut [crate::UploadRingSlot; crate::RENDER_UPLOAD_RING_LEN],
    index: &mut usize,
    name: &'static str,
    max_instances: usize,
    first: &[T],
    second: &[T],
) {
    let (first, second): (&[u8], &[u8]) = (bytemuck::cast_slice(first), bytemuck::cast_slice(second));
    let total = (first.len() + second.len()) as u64;
    if total == 0 {
        return;
    }
    *index = (*index + 1) % crate::RENDER_UPLOAD_RING_LEN;
    let slot = &mut ring[*index];
    slot.ensure_capacity(context, name, total, (max_instances * size_of::<T>()) as u64);
    let dst = slot.buffer.data();
    // The buffer holds `total` bytes, mapped for its full size.
    unsafe {
        std::ptr::copy_nonoverlapping(first.as_ptr(), dst, first.len());
        std::ptr::copy_nonoverlapping(second.as_ptr(), dst.add(first.len()), second.len());
    }
    // ponytail: only sync active slice to avoid massive WASM/WebGL overhead
    context.sync_buffer(slot.buffer, 0, total);
}

impl MoverRenderer {
    pub fn new(
        context: &gpu::Context,
        surface_format: gpu::TextureFormat,
        images: &UnitAtlasImages,
    ) -> Self {
        let atlas = SpriteAtlas::new(context, images);

        let sprite_source = crate::shader_params::prepare_shader(
            "MOVER_",
            include_str!("shaders/mover_sprites.wgsl"),
        );
        let sprite_shader = context.create_shader(gpu::ShaderDesc {
            source: &sprite_source,
            naga_module: None,
        });
        assert_eq!(
            std::mem::size_of::<MoverGlobals>(),
            sprite_shader.get_struct_size("MoverGlobals") as usize,
        );

        let trail_source = crate::shader_params::prepare_shader(
            "MOVER_",
            include_str!("shaders/mover_trails.wgsl"),
        );
        let trail_shader = context.create_shader(gpu::ShaderDesc {
            source: &trail_source,
            naga_module: None,
        });
        assert_eq!(
            std::mem::size_of::<MoverGlobals>(),
            trail_shader.get_struct_size("MoverGlobals") as usize,
        );

        let ribbon_source = crate::shader_params::prepare_shader(
            "MOVER_",
            include_str!("shaders/mover_ribbons.wgsl"),
        );
        let ribbon_shader = context.create_shader(gpu::ShaderDesc {
            source: &ribbon_source,
            naga_module: None,
        });
        assert_eq!(
            std::mem::size_of::<MoverGlobals>(),
            ribbon_shader.get_struct_size("MoverGlobals") as usize,
        );

        let sprite_layout = <MoverSpriteShaderData as gpu::ShaderData>::layout();
        let trail_layout = <MoverTrailShaderData as gpu::ShaderData>::layout();
        let sprite_vertex_layout = <MoverInstanceGpu as gpu::Vertex>::layout();
        let trail_vertex_layout = <TrailSegmentGpu as gpu::Vertex>::layout();
        let ribbon_vertex_layout = <RibbonSegmentGpu as gpu::Vertex>::layout();
        let blend = gpu::BlendState {
            color: gpu::BlendComponent {
                src_factor: gpu::BlendFactor::SrcAlpha,
                dst_factor: gpu::BlendFactor::OneMinusSrcAlpha,
                operation: gpu::BlendOperation::Add,
            },
            alpha: gpu::BlendComponent::OVER,
        };

        // Fragment entry contract: sRGB swapchains (native) use `fs_main`; plain
        // UNORM (wasm WebGL canvas) uses `fs_main_srgb` to encode linear->sRGB
        // manually, so emoji/trail colors match native. Same contract as map.wgsl.
        let fragment_entry = if matches!(surface_format, gpu::TextureFormat::Rgba8Unorm) {
            "fs_main_srgb"
        } else {
            "fs_main"
        };

        let sprite_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "mover_sprite_pipeline",
            data_layouts: &[&sprite_layout],
            vertex: sprite_shader.at("vs_main"),
            vertex_fetches: &[gpu::VertexFetchState {
                layout: &sprite_vertex_layout,
                instanced: true,
            }],
            primitive: gpu::PrimitiveState::default(),
            depth_stencil: None,
            fragment: Some(sprite_shader.at(fragment_entry)),
            color_targets: &[gpu::ColorTargetState {
                format: surface_format,
                blend: Some(blend),
                write_mask: gpu::ColorWrites::default(),
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        let trail_pipeline = context.create_render_pipeline(gpu::RenderPipelineDesc {
            name: "mover_trail_pipeline",
            data_layouts: &[&trail_layout],
            vertex: trail_shader.at("vs_main"),
            vertex_fetches: &[gpu::VertexFetchState {
                layout: &trail_vertex_layout,
                instanced: true,
            }],
            primitive: gpu::PrimitiveState::default(),
            depth_stencil: None,
            fragment: Some(trail_shader.at(fragment_entry)),
            color_targets: &[gpu::ColorTargetState {
                format: surface_format,
                blend: Some(blend),
                write_mask: gpu::ColorWrites::default(),
            }],
            multisample_state: gpu::MultisampleState::default(),
        });

        // Smoke covers and flame adds light, so the ribbons blend premultiplied.
        let ribbon_blend = gpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let ribbon_pipeline = |name: &'static str, vertex: &'static str, fragment: &'static str| {
            context.create_render_pipeline(gpu::RenderPipelineDesc {
                name,
                data_layouts: &[&trail_layout],
                vertex: ribbon_shader.at(vertex),
                vertex_fetches: &[gpu::VertexFetchState {
                    layout: &ribbon_vertex_layout,
                    instanced: true,
                }],
                primitive: gpu::PrimitiveState::default(),
                depth_stencil: None,
                fragment: Some(ribbon_shader.at(fragment)),
                color_targets: &[gpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(ribbon_blend),
                    write_mask: gpu::ColorWrites::default(),
                }],
                multisample_state: gpu::MultisampleState::default(),
            })
        };
        let (wake_entry, smoke_entry) = if fragment_entry == "fs_main_srgb" {
            ("fs_wake_srgb", "fs_smoke_srgb")
        } else {
            ("fs_wake", "fs_smoke")
        };
        let wake_pipeline = ribbon_pipeline("mover_wake_pipeline", "vs_wake", wake_entry);
        let smoke_pipeline = ribbon_pipeline("mover_smoke_pipeline", "vs_smoke", smoke_entry);

        const INITIAL_SPRITE_UPLOAD_BYTES: u64 = 64 * 1024;
        const INITIAL_TRAIL_UPLOAD_BYTES: u64 = 128 * 1024;
        const INITIAL_RIBBON_UPLOAD_BYTES: u64 = 32 * 1024;
        let max_sprite_bytes =
            (MAX_SPRITE_INSTANCES * std::mem::size_of::<MoverInstanceGpu>()) as u64;
        let max_trail_bytes =
            (MAX_TRAIL_SEGMENTS * std::mem::size_of::<TrailSegmentGpu>()) as u64;
        let sprite_buffers = std::array::from_fn(|_| {
            crate::UploadRingSlot::new(
                context,
                "mover_sprite_instances",
                INITIAL_SPRITE_UPLOAD_BYTES.min(max_sprite_bytes),
            )
        });
        let trail_buffers = std::array::from_fn(|_| {
            crate::UploadRingSlot::new(
                context,
                "mover_trail_instances",
                INITIAL_TRAIL_UPLOAD_BYTES.min(max_trail_bytes),
            )
        });
        let ribbon_buffers = std::array::from_fn(|_| {
            crate::UploadRingSlot::new(
                context,
                "mover_ribbon_instances",
                INITIAL_RIBBON_UPLOAD_BYTES,
            )
        });
        let sampler = context.create_sampler(gpu::SamplerDesc {
            name: "mover_atlas_sampler",
            mag_filter: gpu::FilterMode::Linear,
            min_filter: gpu::FilterMode::Linear,
            mipmap_filter: gpu::FilterMode::Linear,
            lod_max_clamp: Some((crate::sprite_atlas::MIPS - 1) as f32),
            ..Default::default()
        });

        Self {
            atlas,
            sprite_pipeline,
            trail_pipeline,
            wake_pipeline,
            smoke_pipeline,
            sprite_buffers,
            trail_buffers,
            ribbon_buffers,
            sprite_slot: 0,
            trail_slot: 0,
            ribbon_slot: 0,
            sampler,
            sprite_upload: Vec::with_capacity(4096),
            trail_upload: Vec::with_capacity(8192),
            wake_upload: Vec::new(),
            nuke_trail_upload: Vec::with_capacity(4096),
            nuke_smoke_upload: Vec::new(),
            nuke_sprite_upload: Vec::with_capacity(512),
        }
    }

    pub fn upload_atlas(&self, encoder: &mut gpu::CommandEncoder, context: &gpu::Context) {
        encoder.init_texture(self.atlas.texture);
        self.atlas.upload(encoder, context);
    }

    pub fn begin_frame(&mut self) {
        self.sprite_upload.clear();
        self.trail_upload.clear();
        self.wake_upload.clear();
        self.nuke_trail_upload.clear();
        self.nuke_smoke_upload.clear();
        self.nuke_sprite_upload.clear();
    }

    pub fn push_sprite(&mut self, inst: MoverInstanceGpu) {
        if self.sprite_upload.len() + self.nuke_sprite_upload.len() < MAX_SPRITE_INSTANCES {
            self.sprite_upload.push(inst);
        }
    }

    /// Nuke warheads draw in the deferred pass, over world nameplates.
    pub fn push_nuke_sprite(&mut self, inst: MoverInstanceGpu) {
        if self.sprite_upload.len() + self.nuke_sprite_upload.len() < MAX_SPRITE_INSTANCES {
            self.nuke_sprite_upload.push(inst);
        }
    }

    pub fn push_trail_segment(&mut self, seg: TrailSegmentGpu) {
        if self.trail_upload.len() + self.nuke_trail_upload.len() < MAX_TRAIL_SEGMENTS {
            self.trail_upload.push(seg);
        }
    }

    pub fn push_nuke_trail_segment(&mut self, seg: TrailSegmentGpu) {
        if self.trail_upload.len() + self.nuke_trail_upload.len() < MAX_TRAIL_SEGMENTS {
            self.nuke_trail_upload.push(seg);
        }
    }

    /// Lays a ribbon through `points`, oldest first and the ship or bomb last. The points are
    /// already on the board, at their own height.
    pub fn push_ribbon(&mut self, look: &RibbonLook, points: &[RibbonPoint], zoom: f32) {
        /// Sharpest bend that one straight segment may cover, as the sine of its angle.
        const BEND: f32 = 0.12;
        const MAX_STEPS: f32 = 4.0;
        let last = points.len().saturating_sub(1);
        let laid = self.wake_upload.len() + self.nuke_smoke_upload.len();
        if last == 0 || laid + last * MAX_STEPS as usize > MAX_RIBBON_SEGMENTS {
            return;
        }
        let list = if look.kind == RibbonKind::Wake {
            &mut self.wake_upload
        } else {
            &mut self.nuke_smoke_upload
        };
        let start = list.len();
        let shader_look = [
            f32::from(look.kind as u8),
            look.size,
            power_of_two(look.grain.max(1e-3)),
            f32::from(
                u8::from(look.detail) | u8::from(look.moving) << 1 | u8::from(look.burning) << 2,
            ),
        ];
        let tangent = |i: usize| {
            let (a, b) = (points[i.saturating_sub(1)].at, points[(i + 1).min(last)].at);
            let d = [b[0] - a[0], b[1] - a[1]];
            let len = length(d).max(1e-6);
            [d[0] / len, d[1] / len]
        };
        // Newest last: where a trail crosses itself the fresh part goes on top.
        let mut travelled = 0.0;
        let mut older = points[0];
        let mut older_t = tangent(0);
        for i in 1..=last {
            let (tail, tail_t) = (older, older_t);
            let (head, head_t) = (points[i], tangent(i));
            let cross = tail_t[0] * head_t[1] - tail_t[1] * head_t[0];
            let ahead = tail_t[0] * head_t[0] + tail_t[1] * head_t[1] > 0.0;
            let bend = if ahead { cross.abs() } else { 1.0 };
            let steps = (bend / BEND).ceil().clamp(1.0, MAX_STEPS);
            for step in 1..=steps as usize {
                let (joint, joint_t) = if step == steps as usize {
                    (head, head_t)
                } else {
                    curve_joint(tail, tail_t, head, head_t, step as f32 / steps)
                };
                let len = length([joint.at[0] - older.at[0], joint.at[1] - older.at[1]]) * zoom;
                list.push(RibbonSegmentGpu {
                    p0: older.at,
                    p1: joint.at,
                    t0: older_t,
                    t1: joint_t,
                    age: [older.age, joint.age],
                    behind: [travelled, travelled + len],
                    color: look.color,
                    look: shader_look,
                });
                travelled += len;
                (older, older_t) = (joint, joint_t);
            }
        }
        // The shader measures from the head back.
        for segment in &mut list[start..] {
            segment.behind = segment.behind.map(|at| travelled - at);
        }
    }

    fn write_buffers(&mut self, context: &gpu::Context) {
        upload_pair(
            context,
            &mut self.sprite_buffers,
            &mut self.sprite_slot,
            "mover_sprite_instances",
            MAX_SPRITE_INSTANCES,
            &self.sprite_upload,
            &self.nuke_sprite_upload,
        );
        upload_pair(
            context,
            &mut self.trail_buffers,
            &mut self.trail_slot,
            "mover_trail_instances",
            MAX_TRAIL_SEGMENTS,
            &self.trail_upload,
            &self.nuke_trail_upload,
        );
        upload_pair(
            context,
            &mut self.ribbon_buffers,
            &mut self.ribbon_slot,
            "mover_ribbon_instances",
            MAX_RIBBON_SEGMENTS,
            &self.wake_upload,
            &self.nuke_smoke_upload,
        );
    }

    /// Projects ground movers onto the tabletop. Nuke sprites and trails fly through the air: the
    /// caller pushes them already projected at their own height, so they are skipped here.
    pub fn project_tabletop(&mut self, tabletop: &crate::map_renderer::Tabletop) {
        for sprite in &mut self.sprite_upload {
            sprite.world_pos = tabletop.project(sprite.world_pos);
        }
        for trail in &mut self.trail_upload {
            trail.p0 = tabletop.project(trail.p0);
            trail.p1 = tabletop.project(trail.p1);
        }
    }

    pub fn has_deferred_nukes(&self) -> bool {
        !self.nuke_trail_upload.is_empty()
            || !self.nuke_smoke_upload.is_empty()
            || !self.nuke_sprite_upload.is_empty()
    }

    pub fn sprite_count(&self) -> u32 {
        self.sprite_upload.len() as u32
    }

    pub fn trail_count(&self) -> u32 {
        (self.trail_upload.len() + self.wake_upload.len()) as u32
    }

    pub fn nuke_sprite_count(&self) -> u32 {
        self.nuke_sprite_upload.len() as u32
    }

    pub fn nuke_trail_count(&self) -> u32 {
        (self.nuke_trail_upload.len() + self.nuke_smoke_upload.len()) as u32
    }

    pub fn draw(
        &mut self,
        encoder: &mut gpu::CommandEncoder,
        target_view: gpu::TextureView,
        globals: MoverGlobals,
        context: &gpu::Context,
    ) {
        let sprite_count = self.sprite_upload.len() as u32;
        let trail_count = self.trail_upload.len() as u32;
        let wake_count = self.wake_upload.len() as u32;

        self.write_buffers(context);

        if sprite_count == 0 && trail_count == 0 && wake_count == 0 {
            return;
        }

        let mut pass = encoder.render(
            "mover_pass",
            gpu::RenderTargetSet {
                colors: &[gpu::RenderTarget {
                    view: target_view,
                    init_op: gpu::InitOp::Load,
                    finish_op: gpu::FinishOp::Store,
                }],
                depth_stencil: None,
            },
        );

        let globals = MoverGlobals {
            sprite_count,
            trail_count,
            ..globals
        };

        if trail_count > 0 {
            let trail_data = MoverTrailShaderData { globals };
            let mut rc = pass.with(&self.trail_pipeline);
            rc.bind(0, &trail_data);
            rc.bind_vertex(0, self.trail_buffers[self.trail_slot].buffer.at(0));
            rc.draw(0, VERTS_PER_QUAD, 0, trail_count);
        }

        if wake_count > 0 {
            let wake_data = MoverTrailShaderData { globals };
            let mut rc = pass.with(&self.wake_pipeline);
            rc.bind(0, &wake_data);
            rc.bind_vertex(0, self.ribbon_buffers[self.ribbon_slot].buffer.at(0));
            rc.draw(0, VERTS_PER_QUAD, 0, wake_count);
        }

        if sprite_count > 0 {
            let sprite_data = MoverSpriteShaderData {
                globals,
                sprite_atlas: self.atlas.view,
                sprite_sampler: self.sampler,
            };
            let mut rc = pass.with(&self.sprite_pipeline);
            rc.bind(0, &sprite_data);
            rc.bind_vertex(0, self.sprite_buffers[self.sprite_slot].buffer.at(0));
            rc.draw(0, VERTS_PER_QUAD, 0, sprite_count);
        }
    }

    /// Deferred nuke pass: warheads + exhaust drawn OVER world nameplates so the
    /// projectile stays visible while crossing avatar/troop rows.
    pub fn draw_deferred_nukes(
        &self,
        encoder: &mut gpu::CommandEncoder,
        target_view: gpu::TextureView,
        globals: MoverGlobals,
    ) {
        let trail_count = self.nuke_trail_upload.len() as u32;
        let smoke_count = self.nuke_smoke_upload.len() as u32;
        let sprite_count = self.nuke_sprite_upload.len() as u32;
        if trail_count == 0 && smoke_count == 0 && sprite_count == 0 {
            return;
        }

        let mut pass = encoder.render(
            "nuke_deferred_pass",
            gpu::RenderTargetSet {
                colors: &[gpu::RenderTarget {
                    view: target_view,
                    init_op: gpu::InitOp::Load,
                    finish_op: gpu::FinishOp::Store,
                }],
                depth_stencil: None,
            },
        );
        if trail_count > 0 {
            let trail_data = MoverTrailShaderData {
                globals: MoverGlobals {
                    sprite_count: 0,
                    trail_count,
                    ..globals
                },
            };
            let mut rc = pass.with(&self.trail_pipeline);
            rc.bind(0, &trail_data);
            let trail_offset = self.trail_upload.len() * std::mem::size_of::<TrailSegmentGpu>();
            rc.bind_vertex(
                0,
                self.trail_buffers[self.trail_slot]
                    .buffer
                    .at(trail_offset as u64),
            );
            rc.draw(0, VERTS_PER_QUAD, 0, trail_count);
        }
        if smoke_count > 0 {
            let smoke_data = MoverTrailShaderData { globals };
            let mut rc = pass.with(&self.smoke_pipeline);
            rc.bind(0, &smoke_data);
            let smoke_offset = self.wake_upload.len() * size_of::<RibbonSegmentGpu>();
            rc.bind_vertex(
                0,
                self.ribbon_buffers[self.ribbon_slot]
                    .buffer
                    .at(smoke_offset as u64),
            );
            rc.draw(0, VERTS_PER_QUAD, 0, smoke_count);
        }
        if sprite_count > 0 {
            let sprite_data = MoverSpriteShaderData {
                globals: MoverGlobals {
                    sprite_count,
                    trail_count: 0,
                    ..globals
                },
                sprite_atlas: self.atlas.view,
                sprite_sampler: self.sampler,
            };
            let mut rc = pass.with(&self.sprite_pipeline);
            rc.bind(0, &sprite_data);
            let sprite_offset = self.sprite_upload.len() * std::mem::size_of::<MoverInstanceGpu>();
            rc.bind_vertex(
                0,
                self.sprite_buffers[self.sprite_slot]
                    .buffer
                    .at(sprite_offset as u64),
            );
            rc.draw(0, VERTS_PER_QUAD, 0, sprite_count);
        }
    }

    pub fn destroy(&mut self, render_ctx: &RenderContext) {
        render_ctx
            .context
            .destroy_render_pipeline(&mut self.sprite_pipeline);
        render_ctx
            .context
            .destroy_render_pipeline(&mut self.trail_pipeline);
        render_ctx
            .context
            .destroy_render_pipeline(&mut self.wake_pipeline);
        render_ctx
            .context
            .destroy_render_pipeline(&mut self.smoke_pipeline);
        for slot in self.sprite_buffers {
            render_ctx.context.destroy_buffer(slot.buffer);
        }
        for slot in self.trail_buffers {
            render_ctx.context.destroy_buffer(slot.buffer);
        }
        for slot in self.ribbon_buffers {
            render_ctx.context.destroy_buffer(slot.buffer);
        }
        render_ctx.context.destroy_sampler(self.sampler);
        self.atlas.destroy(render_ctx);
    }
}
