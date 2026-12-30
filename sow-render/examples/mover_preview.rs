//! Offscreen visual check for the trails of warships and bombs, the warhead glow and the
//! launch selection-ring, without a browser. Saves PNGs for inspection.
//!
//! Run: cargo run -p sow-render --example mover_preview [out_dir]

use blade_graphics as gpu;
use sow_render::mover_renderer::{
    MoverGlobals, MoverInstanceGpu, MoverRenderer, RibbonKind, RibbonLook, RibbonPoint,
    TRAIL_STYLE_FLAT, TrailSegmentGpu,
};
use sow_render::shader_params::shader_defaults;
use sow_render::sprite_atlas::{MoverSpriteId, UnitAtlasImages};
use sow_render::text::{TextAtlasImages, TextRenderer};

const SCREEN: [f32; 2] = [1200.0, 1000.0];
const SEA: [f32; 4] = [0.040, 0.135, 0.255, 1.0];
const LAND: [f32; 4] = [0.190, 0.240, 0.105, 1.0];

/// A plain band across the picture, to judge the trails over sea and land.
fn ground(mover: &mut MoverRenderer, zoom: f32, top: f32, bottom: f32, color: [f32; 4]) {
    let y = (top + bottom) * 0.5 / zoom;
    mover.push_trail_segment(TrailSegmentGpu {
        p0: [0.0, y],
        p1: [SCREEN[0] / zoom, y],
        width: bottom - top,
        color,
        style: TRAIL_STYLE_FLAT,
    });
}

/// Ages of the joints of a bomb's trail: its thin line first, then its smoke.
fn bomb_ages(secs: f32, flown: f32) -> impl Iterator<Item = f32> {
    let smoke = secs.min(flown);
    (0..14)
        .map(move |i| flown + (smoke - flown) * i as f32 / 14.0)
        .filter(move |_| flown > secs)
        .chain((0..=16).rev().map(move |i| smoke * i as f32 / 16.0))
}

/// Lays the ribbon of something that follows `at` (seconds ago → board position), with joints at
/// the given ages, and returns its head and heading.
fn lay(
    mover: &mut MoverRenderer,
    zoom: f32,
    look: RibbonLook,
    ages: impl Iterator<Item = f32>,
    at: impl Fn(f32) -> [f32; 2],
) -> ([f32; 2], f32) {
    let points: Vec<RibbonPoint> = ages.map(|age| RibbonPoint { at: at(age), age }).collect();
    mover.push_ribbon(&look, &points, zoom);
    let (head, before) = (at(0.0), at(0.02));
    let heading = (head[1] - before[1]).atan2(head[0] - before[0]) + std::f32::consts::FRAC_PI_2;
    (head, heading)
}

fn bombs(mover: &mut MoverRenderer, zoom: f32, size: f32, detail: bool) {
    ground(mover, zoom, 0.0, 500.0, SEA);
    ground(mover, zoom, 500.0, SCREEN[1], LAND);
    for (row, (kind, sprite, fuel)) in [
        (RibbonKind::Atom, MoverSpriteId::AtomBomb, [1.0, 0.353, 0.0]),
        (RibbonKind::Hydrogen, MoverSpriteId::HydrogenBomb, [0.10, 0.42, 1.0]),
        (RibbonKind::Mirv, MoverSpriteId::Mirv, [1.0, 0.55, 0.08]),
    ]
    .into_iter()
    .enumerate()
    {
        // A flight of 26 tiles per second over the top of its arc.
        let flight = move |age: f32| {
            let x = 1050.0 / zoom - age * 26.0;
            let bend = (x * zoom - 600.0) / 600.0;
            [x, (150.0 + 260.0 * row as f32 + 90.0 * bend * bend) / zoom]
        };
        let look = RibbonLook {
            kind,
            size,
            grain: 0.42 * size / zoom,
            color: [fuel[0], fuel[1], fuel[2], 1.0],
            detail,
            moving: true,
            burning: true,
        };
        let ages = bomb_ages(kind.secs(), 1000.0 / zoom / 26.0);
        let (head, heading) = lay(mover, zoom, look, ages, flight);
        let (uv_rect, rotation) = sprite.facing(heading);
        mover.push_nuke_sprite(MoverInstanceGpu {
            world_pos: head,
            size: size / zoom,
            rotation,
            color: [1.0; 4],
            uv_rect,
            height: 0.0,
            fx: 1.0,
        });
    }
    for i in 0..7 {
        let slope = -0.5 + i as f32 / 6.0;
        let look = RibbonLook {
            kind: RibbonKind::Warhead,
            size: size * 0.9,
            grain: 0.42 * size / zoom,
            color: [1.0, 0.353, 0.0, 1.0],
            detail,
            moving: true,
            burning: true,
        };
        let ages = bomb_ages(RibbonKind::Warhead.secs(), 1.1);
        let (head, heading) = lay(mover, zoom, look, ages, |age| {
            let t = 1.0 - age * 0.9;
            [(600.0 + slope * 520.0 * t) / zoom, (790.0 + 170.0 * t * t) / zoom]
        });
        let (uv_rect, rotation) = MoverSpriteId::AtomBomb.facing(heading);
        mover.push_nuke_sprite(MoverInstanceGpu {
            world_pos: head,
            size: size * 0.9 / zoom,
            rotation,
            color: [1.0; 4],
            uv_rect,
            height: 0.0,
            fx: 1.0,
        });
    }
}

fn ships(mover: &mut MoverRenderer, zoom: f32, hull: f32, detail: bool) {
    ground(mover, zoom, 0.0, SCREEN[1], SEA);
    let teams = [[0.90, 0.16, 0.12], [0.10, 0.42, 0.95], [0.98, 0.72, 0.08], [0.20, 0.72, 0.28]];
    for (i, rgb) in teams.into_iter().enumerate() {
        let speed = [5.2_f32, 7.2, 9.0, 10.4][i];
        let y = 120.0 + 230.0 * i as f32;
        let course = move |age: f32| {
            let s = (1040.0 / zoom - age * speed).max(60.0 / zoom);
            let turn = ((s * zoom - 430.0) / 130.0).tanh();
            [s, (y + 60.0 + 62.0 * turn) / zoom]
        };
        let look = RibbonLook {
            kind: RibbonKind::Wake,
            size: hull,
            grain: 0.24 * hull / zoom,
            color: [rgb[0] * 0.7 + 0.3, rgb[1] * 0.7 + 0.3, rgb[2] * 0.7 + 0.3, 1.0],
            detail,
            moving: true,
            burning: false,
        };
        // Joints as the game leaves them: two tiles apart, closer in turns.
        let secs = RibbonKind::Wake.secs().min(980.0 / zoom / speed);
        let joints = (secs * speed / 1.2).ceil() as usize;
        let ages = (0..=joints).rev().map(|i| secs * i as f32 / joints as f32);
        let (head, heading) = lay(mover, zoom, look, ages, course);
        let era = [0, 2, 3, 6][i];
        let (uv_rect, rotation) = MoverSpriteId::Warship.facing_for_era(era, heading);
        let bow = 0.42 * hull / zoom;
        mover.push_sprite(MoverInstanceGpu {
            world_pos: [head[0] - bow * heading.sin(), head[1] + bow * heading.cos()],
            size: hull / zoom,
            rotation,
            color: [rgb[0], rgb[1], rgb[2], 1.0],
            uv_rect,
            height: 0.0,
            fx: -1.0,
        });
    }
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "outputs/mover-preview".to_string());
    std::fs::create_dir_all(&out_dir).unwrap();

    let context = unsafe {
        gpu::Context::init(gpu::ContextDesc {
            presentation: false,
            ..Default::default()
        })
    }
    .expect("headless GPU context");
    let mut encoder = context.create_command_encoder(gpu::CommandEncoderDesc {
        name: "mover_preview",
        buffer_count: 2,
        manual_barriers: false,
    });
    let format = gpu::TextureFormat::Rgba8Unorm;
    let mut mover = MoverRenderer::new(&context, format, &UnitAtlasImages);
    let mut text = TextRenderer::new(&context, format, &TextAtlasImages);

    encoder.start();
    mover.upload_atlas(&mut encoder, &context);
    text.init_textures(&mut encoder);
    text.upload_atlas(&mut encoder, &context);
    let sp = context.submit(&mut encoder);
    context.wait_for(&sp, !0).unwrap();

    type Scene = fn(&mut MoverRenderer, f32, f32, bool);
    for (name, scene, zoom, size, detail) in [
        ("bombs_far", bombs as Scene, 3.0, 26.0, true),
        ("bombs_near", bombs as Scene, 16.0, 40.0, true),
        ("bombs_low", bombs as Scene, 3.0, 26.0, false),
        ("ships_far", ships as Scene, 5.0, 22.0, true),
        ("ships_mid", ships as Scene, 20.0, 26.0, true),
        ("ships_near", ships as Scene, 56.0, 56.0, true),
        ("ships_low", ships as Scene, 20.0, 26.0, false),
    ] {
        let params = shader_defaults();
        mover.begin_frame();
        scene(&mut mover, zoom, size, detail);

        text.begin_frame();
        text.push_selection_ring(
            [110.0, 900.0],
            [46.0, 46.0],
            1.0,
            1.0,
            0.0,
            0.0,
            0.5,
            [0.35, 0.85, 0.98, 0.9],
            [0.9, 0.98, 1.0, 0.92],
        );
        text.prepare_draw(&context);

        let target = context.create_texture(gpu::TextureDesc {
            name: "mover_preview_target",
            format,
            size: gpu::Extent {
                width: SCREEN[0] as u32,
                height: SCREEN[1] as u32,
                depth: 1,
            },
            dimension: gpu::TextureDimension::D2,
            array_layer_count: 1,
            mip_level_count: 1,
            sample_count: 1,
            usage: gpu::TextureUsage::COPY
                | gpu::TextureUsage::RESOURCE
                | gpu::TextureUsage::TARGET,
            external: None,
        });
        let view = context.create_texture_view(
            target,
            gpu::TextureViewDesc {
                name: "mover_preview_target_view",
                format,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );
        encoder.start();
        encoder.init_texture(target);
        let globals = MoverGlobals {
            camera_pos: [0.0, 0.0],
            zoom,
            sprite_count: 0,
            screen_size: SCREEN,
            trail_count: 0,
            time: 1.0,
            shader_params: params,
        };
        mover.draw(&mut encoder, view, globals, &context);
        mover.draw_deferred_nukes(&mut encoder, view, globals);
        text.draw_range(&mut encoder, view, SCREEN, &params, 0..text.instance_count());

        let bytes_per_row = (SCREEN[0] as u32 * 4 + 255) & !255;
        let readback = context.create_buffer(gpu::BufferDesc {
            name: "mover_preview_readback",
            size: (bytes_per_row * SCREEN[1] as u32) as u64,
            memory: gpu::Memory::Shared,
        });
        let mut transfer = encoder.transfer("mover_preview_readback");
        transfer.copy_texture_to_buffer(
            target.into(),
            readback.into(),
            bytes_per_row,
            gpu::Extent {
                width: SCREEN[0] as u32,
                height: SCREEN[1] as u32,
                depth: 1,
            },
        );
        drop(transfer);
        let sp = context.submit(&mut encoder);
        context.wait_for(&sp, !0).unwrap();
        let data = unsafe {
            std::slice::from_raw_parts(
                readback.data().cast::<u8>(),
                (bytes_per_row * SCREEN[1] as u32) as usize,
            )
        };
        let w = SCREEN[0] as u32;
        let h = SCREEN[1] as u32;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let src = (y * bytes_per_row) as usize;
            let dst = (y * w * 4) as usize;
            pixels[dst..dst + (w * 4) as usize].copy_from_slice(&data[src..src + (w * 4) as usize]);
        }
        let path = format!("{out_dir}/{name}.png");
        image::RgbaImage::from_raw(w, h, pixels)
            .unwrap()
            .save(&path)
            .unwrap();
        println!("wrote {path}");
        context.destroy_buffer(readback);
        context.destroy_texture_view(view);
        context.destroy_texture(target);
    }
}
