use derive_new::new;
use serde::{Deserialize, Serialize};

#[derive(new, Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Sprite {
    #[new(value = "0x00")]
    pub x: usize,
    #[new(value = "0x00")]
    pub y: usize,
    #[new(value = "0")]
    pub tile_index: usize,
    // 0 or 1, to select the nametable
    #[new(value = "0")]
    pub name_select: usize,
    #[new(value = "false")]
    pub flip_x: bool,
    #[new(value = "false")]
    pub flip_y: bool,
    #[new(value = "0")]
    pub priority: usize,
    #[new(value = "0")]
    pub palette_index: usize,
    #[new(value = "0")]
    pub size_select: usize,
    #[new(value = "false")]
    pub msb_x: bool,
}

impl Sprite {
    /// Get the index (not address) of the tile for this sprite
    pub fn tile_index(&self) -> usize {
        (self.name_select << 8) + self.tile_index
    }
    /// Get the address of the palette for thissprite
    pub fn palette_addr(&self) -> usize {
        0x80 + 0x10 * self.palette_index
    }
}
