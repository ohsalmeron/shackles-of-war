use blade_graphics as gpu;

/// Fixed sprite slots for GPU-instanced movers (must match WGSL / client mapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum MoverSpriteId {
    TransportShip = 0,
    TradeShip = 1,
    Warship = 2,
    AtomBomb = 3,
    SamMissile = 4,
    HydrogenBomb = 5,
    Mirv = 6,
}

impl MoverSpriteId {
    /// Logical sprite kinds (ships share 8 era rows each; projectiles keep 1 row each).
    pub const COUNT: usize = 7;
    /// Era rows per ship class (`Ancient..Future`).
    pub const SHIP_ERAS: u32 = 8;
    /// Total atlas rows: 3 ship classes × 8 eras + 4 projectile rows.
    pub const ROWS: u32 = Self::SHIP_ERAS * 3 + 4;
    /// Atlas columns: the unit facing N, NE, E, SE, S, SW, W and NW.
    pub const FACINGS: u32 = 8;
    pub const ATLAS_CELL: u32 = 128;

    #[inline]
    pub fn row(self, era: u8) -> u32 {
        let e = u32::from(era.min(7));
        match self {
            Self::TransportShip => e,
            Self::TradeShip => Self::SHIP_ERAS + e,
            Self::Warship => Self::SHIP_ERAS * 2 + e,
            Self::AtomBomb => Self::SHIP_ERAS * 3,
            Self::SamMissile => Self::SHIP_ERAS * 3 + 1,
            Self::HydrogenBomb => Self::SHIP_ERAS * 3 + 2,
            Self::Mirv => Self::SHIP_ERAS * 3 + 3,
        }
    }

    fn cell_row(row: u32, column: u32) -> [f32; 4] {
        let (width, height) = (1.0 / Self::FACINGS as f32, 1.0 / Self::ROWS as f32);
        let (u, v) = (column as f32 * width, row as f32 * height);
        [u, v, u + width, v + height]
    }

    /// The picture that faces closest to `angle` (0 = up, clockwise) and how far to turn it to
    /// match. At most 22.5 degrees are left, so the unit keeps its perspective and still turns
    /// smoothly.
    pub fn facing_for_era(self, era: u8, angle: f32) -> ([f32; 4], f32) {
        let row = self.row(era);
        if self == Self::SamMissile {
            // A single picture that turns whole.
            return (Self::cell_row(row, 0), angle);
        }
        let step = std::f32::consts::TAU / Self::FACINGS as f32;
        let nearest = (angle / step).round();
        let column = (nearest as i32).rem_euclid(Self::FACINGS as i32) as u32;
        (Self::cell_row(row, column), angle - nearest * step)
    }

    pub fn facing(self, angle: f32) -> ([f32; 4], f32) {
        self.facing_for_era(0, angle)
    }
}

#[cfg(not(target_arch = "wasm32"))]
const UNITS_ATLAS_BYTES: &[u8] = crate::UNITS_ATLAS_BYTES;

/// Browser-decoded unit atlas mipmaps on web; native builds embed `units-atlas.webp`.
#[cfg(target_arch = "wasm32")]
pub struct UnitAtlasImages {
    pub mips: [web_sys::ImageBitmap; 3],
}

#[cfg(not(target_arch = "wasm32"))]
pub struct UnitAtlasImages;

/// Full size, half and quarter: from afar a unit is a sixth of its picture, and sampled from the
/// full one it would sparkle as it moves and turns.
pub(crate) const MIPS: u32 = 3;

pub struct SpriteAtlas {
    pub texture: gpu::Texture,
    pub view: gpu::TextureView,
    pub buffer: Option<gpu::Buffer>,
    pub width: u32,
    pub height: u32,
}

impl SpriteAtlas {
    pub fn new(context: &gpu::Context, images: &UnitAtlasImages) -> Self {
        let width = MoverSpriteId::FACINGS * MoverSpriteId::ATLAS_CELL;
        let height = MoverSpriteId::ROWS * MoverSpriteId::ATLAS_CELL;
        // sRGB like the building atlas: a sheet shows on the map in the colours it was painted.
        let format = gpu::TextureFormat::Rgba8UnormSrgb;
        let texture = context.create_texture(gpu::TextureDesc {
            name: "mover_atlas",
            format,
            size: extent(width, height),
            dimension: gpu::TextureDimension::D2,
            array_layer_count: 1,
            mip_level_count: MIPS,
            sample_count: 1,
            usage: gpu::TextureUsage::COPY | gpu::TextureUsage::RESOURCE,
            external: None,
        });
        let view = context.create_texture_view(
            texture,
            gpu::TextureViewDesc {
                name: "mover_atlas_view",
                format,
                dimension: gpu::ViewDimension::D2,
                subresources: &gpu::TextureSubresources::default(),
            },
        );

        #[cfg(target_arch = "wasm32")]
        let buffer = {
            for mip in 0..MIPS {
                let bmp = &images.mips[mip as usize];
                if let Err(error) = context.copy_image_bitmap_to_texture(
                    bmp,
                    gpu::TexturePiece {
                        mip_level: mip,
                        ..texture.into()
                    },
                ) {
                    web_sys::console::error_2(
                        &format!("mover_atlas mip {mip}: upload failed").into(),
                        &error,
                    );
                }
            }
            None
        };

        #[cfg(not(target_arch = "wasm32"))]
        let buffer = {
            let _: &UnitAtlasImages = images;
            // assets/art/unit-sheets, 28 rows in MoverSpriteId order, by pack-building-atlas.
            let mut level = image::load_from_memory(UNITS_ATLAS_BYTES)
                .expect("failed to load units atlas bytes")
                .to_rgba8();
            assert_eq!(
                level.dimensions(),
                (width, height),
                "units atlas must be {}x{} cells of {}px; run pack-building-atlas",
                MoverSpriteId::FACINGS,
                MoverSpriteId::ROWS,
                MoverSpriteId::ATLAS_CELL
            );
            let mut pixels = Vec::new();
            for mip in 0..MIPS {
                if mip > 0 {
                    level = halved(&level);
                }
                pixels.extend_from_slice(level.as_raw());
            }

            let buffer = context.create_buffer(gpu::BufferDesc {
                name: "mover_atlas_upload",
                size: pixels.len() as u64,
                memory: gpu::Memory::Upload,
            });
            // Blade's upload buffer is host-mapped for its full size.
            unsafe { std::ptr::copy_nonoverlapping(pixels.as_ptr(), buffer.data(), pixels.len()) };
            context.sync_buffer(buffer, 0, buffer.size());
            Some(buffer)
        };

        Self {
            texture,
            view,
            buffer,
            width,
            height,
        }
    }

    pub fn upload(&self, encoder: &mut gpu::CommandEncoder, context: &gpu::Context) {
        let Some(buffer) = self.buffer else {
            return;
        };
        context.sync_buffer(buffer, 0, buffer.size());
        let mut transfer = encoder.transfer("mover_atlas_upload");
        let mut offset = 0;
        for mip_level in 0..MIPS {
            let (width, height) = (self.width >> mip_level, self.height >> mip_level);
            transfer.copy_buffer_to_texture(
                buffer.at(offset),
                width * 4,
                gpu::TexturePiece {
                    mip_level,
                    ..self.texture.into()
                },
                extent(width, height),
            );
            offset += u64::from(width * height * 4);
        }
    }

    pub fn destroy(&mut self, render_ctx: &crate::context::RenderContext) {
        render_ctx.context.destroy_texture_view(self.view);
        render_ctx.context.destroy_texture(self.texture);
        if let Some(buffer) = self.buffer {
            render_ctx.context.destroy_buffer(buffer);
        }
    }
}

fn extent(width: u32, height: u32) -> gpu::Extent {
    gpu::Extent {
        width,
        height,
        depth: 1,
    }
}

/// Half-size copy: each pixel is the mean of four, weighted by alpha so that clear ones do not
/// darken the outline.
#[cfg(not(target_arch = "wasm32"))]
fn halved(source: &image::RgbaImage) -> image::RgbaImage {
    image::RgbaImage::from_fn(source.width() / 2, source.height() / 2, |x, y| {
        let mut sum = [0u32; 3];
        let mut alpha = 0u32;
        for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            let [r, g, b, a] = source.get_pixel(x * 2 + dx, y * 2 + dy).0.map(u32::from);
            alpha += a;
            for (sum, channel) in sum.iter_mut().zip([r, g, b]) {
                *sum += channel * a;
            }
        }
        let [r, g, b] = sum.map(|channel| (channel / alpha.max(1)) as u8);
        image::Rgba([r, g, b, (alpha / 4) as u8])
    })
}
