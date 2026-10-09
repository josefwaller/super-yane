use crate::Background;
use crate::{
    ppu::{
        Matrix, Sprite,
        background::{BackgroundPixel, WindowMaskLogic},
        color_math::{ColorBlendMode, ColorMathSource},
        window::{Window, WindowRegion},
    },
    utils::rgb_to_color,
};
use derive_new::new;

use crate::utils::{bit, color_to_rgb_bytes, from_direct_color};
use log::*;
use serde::{Deserialize, Serialize};
use serde_big_array::BigArray;

pub const SCREEN_HEIGHT_NORMAL: usize = 2 * 226;
pub const SCREEN_HEIGHT_OVERSCAN: usize = 2 * 240;
pub const SCREEN_RESOLUTION: [usize; 2] = [512, 480];
pub const MASTER_CYCLES_PER_DOT: usize = 4;
pub const DOTS_PER_SCANLINE: usize = 1364 / 4;
pub const SCANLINES: usize = 262;

pub const NUM_SPRITES: usize = 0x80;

#[derive(Debug, Copy, Clone, Default, Serialize, Deserialize, PartialEq)]
pub enum TimerMode {
    #[default]
    Disabled,
    Horizontal,
    Vertical,
    HorizontalVertical,
}

impl From<u8> for TimerMode {
    fn from(value: u8) -> Self {
        use TimerMode::*;
        match value & 0x03 {
            0 => Disabled,
            1 => Horizontal,
            2 => Vertical,
            3 => HorizontalVertical,
            _ => unreachable!(),
        }
    }
}

#[derive(PartialEq, PartialOrd, Debug, Copy, Clone, Serialize, Deserialize)]
pub enum VramIncMode {
    /// Increment after reading the high byte or writing the low byte
    LowReadWrite = 0,
    /// Increment after reading the low byte or writing the high byte
    HighReadWrite = 1,
}

impl std::fmt::Display for VramIncMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Self::LowReadWrite => "Low Read/Write",
                Self::HighReadWrite => "High Read/Write",
            }
        )
    }
}

#[repr(u8)]
#[derive(Copy, Clone, Serialize, Deserialize, PartialEq, Debug)]
pub enum Mode7Fill {
    Transparent = 0,
    Character = 1,
}

#[derive(Clone, Copy)]
pub enum PixelSource {
    Oam,
    Background(usize),
}

/// The data for a rendered pixel
#[derive(new, Clone, Copy)]
pub struct PixelData {
    /// The color of the pixel
    color: u16,
    /// The priority of the pixel
    priority: u32,
    /// Whether color math can be applied to the pixel
    allow_color_math: bool,
    /// Where the pixel came from, only used for debugging
    source: PixelSource,
}

fn default_2bpp_cache() -> Box<[[u8; 8]; 0x10000 / 2]> {
    Box::new([[0; 8]; 0x10000 / 2])
}

fn default_oam_buffer() -> [Option<PixelData>; 0x100] {
    [None; 0x100]
}

fn default_screen_buffer() -> Box<[[u8; 3]; SCREEN_RESOLUTION[0] * SCREEN_RESOLUTION[1]]> {
    Box::new([[0; 3]; SCREEN_RESOLUTION[0] * SCREEN_RESOLUTION[1]])
}

#[derive(Clone, Serialize, Deserialize, new)]
pub struct Ppu {
    /// VBlank flag value
    #[new(value = "false")]
    pub vblank: bool,
    /// Forced blanking flag value
    #[new(value = "false")]
    pub forced_blanking: bool,
    /// Brightness value
    #[new(value = "0xF")]
    pub brightness: u8,
    /// High resolution move
    #[new(value = "false")]
    pub high_res: bool,
    /// Interlacing
    #[new(value = "false")]
    pub interlacing: bool,
    /// Overscan mode
    #[new(value = "false")]
    pub overscan: bool,
    /// The current background mode
    #[new(value = "0")]
    pub bg_mode: u32,
    /// Whether BG3 is higher priority
    #[new(value = "false")]
    pub bg3_prio: bool,
    /// The backgrounds
    #[new(default)]
    pub backgrounds: [Background; 4],
    /// The mosaic size
    #[new(value = "1")]
    pub mosaic_size: usize,
    /// Background H off latch
    #[new(value = "0")]
    pub bg_h_off: u32,
    /// Background V off latch
    #[new(value = "0")]
    pub bg_v_off: u32,
    /// Whether objects are enabled on the main screen
    #[new(value = "false")]
    pub obj_main_enable: bool,
    /// Whether objects are enabled on the subscreen
    #[new(value = "false")]
    pub obj_subscreen_enable: bool,
    /// Whether to apply windows to the main screen for OBJ layers
    #[new(value = "false")]
    pub windows_enabled_obj_main: bool,
    /// Whether to apply windows to the subscreen for OBJ layers
    #[new(value = "false")]
    pub windows_enabled_obj_sub: bool,
    /// How much to increment the VRAM ADDR on every read or write
    #[new(value = "1")]
    pub vram_increment_amount: usize,
    /// The current increment mode
    #[new(value = "VramIncMode::LowReadWrite")]
    pub vram_increment_mode: VramIncMode,
    /// The VRAM ADDR.
    /// References a VRAM word, not byte.
    #[new(value = "0")]
    pub vram_addr: usize,
    /// The VRAM address remap mode
    #[new(value = "0")]
    pub vram_remap: u32,
    #[serde(with = "BigArray")]
    /// The VRAM of the PPU
    #[new(value = "[0; 0x10000]")]
    pub vram: [u8; 0x10000],
    // Cache of VRAM decoded in 2BPP format
    // Hopefully speeds things up a bit
    #[serde(skip, default = "default_2bpp_cache")]
    #[new(value = "default_2bpp_cache()")]
    vram_cache_2bpp: Box<[[u8; 8]; 0x10000 / 2]>,
    /// Low byte of the VRAM latch
    #[new(value = "0")]
    vram_latch_low: u8,
    /// High byte of the VRAM latch
    #[new(value = "0")]
    vram_latch_high: u8,
    /// CGRAM, or color ram.
    #[serde(with = "BigArray")]
    #[new(value = "[0; 0x100]")]
    pub cgram: [u16; 0x100],
    /// The CGRAM address value
    #[new(value = "0")]
    pub cgram_addr: usize,
    /// The CGRAM latch value
    #[new(value = "0")]
    cgram_latch: u8,
    /// The CGRAM byte selection boolean (select either the high or low byte when reading/writing
    /// CGRAM)
    #[new(value = "false")]
    cgram_byte: bool,
    /// Screen buffer
    #[serde(skip, default = "default_screen_buffer")]
    #[new(value = "default_screen_buffer()")]
    pub screen_buffer: Box<[[u8; 3]; SCREEN_RESOLUTION[0] * SCREEN_RESOLUTION[1]]>,
    /// The number of master cycles that have passed, used to track the dot
    #[new(value = "0")]
    pub master_cycles: usize,
    /// The currently selected sizes of the OAM sprites
    #[new(value = "[(8, 8), (16, 16)]")]
    pub oam_sizes: [(usize, usize); 2],
    // Internal OAM address
    #[new(value = "0")]
    pub oam_addr: usize,
    /// OAM Priority rotation, controls which sprites are drawn on top of other sprites
    #[new(value = "0")]
    pub oam_priority_rotation: usize,
    /// The last value written to the OAM address.
    /// Basically the OAM address but does not change on read/write.
    /// OAMADDR is reset to this value once per frame
    #[new(value = "0")]
    last_written_oam_addr: usize,
    /// The OAM name address, i.e. where in VRAM sprite data starts
    #[new(value = "0")]
    pub oam_name_addr: usize,
    /// The OAM name select, i.e. how much of an offset there is between sprites
    /// with name select 0 and 1
    #[new(value = "0x1000")]
    pub oam_name_select: usize,
    /// The OAM latch
    #[new(value = "0")]
    pub oam_latch: u8,
    /// The OAM data
    #[serde(with = "BigArray")]
    #[new(value = "[Sprite::default(); 0x80]")]
    pub oam_sprites: [Sprite; NUM_SPRITES],
    /// Buffer of OAM pixels for the scanline currently being rendered.
    /// Refreshed every HBlank
    #[serde(skip, default = "default_oam_buffer")]
    #[new(value = "[None; 0x100]")]
    pub oam_buffer: [Option<PixelData>; 0x100],
    /// The current color blend mode for color math
    #[new(value = "ColorBlendMode::Add")]
    pub color_blend_mode: ColorBlendMode,
    /// Whtether color math is enabled on the backdrop
    #[new(value = "false")]
    pub color_math_enable_backdrop: bool,
    /// Whtether color math is enabled on the OAM sprites
    #[new(value = "false")]
    pub color_math_enable_obj: bool,
    /// The fixed color
    #[new(value = "[0; 3]")]
    pub fixed_color: [u16; 3],
    /// The color math source
    #[new(value = "ColorMathSource::Fixed")]
    pub color_math_src: ColorMathSource,
    /// The window region where color math is applied on the main screen
    #[new(value = "WindowRegion::Nowhere")]
    pub color_window_main_region: WindowRegion,
    /// The window region where color math is applied on the main screen
    #[new(value = "WindowRegion::Nowhere")]
    pub color_window_sub_region: WindowRegion,
    /// The windows
    #[new(value = "[Window::default(); 2]")]
    pub windows: [Window; 2],
    /// The color window logic, i.e. how the two windows interact with
    /// each other when masking color math
    #[new(value = "WindowMaskLogic::And")]
    pub color_window_logic: WindowMaskLogic,
    #[serde(default)]
    /// The sprite window logic, i.e. how the two windows interact with
    /// each other when masking OAM sprites
    #[new(value = "WindowMaskLogic::And")]
    pub sprite_window_logic: WindowMaskLogic,
    /// Whether direct color is enabled
    #[new(value = "false")]
    pub direct_color: bool,
    // The matrix values (a, b, c, and d), some of which (a, b) are also used for the
    // multiplication result
    #[new(value = "Matrix::default()")]
    pub matrix: Matrix,
    /// Mode 7 horizontal offset
    #[new(value = "0")]
    pub m7_h_off: i16,
    /// Mode 7 vertical offset
    #[new(value = "0")]
    pub m7_v_off: i16,
    /// Mode 7 latch
    #[new(value = "0")]
    pub m7_latch: u8,
    /// Mode 7 tilemap repeat
    #[new(value = "false")]
    pub m7_repeat: bool,
    /// Mode 7 tilemap fill (if not repeating)
    #[new(value = "Mode7Fill::Transparent")]
    pub m7_fill: Mode7Fill,
    /// Mode 7 flip horizontal
    #[new(value = "false")]
    pub m7_flip_h: bool,
    /// Mode 7 flip vertical
    #[new(value = "false")]
    pub m7_flip_v: bool,
    /// Multiplication value
    #[new(value = "0")]
    pub multi_value: i16,
    /// Multiplication factor
    #[new(value = "0")]
    pub multi_factor: i8,
    /// Multiplication latch
    #[new(value = "0")]
    pub multi_latch: u8,
    /// Multiplication result
    #[new(value = "0")]
    pub multi_res: i32,
    /// Vertical count of the current mosaic block.
    /// Basically a countdown (or count up) until when to recompute the mosaic latches
    #[new(value = "0")]
    mosaic_v_latch: usize,
    /// Interlace field, should be toggled every frame
    #[new(value = "false")]
    pub interlace_field: bool,
    /// Last latched horizontal dot position
    #[new(value = "0")]
    pub h_latch: usize,
    /// Last lateched vertical dot position
    #[new(value = "0")]
    pub v_latch: usize,
    /// Latch to determine whether to return the high or low value from dot positions
    #[new(value = "false")]
    pub ophct_latch: bool,
    /// IRQ timer H target
    #[new(value = "0x1FF")]
    pub h_timer: u16,
    /// IRQ timer V target
    #[new(value = "0x1FF")]
    pub v_timer: u16,
    /// The /IRQ line, which actually triggers an IRQ
    /// Only cleared on read of $4211
    #[new(value = "false")]
    pub trigger_irq: bool,
    #[new(value = "TimerMode::Disabled")]
    pub timer_mode: TimerMode,
    #[new(value = "0")]
    pub counter_latch: u8,
    #[new(value = "0")]
    pub total_frames: usize,
}

impl Default for Ppu {
    fn default() -> Self {
        Ppu::new()
    }
}

impl Ppu {
    pub fn read_byte(&mut self, addr: usize, open_bus: u8) -> u8 {
        match addr {
            0x2134..=0x2136 => self.multi_res.to_le_bytes()[addr - 0x2134],
            0x2137 => {
                if self.counter_latch == 0 {
                    let (x, y) = self.dot_xy();
                    // Update latches
                    self.h_latch = x;
                    self.v_latch = y;
                }
                self.counter_latch = 1;
                open_bus
            }
            0x2138 => {
                let value = self.read_oam_byte(self.oam_addr);
                self.inc_oam_addr();
                value
            }
            0x2139 => {
                let val = self.vram_latch_low;
                if self.vram_increment_mode == VramIncMode::LowReadWrite {
                    self.refresh_vram_latch();
                    self.inc_vram_addr();
                }
                val
            }
            0x213A => {
                let val = self.vram_latch_high;
                if self.vram_increment_mode == VramIncMode::HighReadWrite {
                    self.refresh_vram_latch();
                    self.inc_vram_addr();
                }
                val
            }
            0x213B => {
                let val = self.cgram[self.cgram_addr].to_le_bytes();
                let v = if self.cgram_byte {
                    self.inc_cgram_addr();
                    val[1]
                } else {
                    val[0]
                };
                self.cgram_byte = !self.cgram_byte;
                v
            }
            0x213C => {
                let vals = (self.h_latch as u16).to_le_bytes();
                let v = if self.ophct_latch {
                    (vals[1] & 0x01) | (open_bus & 0xFE)
                } else {
                    vals[0]
                };
                self.ophct_latch = !self.ophct_latch;
                v
            }
            0x213D => {
                let vals = (self.v_latch as u16).to_le_bytes();
                let v = if self.ophct_latch {
                    (vals[1] & 0x01) | (open_bus & 0xFE)
                } else {
                    vals[0]
                };
                self.ophct_latch = !self.ophct_latch;
                v
            }
            0x213E => {
                warn!("Read from PPU STAT 1");
                0
            }
            0x213F => {
                let c = self.counter_latch;
                self.counter_latch = 0;
                self.ophct_latch = false;
                (u8::from(self.interlace_field) << 7) | (c << 6)
            }
            _ => {
                todo!("Unknown read PPU register {:04X}", addr);
                open_bus
            }
        }
    }
    pub fn write_byte(&mut self, addr: usize, value: u8) {
        macro_rules! window_settings {
            ($off: expr) => {{
                (0..2).for_each(|i| {
                    (0..2).for_each(|j| {
                        self.backgrounds[$off + i].window_invert[j] = bit(value, 4 * i + 2 * j);
                        self.backgrounds[$off + i].window_enabled[j] = bit(value, 4 * i + 2 * j + 1)
                    })
                })
            }};
        }
        match addr {
            0x2100 => {
                self.forced_blanking = bit(value, 7);
                self.brightness = value & 0x0F;
            }
            0x2101 => {
                self.oam_name_addr = (value as usize & 0x07) << 13;
                self.oam_name_select = ((value as usize & 0x18) + 0x08) << (12 - 3);
                let size_select = (value & 0xE0) >> 5;
                self.oam_sizes = [
                    match size_select {
                        (0..=2) => (8, 8),
                        (3..=4) => (16, 16),
                        5 => (32, 32),
                        (6..=7) => (16, 32),
                        _ => unreachable!("Should be impossible. Size select is {}", size_select),
                    },
                    match size_select {
                        0 => (16, 16),
                        1 | 3 | 7 => (32, 32),
                        2 | 4 | 5 => (64, 64),
                        6 => (32, 64),
                        _ => unreachable!("Should be impossible. Size select is {}", size_select),
                    },
                ];
            }
            0x2102 => {
                self.oam_addr = (self.oam_addr & 0x200) | (2 * value as usize);
                self.last_written_oam_addr = self.oam_addr;
                self.oam_priority_rotation = self.oam_addr & 0xFE;
            }
            0x2103 => {
                self.oam_addr = (self.oam_addr & 0x1FF) | (0x200 * (value as usize & 0x01));
                self.last_written_oam_addr = self.oam_addr;
            }
            0x2104 => {
                if self.oam_addr % 2 == 0 {
                    self.oam_latch = value;
                } else {
                    if self.oam_addr < 0x200 {
                        // Writes only on the second write (oam_addr is odd)
                        self.write_oam_byte(self.oam_addr.wrapping_sub(1) % 0x200, self.oam_latch);
                        self.write_oam_byte(self.oam_addr % 0x200, value);
                    }
                }
                if self.oam_addr >= 0x200 {
                    // Writes immediately
                    self.write_oam_byte(self.oam_addr, value);
                }
                self.inc_oam_addr();
            }
            0x2105 => {
                // Copy background sizes
                (0..4).for_each(|i| {
                    self.backgrounds[i].tile_size = if bit(value, i + 4) { 16 } else { 8 };
                });
                self.bg3_prio = (value & 0x08) != 0;
                self.bg_mode = (value & 0x07) as u32;
            }
            0x2106 => {
                (0..4).for_each(|i| {
                    self.backgrounds[i].mosaic = bit(value, i);
                });
                self.mosaic_size = (value & 0xF0) as usize / 0x10 + 1;
            }
            0x2107..=0x210A => {
                let b = &mut self.backgrounds[addr - 0x2107];
                b.num_horz_tilemaps = if !bit(value, 0) { 1 } else { 2 };
                b.num_vert_tilemaps = if !bit(value, 1) { 1 } else { 2 };
                b.tilemap_addr = ((value & 0xFC) as usize) << 8;
            }
            0x210B => {
                self.backgrounds[0].chr_addr = (value as usize & 0x0F) << 12;
                self.backgrounds[1].chr_addr = (value as usize & 0xF0) << (12 - 4);
            }
            0x210C => {
                self.backgrounds[2].chr_addr = (value as usize & 0x0F) << 12;
                self.backgrounds[3].chr_addr = (value as usize & 0xF0) << (12 - 4);
            }
            0x210D..=0x2114 => {
                // Update mode 7 offsets
                let v = if value & 0x10 == 0 {
                    ((value as u16 * 0x100) + self.m7_latch as u16) as i16 & 0x1FFF
                } else {
                    (0xE000 | ((value as u16 * 0x100) + self.m7_latch as u16) as u16 & 0x1FFF)
                        as i16
                };
                if addr == 0x210D {
                    self.m7_h_off = v;
                    self.m7_latch = value;
                } else if addr == 0x210E {
                    self.m7_v_off = v;
                    self.m7_latch = value;
                }
                let n = (addr - 0x210D) / 2;
                if addr % 2 == 1 {
                    // Horizontal offset
                    let b = &mut self.backgrounds[n];
                    b.h_off =
                        ((value as u32 * 0x100) | (self.bg_v_off & !0x07) | (self.bg_h_off & 0x07))
                            & 0x03FF;
                    self.bg_h_off = value as u32;
                    self.bg_v_off = value as u32;
                } else {
                    // Vertical offset
                    let b = &mut self.backgrounds[n];
                    b.v_off = ((value as u32 * 0x100) | self.bg_v_off) & 0x03FF;
                    self.bg_v_off = value as u32;
                }
            }
            0x2115 => {
                self.vram_increment_amount = match value & 0x03 {
                    0 => 1,
                    1 => 32,
                    2 | 3 => 128,
                    _ => unreachable!("Invalid VRAM increment amount value: {:X}", value),
                };
                self.vram_increment_mode = match bit(value, 7) {
                    false => VramIncMode::LowReadWrite,
                    true => VramIncMode::HighReadWrite,
                };
                self.vram_remap = (value >> 2) as u32 & 0x03;
                if self.vram_remap != 0 {
                    debug!(
                        "VRAM REMAP {:04X} {:02X}",
                        self.vram_remap, self.vram_increment_amount
                    );
                }
            }
            0x2116 => {
                self.vram_addr = (self.vram_addr & 0x7F00) | (value as usize);
                self.refresh_vram_latch();
            }
            0x2117 => {
                self.vram_addr = (self.vram_addr & 0x00FF) | (value as usize * 0x100) & 0x7FFF;
                self.refresh_vram_latch();
            }
            0x2118 => {
                let remapped_addr = self.remapped_vram_addr();
                // Write the low byte
                self.write_vram(2 * remapped_addr, value);
                if self.vram_increment_mode == VramIncMode::LowReadWrite {
                    self.inc_vram_addr();
                }
            }
            0x2119 => {
                let remapped_addr = self.remapped_vram_addr();
                // Write the high byte
                self.write_vram(2 * remapped_addr + 1, value);
                if self.vram_increment_mode == VramIncMode::HighReadWrite {
                    self.inc_vram_addr();
                }
            }
            0x211A => {
                self.m7_repeat = value & 0x80 == 0;
                self.m7_fill = match value & 0x40 {
                    0x40 => Mode7Fill::Character,
                    0 => Mode7Fill::Transparent,
                    _ => unreachable!(),
                };
                self.m7_flip_h = bit(value, 0);
                self.m7_flip_v = bit(value, 1);
            }
            0x211B..=0x2120 => {
                let v = ((value as u16) << 8) | self.multi_latch as u16;
                self.multi_latch = value;
                match addr & 0xFF {
                    0x1B => {
                        self.matrix.a = v;
                        self.multi_value = v as i16;
                    }
                    0x1C => {
                        self.matrix.b = v;
                        self.multi_factor = value as i8;
                    }
                    0x1D => self.matrix.c = v,
                    0x1E => self.matrix.d = v,
                    0x1F => {
                        // Keep it as a 13 bit signed number
                        if v & 0x1000 != 0 {
                            self.matrix.center_x = (0xE000 | (v & 0x1FFF)) as i16;
                        } else {
                            self.matrix.center_x = (v & 0x1FFF) as i16;
                        }
                    }
                    0x20 => {
                        // Keep it as a 13 bit signed number
                        if v & 0x1000 != 0 {
                            self.matrix.center_y = (0xE000 | (v & 0x1FFF)) as i16;
                        } else {
                            self.matrix.center_y = (v & 0x1FFF) as i16;
                        }
                    }
                    _ => unreachable!(),
                }
                self.refresh_multi_res();
            }
            0x2121 => {
                self.cgram_addr = value as usize;
                self.cgram_byte = false;
            }
            0x2122 => {
                if self.cgram_byte {
                    self.cgram[self.cgram_addr] = (value as u16 * 0x100) + self.cgram_latch as u16;
                    self.inc_cgram_addr();
                } else {
                    self.cgram_latch = value;
                }
                self.cgram_byte = !self.cgram_byte;
            }
            0x2123 => window_settings!(0),
            0x2124 => window_settings!(2),
            0x2125 => {
                (0..2).for_each(|i| {
                    self.windows[i].invert_sprite = bit(value, 2 * i);
                    self.windows[i].enabled_sprite = bit(value, 2 * i + 1);
                });
                (0..2).for_each(|i| {
                    self.windows[i].invert_color = bit(value, 4 + 2 * i);
                    self.windows[i].enabled_color = bit(value, 4 + 2 * i + 1);
                });
            }
            0x2126 => self.windows[0].left = value as usize,
            0x2127 => self.windows[0].right = value as usize,
            0x2128 => self.windows[1].left = value as usize,
            0x2129 => self.windows[1].right = value as usize,
            0x212A => {
                self.backgrounds.iter_mut().enumerate().for_each(|(i, b)| {
                    b.window_mask_logic = WindowMaskLogic::from(value >> (2 * i))
                })
            }
            0x212B => {
                self.color_window_logic = WindowMaskLogic::from(value >> 2);
                self.sprite_window_logic = WindowMaskLogic::from(value);
            }
            0x212C => {
                (0..4).for_each(|i| {
                    self.backgrounds[i].main_screen_enable = bit(value, i);
                });
                self.obj_main_enable = bit(value, 4);
            }
            0x212D => {
                (0..4).for_each(|i| {
                    self.backgrounds[i].sub_screen_enable = bit(value, i);
                });
                self.obj_subscreen_enable = bit(value, 4);
            }
            // TODO: OAM sprite window enabled/disabled for main screen/subscreen
            0x212E => {
                self.backgrounds
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| b.windows_enabled_main = bit(value, i));
                self.windows_enabled_obj_main = bit(value, 4);
            }
            0x212F => {
                self.backgrounds
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| b.windows_enabled_sub = bit(value, i));
                self.windows_enabled_obj_sub = bit(value, 4);
            }
            0x2130 => {
                self.direct_color = bit(value, 0);
                self.color_math_src = if bit(value, 1) {
                    ColorMathSource::Subscreen
                } else {
                    ColorMathSource::Fixed
                };
                self.color_window_sub_region = WindowRegion::from(value >> 4);
                self.color_window_main_region = WindowRegion::from(value >> 6);
            }
            0x2131 => {
                self.backgrounds
                    .iter_mut()
                    .enumerate()
                    .for_each(|(i, b)| b.color_math_enable = bit(value, i));
                self.color_math_enable_obj = bit(value, 4);
                self.color_math_enable_backdrop = bit(value, 5);
                self.color_blend_mode = ColorBlendMode::from(value >> 6);
            }
            0x2132 => {
                let v = value & 0x1F;
                (0..3).for_each(|i| {
                    if bit(value, 5 + i) {
                        self.fixed_color[i] = v as u16;
                    }
                });
            }
            // Todo
            0x2133 => {
                self.overscan = bit(value, 2);
                warn!("Write to PPU SETINI {:02X}", value);
            }
            _ => warn!("Unknown PPU register: {:04X} {:02X}", addr, value),
        }
    }
    /// Refresh the multiplication result value
    fn refresh_multi_res(&mut self) {
        self.multi_res =
            (self.multi_value as i32 * self.multi_factor as i32).clamp(-8_388_608, 8_388_607);
    }
    /// Writes a byte of VRAM given a byte address
    fn write_vram(&mut self, addr: usize, value: u8) {
        if self.can_write_vram() {
            self.vram[addr] = value;
            // Update cache
            let cache_addr = (addr / 2) * 2;
            let low = self.vram[cache_addr % self.vram.len()];
            let high = self.vram[(cache_addr + 1) % self.vram.len()];
            self.vram_cache_2bpp[addr / 2] = core::array::from_fn(|i| {
                ((low >> (7 - i)) & 0x01) + 2 * ((high >> (7 - i)) & 0x01)
            });
        }
    }
    pub fn reset_vram_cache(&mut self) {
        self.vram.chunks(2).enumerate().for_each(|(i, v)| {
            let (low, high) = (v[0], v[1]);
            self.vram_cache_2bpp[i] = core::array::from_fn(|j| {
                ((low >> (7 - j)) & 0x01) + 2 * ((high >> (7 - j)) & 0x01)
            });
        })
    }
    /// Returns the 2bpp slice in VRAM at the given index.
    /// Basically, interprets all of VRAM as 8x8 2 bit per pixel tiles, and then returns the slice
    /// with the index given.
    /// Every element in the array returned is guaranteed to be in [0, 3].
    /// Used for debugging features in order to use an internal 2BPP cache in the emulator for
    /// efficiency.
    pub fn get_2bpp_slice(&self, slice_index: usize) -> [u8; 8] {
        self.vram_cache_2bpp[slice_index % self.vram_cache_2bpp.len()]
    }
    fn inc_oam_addr(&mut self) {
        self.oam_addr = (self.oam_addr + 1) % 0x220;
    }
    fn inc_cgram_addr(&mut self) {
        self.cgram_addr = (self.cgram_addr + 1) % self.cgram.len();
    }
    fn inc_vram_addr(&mut self) {
        self.vram_addr = (self.vram_addr + self.vram_increment_amount) % 0x8000;
    }
    fn refresh_vram_latch(&mut self) {
        let vram_addr = self.remapped_vram_addr();
        self.vram_latch_low = self.read_vram_byte(2 * vram_addr);
        self.vram_latch_high = self.read_vram_byte(2 * vram_addr + 1);
    }
    fn read_vram_byte(&self, byte_addr: usize) -> u8 {
        self.vram[byte_addr % self.vram.len()]
    }
    pub fn remapped_vram_addr(&self) -> usize {
        let addr = match self.vram_remap {
            0 => self.vram_addr,
            1 => {
                (self.vram_addr & 0xFF00)
                    + ((self.vram_addr >> 5) & 0x07)
                    + ((self.vram_addr << 3) & 0xF8)
            }
            2 => {
                (self.vram_addr & 0xFE00)
                    + ((self.vram_addr >> 6) & 0x07)
                    + ((self.vram_addr << 3) & 0x01F8)
            }
            3 => {
                (self.vram_addr & 0xFC00)
                    + ((self.vram_addr >> 7) & 0x07)
                    + ((self.vram_addr << 3) & 0x03F8)
            }
            _ => unreachable!("Invalid VRAM REMAP value: {:X}", self.vram_remap),
        };
        addr & 0x7FFF
    }
    fn read_oam_byte(&mut self, addr: usize) -> u8 {
        if addr < 0x200 {
            let spr = self.oam_sprites[addr / 4];
            match self.oam_addr % 4 {
                0 => spr.x as u8,
                1 => spr.y as u8,
                2 => spr.tile_index as u8,
                3 => {
                    u8::from(spr.flip_y) * 0x80
                        | u8::from(spr.flip_x) * 0x40
                        | (spr.priority as u8 * 0x10)
                        | (spr.palette_index as u8 * 0x02)
                        | spr.name_select as u8
                }
                _ => unreachable!(),
            }
        } else {
            let index = (addr - 0x200) * 4;
            (0..4)
                .map(|i| {
                    let spr = self.oam_sprites[index + i];
                    (spr.size_select as u8 * 0x02 + u8::from(spr.msb_x)) << (2 * i)
                })
                .sum()
        }
    }
    /// Write a single byte to OAM
    fn write_oam_byte(&mut self, addr: usize, value: u8) {
        let addr = addr % (0x220);
        if addr < 0x200 {
            let sprite_index = (addr / 4) % self.oam_sprites.len();
            let sprite = &mut self.oam_sprites[sprite_index];
            match addr % 4 {
                0 => sprite.x = value as usize,
                1 => sprite.y = value as usize,
                2 => sprite.tile_index = value as usize,
                3 => {
                    sprite.flip_y = (value & 0x80) != 0;
                    sprite.flip_x = (value & 0x40) != 0;
                    sprite.priority = ((value & 0x30) >> 4) as usize;
                    sprite.palette_index = (value >> 1) as usize & 0x07;
                    sprite.name_select = value as usize & 0x01;
                }
                _ => unreachable!(),
            }
        } else {
            let index = (addr - 0x200) * 4;
            (0..4).for_each(|i| {
                let d = value >> (2 * i);
                let s = &mut self.oam_sprites[index + i];
                s.msb_x = d & 0x01 != 0;
                s.size_select = if d & 0x02 == 0 { 0 } else { 1 };
            })
        }
    }
    fn get_2bpp_slice_at(&self, addr: usize) -> [u8; 8] {
        self.vram_cache_2bpp[(addr / 2) % self.vram_cache_2bpp.len()]
    }
    fn get_m7_background_slice(&self, x: f32, y: f32) -> Option<BackgroundPixel> {
        let pixel = if x >= 0.0 && x < 1024.0 && y >= 0.0 && y < 1024.0 {
            Some((x, y))
        } else if self.m7_repeat {
            Some((x.rem_euclid(1024.0), y.rem_euclid(1024.0)))
        } else {
            match self.m7_fill {
                Mode7Fill::Character => Some((x.rem_euclid(8.0), y.rem_euclid(8.0))),
                Mode7Fill::Transparent => None,
            }
        };
        // At this point (x,y) should both be positive values between 0-1024
        return match pixel {
            None => None,
            Some((x, y)) => {
                let (x, y) = (x.floor() as usize, y.floor() as usize);
                // Get the index of the tile we need to draw
                let tilemap_index = (x / 8) + 128 * (y / 8);
                // Tilemap bytes are only in the low bytes
                let tile_index = self.vram[2 * tilemap_index];
                // Get the index of the tile data
                // 8bpp (1 byte per pixel) * 8x8 tiles * tile_index
                let tile_addr = 8 * 8 * tile_index as usize;
                // Tile data is in the high byte
                let pixel_index = (x % 8) + 8 * (y % 8);
                let palette_byte = self.vram[2 * (tile_addr + pixel_index) + 1];
                if self.direct_color {
                    // Mode 7 has no attr byte
                    Some(BackgroundPixel::new(
                        from_direct_color(palette_byte, 0),
                        false,
                    ))
                } else if palette_byte == 0 {
                    None
                } else {
                    Some(BackgroundPixel::new(
                        self.cgram[palette_byte as usize & 0x7F],
                        false,
                    ))
                }
            }
        };
    }
    /// Get a slice of 8 background pixels that contains the given coordinates.
    /// Also return the X offset that the given coordinate is at in the slice.
    /// i.e. if x=13 y=0, then return the second slice in the background with offset 5
    fn get_background_slice(
        &self,
        bg_index: usize,
        (x, y): (usize, usize),
        bpp: usize,
    ) -> ([Option<BackgroundPixel>; 8], usize) {
        let b = &self.backgrounds[bg_index];
        // Get the tilemaps to render, relative to the current tilemap address
        // So thi is basically an offset to add to the tilemap address
        // [top left, top right, bot left, bot right]
        let mirrored_tile_addrs = if b.num_horz_tilemaps == 2 {
            if b.num_vert_tilemaps == 2 {
                [0, 1, 2, 3]
            } else {
                [0, 1, 0, 1]
            }
        } else {
            if b.num_vert_tilemaps == 2 {
                [0, 0, 1, 1]
            } else {
                [0, 0, 0, 0]
            }
        };
        let tile_size = (
            // Tile width can be overridden in BG mode 5 and 6 (8x8 is replaced by 8x16)
            if self.bg_mode == 5 || self.bg_mode == 6 {
                16
            } else {
                b.tile_size
            },
            b.tile_size,
        );
        // Get the tilemap address and X/Y coord of the pixel in the tilemap
        let (tilemap_addr, x, y) = {
            let x = (x + b.h_off as usize) % 512;
            let y = (y + b.v_off as usize) % 512;
            const WORDS_PER_TILEMAP: usize = 32 * 32;
            // Max width/height depends on the tile size
            let max_width = 0x20 * tile_size.0 as usize;
            let max_height = 0x20 * tile_size.1 as usize;
            if x >= max_width {
                if y >= max_height {
                    (
                        b.tilemap_addr + mirrored_tile_addrs[3] * WORDS_PER_TILEMAP,
                        x % max_width,
                        y % max_height,
                    )
                } else {
                    (
                        b.tilemap_addr + mirrored_tile_addrs[1] * WORDS_PER_TILEMAP,
                        x % max_width,
                        y,
                    )
                }
            } else if y >= max_height {
                (
                    b.tilemap_addr + mirrored_tile_addrs[2] * WORDS_PER_TILEMAP,
                    x,
                    y % max_height,
                )
            } else {
                (b.tilemap_addr, x, y)
            }
        };
        // Calculate what tile we are drawing
        let tile_x = x / tile_size.0 as usize;
        let tile_y = y / tile_size.1 as usize;
        // 2 bytes/tile, 32 tiles/row
        // Note that there's always 2 bytes per tile of the TILEMAP, regardless of how many bpp the tile will use
        let addr = 2 * (32 * tile_y + tile_x);
        // Load the tile index
        let tile_addr = 2 * tilemap_addr + addr;
        let tile_low = self.vram[tile_addr % self.vram.len()];
        let tile_high = self.vram[(tile_addr + 1) % self.vram.len()];
        let base_tile_index = tile_low as usize + 0x100 * (tile_high as usize & 0x03);
        // Load the tile details
        let palette_index = (tile_high as usize & 0x1C) >> 2;
        let priority = tile_high & 0x20 != 0;
        let flip_x = tile_high & 0x40 != 0;
        let flip_y = tile_high & 0x80 != 0;
        // Calculate the final tile index
        // Check if we are not in the top left corner (need to add an offset)
        // XOR with the flip values since they switch which corner we need to fetch
        let x_off = if tile_size.0 == 16 {
            if (x % 16 < 8) ^ flip_x { 0 } else { 1 }
        } else {
            0
        };
        let y_off = if tile_size.1 == 16 {
            if (y % 16 < 8) ^ flip_y { 0 } else { 1 }
        } else {
            0
        };
        let tile_index = base_tile_index + x_off + 16 * y_off;
        // Get the fine Y offset (i.e. the slice index)
        let fine_y = if flip_y { 7 - y % 8 } else { y % 8 };
        let slice_addr = (2 * b.chr_addr + 2 * fine_y as usize + (bpp * 8 * tile_index as usize))
            % self.vram.len();
        // Get all the slices
        // This is just a slightly more optimized way to collect them without any heap allocation
        const MAX_BPP: usize = 8;
        let mut slices = [[0; 8]; MAX_BPP / 2];
        (0..(bpp as usize / 2))
            .for_each(|i| slices[i] = self.get_2bpp_slice_at(slice_addr + 16 * i));

        // palette_index is at most 7, so the highest index is (16 * 7 + 16 - 1) = 127
        let palette = match bpp {
            2 => {
                let i = if self.bg_mode == 0 { bg_index } else { 0 };
                &self.cgram[(4 * 8 * i + 4 * palette_index)..(4 * 8 * i + 4 * palette_index + 4)]
            }
            4 => &self.cgram[(16 * palette_index)..(16 * palette_index + 16)],
            8 => &self.cgram,
            _ => panic!("Unsupported bpp: {}", bpp),
        };
        let slice_values: [Option<BackgroundPixel>; 8] = core::array::from_fn(|i| {
            let v = (0..4)
                .map(|j| {
                    let s = slices[j];
                    // Shifted left by 2 since each slice will have 2 bits per pixel
                    (s[if flip_x { 7 - i } else { i }] as usize) << (2 * j)
                })
                .sum::<usize>();
            if v == 0 {
                None
            } else {
                Some(BackgroundPixel::new(
                    if self.direct_color && bpp == 8 {
                        from_direct_color(v as u8, palette_index as u8)
                    } else {
                        palette[v]
                    },
                    priority,
                ))
            }
        });
        // We "skip" the first (x % 8) pixels
        // Since each byte contains data for 8 consecutive pixels
        // if the screen is scrolled over horizontally by less than 8 pixels
        // (or any amount that isn't a multiple of 8), we need to load the
        // byte and then only use some of the data it in
        // So we skip the first (x % 8) pixels by starting with that offset
        (slice_values, (x % 8))
    }
    fn extend_background_byte_buffer(&mut self, index: usize, (x, y): (usize, usize), bpp: usize) {
        // Get the data to extend the buffer with
        let (slices, offset) = self.get_background_slice(index, (x, y), bpp);
        // Extend the buffer
        let b = &mut self.backgrounds[index];
        b.pixel_buffer
            .extend(slices[offset..slices.len()].iter().copied());
    }
    fn reset_oam_buffer(&mut self, y: usize) {
        // Reset old data
        let mut oam_buffer = [None; 0x100];
        // Add sprites
        // TODO: Maybe find a way to avoid cloning [None; 0x100] every scanline
        self.oam_sprites
            .iter()
            .chain(self.oam_sprites.iter())
            // Shifted right by 1 because it is referencing the word address, and each sprite (4
            // bytes) is made up of 2 words (2 16bit values)
            .skip(self.oam_priority_rotation >> 1)
            .skip(0)
            .take(128)
            .for_each(|s| {
                let size = self.oam_sizes[s.size_select];
                if (s.y <= y && s.y + size.1 > y)
                    || (s.y + size.1 >= 256 && y < (s.y + size.1 - 256))
                {
                    let y_diff = if s.y > y { 256 + y - s.y } else { y - s.y };
                    let (fine_y, tile_y) = if s.flip_y {
                        (7 - y_diff % 8, (size.1 - 1 - y_diff) / 8)
                    } else {
                        (y_diff % 8, y_diff / 8)
                    };
                    let slice_addr = self.sprite_tile_slice_addr(s, tile_y);
                    let width = size.0;
                    // Todo: Optimize this so that we don't fetch all the tiles all the time
                    let tile_lows: [[u8; 8]; 8] = core::array::from_fn(|i| {
                        if i < width / 8 {
                            self.get_2bpp_slice_at(slice_addr + 32 * i + 2 * fine_y)
                        } else {
                            [0; 8]
                        }
                    });
                    let tile_highs: [[u8; 8]; 8] = core::array::from_fn(|i| {
                        if i < width / 8 {
                            self.get_2bpp_slice_at(slice_addr + 32 * i + 2 * fine_y + 16)
                        } else {
                            [0; 8]
                        }
                    });
                    let palette_index = s.palette_addr();
                    let palette = &self.cgram[palette_index..(palette_index + 0x10)];
                    (0..width).for_each(|i| {
                        // Check if the pixel at (sprite x + i) is on the screen
                        let sx = if s.msb_x {
                            s.x as i32 - 0x100
                        } else {
                            s.x as i32
                        } + i as i32;
                        if sx < 0x100 && sx > 0x00 {
                            // Get slice to draw
                            let (tile_low, tile_high, x) = if s.flip_x {
                                (
                                    tile_lows[(size.0 - 1 - i) / 8],
                                    tile_highs[(size.0 - 1 - i) / 8],
                                    7 - i % 8,
                                )
                            } else {
                                (tile_lows[i / 8], tile_highs[i / 8], i % 8)
                            };
                            let p = tile_low[x] as usize + 4 * tile_high[x] as usize;
                            // Add this sprite's data to the scanline
                            let allow_color_math = s.palette_index > 3;
                            oam_buffer[sx as usize] = oam_buffer[sx as usize].or(if p == 0 {
                                None
                            } else {
                                Some(PixelData::new(
                                    palette[p],
                                    s.priority as u32,
                                    allow_color_math,
                                    PixelSource::Oam,
                                ))
                            });
                        }
                    })
                }
            });
        self.oam_buffer = oam_buffer;
    }
    /// Calculate the dot position based on the master cycles
    pub fn dot_xy(&self) -> (usize, usize) {
        let x = (self.master_cycles / MASTER_CYCLES_PER_DOT) % DOTS_PER_SCANLINE;
        let y = (self.master_cycles / MASTER_CYCLES_PER_DOT) / DOTS_PER_SCANLINE;
        (x, y)
    }
    /// Get the pixel for a given background at an (x, y) coordinate.
    /// Extends the buffer if it's empty and then returns the next pixel from the buffer,
    /// so if the buffer is non-empty (x, y) is not used.
    fn get_background_pixel(
        &mut self,
        bg_index: usize,
        bpp: usize,
        (x, y): (usize, usize),
    ) -> Option<BackgroundPixel> {
        // Ensure buffer is not empty
        if self.backgrounds[bg_index].pixel_buffer.is_empty() {
            self.extend_background_byte_buffer(bg_index, (x, y), bpp);
        }
        let b = &mut self.backgrounds[bg_index];
        // Should be impossible to there to be no pixels right now
        if b.main_screen_enable || b.sub_screen_enable {
            // Get next pixel in the buffer
            let v = b.pixel_buffer.pop_front().unwrap();
            // Use/update mosaic latch if enabled
            if b.mosaic {
                let p = &mut b.mosaic_values[x / self.mosaic_size];
                if self.mosaic_v_latch == 0 && x % self.mosaic_size == 0 {
                    *p = v;
                }
                *p
            } else {
                v
            }
        } else {
            None
        }
    }
    pub fn advance_master_clock(&mut self, clock: u32) {
        (0..clock).for_each(|_| {
            self.master_cycles = (self.master_cycles + 1)
                % (MASTER_CYCLES_PER_DOT * (DOTS_PER_SCANLINE * SCANLINES));
            if self.master_cycles % MASTER_CYCLES_PER_DOT == 0 {
                let (x, y) = self.dot_xy();
                // Clear VBlank flag
                if y == 0 && x == 0 {
                    self.vblank = false;
                    self.interlace_field = !self.interlace_field;
                    self.total_frames += 1;
                }
                // Trigger VBlank
                if y == self.vblank_scanline() && x == 0 {
                    self.vblank = true;
                    self.oam_addr = self.last_written_oam_addr;
                }
                if x == 0 {
                    // Clear out data from previous line
                    self.backgrounds
                        .iter_mut()
                        .for_each(|b| b.pixel_buffer.clear());
                    // Compute all data for sprites on this line
                    // Todo: figure out the exact timing of this
                    if y > 0 {
                        self.reset_oam_buffer(y - 1);
                    }
                    // Update mosaic latch
                    self.mosaic_v_latch = (self.mosaic_v_latch + 1) % self.mosaic_size;
                }

                let (h, v) = (self.h_timer as usize == x, self.v_timer as usize == y);
                self.trigger_irq = self.trigger_irq
                    || match self.timer_mode {
                        TimerMode::Disabled => false,
                        TimerMode::Horizontal => h,
                        TimerMode::Vertical => v && x == 0,
                        TimerMode::HorizontalVertical => h && v,
                    };

                // Check if we are in the rendering area
                // Note that the rendering starts at x = 22
                if x >= 22 && x < (SCREEN_RESOLUTION[0] / 2) + 22 && y < (SCREEN_RESOLUTION[1] / 2)
                {
                    let x = x - 22;

                    let window_vals: [bool; 2] = core::array::from_fn(|i| {
                        self.windows[i].left <= x && x <= self.windows[i].right
                    });
                    let color_vals: [bool; 2] =
                        core::array::from_fn(|i| window_vals[i] ^ self.windows[i].invert_color);
                    let color_window_value = if self.windows[0].enabled_color {
                        if self.windows[1].enabled_color {
                            self.color_window_logic
                                .compute(color_vals[0], color_vals[1])
                        } else {
                            color_vals[0]
                        }
                    } else if self.windows[1].enabled_color {
                        color_vals[1]
                    } else {
                        false
                    };
                    let bg_pixels = {
                        if self.bg_mode == 7 {
                            let [x, y] = self.matrix.multiply([
                                x as f32 + self.m7_h_off as f32,
                                y as f32 + self.m7_v_off as f32,
                            ]);
                            [[
                                self.get_m7_background_slice(x, y),
                                self.get_m7_background_slice(x + 0.5, y),
                            ]; 4]
                        } else {
                            // Structured (background_number, bpp)
                            let backgrounds: &[(usize, usize)] = match self.bg_mode {
                                0 => &[(0, 2), (1, 2), (2, 2), (3, 2)],
                                1 => &[(0, 4), (1, 4), (2, 2)],
                                // TBA: OPT
                                2 => &[(0, 4), (1, 4)],
                                3 => &[(0, 8), (1, 4)],
                                4 => &[(0, 8), (1, 2)],
                                5 => &[(0, 4), (1, 2)],
                                7 => unreachable!("Mode 7 should be custom handled"),
                                _ => todo!("Background mode {} not implemented", self.bg_mode),
                            };
                            core::array::from_fn(|i| {
                                if i < backgrounds.len() {
                                    let bpp = backgrounds[i].1;
                                    if self.bg_mode == 5 || self.bg_mode == 6 {
                                        [
                                            self.get_background_pixel(i, bpp, (2 * x, y)),
                                            self.get_background_pixel(i, bpp, (2 * x + 1, y)),
                                        ]
                                    } else {
                                        [self.get_background_pixel(i, bpp, (x, y)); 2]
                                    }
                                } else {
                                    [None; 2]
                                }
                            })
                        }
                    };
                    // Set 2 pixels
                    // In modes 5 and 6, these will be the two next pixels in the buffers.
                    // If interlacing is on, these will be the two next pixels from the main or subscreen (TODO)
                    // Otherwise the pixels should be the same
                    for x_off in 0..2 {
                        // Get the pixel from a background layer with a given priority, or None if the background is transparent
                        macro_rules! bg_value {
                            ($index: expr, $priority: expr) => {{
                                bg_pixels[$index][x_off]
                                    .filter(|bg_pixel| bg_pixel.priority == $priority)
                                    .map(|bg_pixel| bg_pixel.color)
                            }};
                        }
                        // Get a bool returning true if a background is on a given layer (i.e. main or sub screen)
                        macro_rules! bg_on_layer {
                            ($index: expr, $enabled: ident, $window_enabled: ident) => {{
                                let b = &self.backgrounds[$index];
                                if !b.$enabled {
                                    false
                                } else {
                                    let wv: [bool; 2] = core::array::from_fn(|i| {
                                        window_vals[i] ^ b.window_invert[i]
                                    });
                                    let v = if b.$window_enabled {
                                        if b.window_enabled[0] {
                                            if b.window_enabled[1] {
                                                b.window_mask_logic.compute(wv[0], wv[1])
                                            } else {
                                                wv[0]
                                            }
                                        } else if b.window_enabled[1] {
                                            wv[1]
                                        } else {
                                            false
                                        }
                                    } else {
                                        false
                                    };
                                    // If window returns false, should return true
                                    !v
                                }
                            }};
                        }
                        // Get a tuple of the background's value and whether that pixel is on the main or sub screen
                        macro_rules! bg {
                            ($index: expr, $priority: expr) => {
                                (
                                    bg_value!($index, $priority),
                                    bg_on_layer!($index, main_screen_enable, windows_enabled_main),
                                    bg_on_layer!($index, sub_screen_enable, windows_enabled_sub),
                                    self.backgrounds[$index].color_math_enable,
                                )
                            };
                        }
                        // Calculate sprite window values
                        let sprite_windows: [bool; 2] = core::array::from_fn(|i| {
                            self.windows[i].invert_sprite ^ window_vals[i]
                        });
                        // Calculate the actual resulting sprite window vaue
                        let sw = if self.windows[0].enabled_sprite {
                            if self.windows[1].enabled_sprite {
                                self.sprite_window_logic
                                    .compute(sprite_windows[0], sprite_windows[1])
                            } else {
                                sprite_windows[0]
                            }
                        } else if self.windows[1].enabled_sprite {
                            sprite_windows[1]
                        } else {
                            false
                        };
                        // Get the pixel from a sprite layer with a given priority, or None
                        macro_rules! spr {
                            ($prio: expr) => {
                                (
                                    self.oam_buffer[x]
                                        .filter(|data| data.priority == $prio)
                                        .map(|data| data.color),
                                    self.obj_main_enable && !(sw && self.windows_enabled_obj_main),
                                    self.obj_subscreen_enable
                                        && !(sw && self.windows_enabled_obj_sub),
                                    self.color_math_enable_obj
                                        && self.oam_buffer[x]
                                            .is_none_or(|data| data.allow_color_math),
                                )
                            };
                        }
                        // Format (pixel value, draw on main screen, draw on subscreen, apply color math)
                        const EMPTY: (Option<u16>, bool, bool, bool) = (None, false, false, false);
                        // The pixels at the given dot, in order from front to back
                        // Can get the first non-None pixel to draw and discard the rest (since they will be behind)
                        let in_order_pixels: &[(Option<u16>, bool, bool, bool)] = match self.bg_mode
                        {
                            0 => &[
                                spr!(3),
                                bg!(0, true),
                                bg!(1, true),
                                spr!(2),
                                bg!(0, false),
                                bg!(1, false),
                                spr!(1),
                                bg!(2, true),
                                bg!(3, true),
                                spr!(0),
                                bg!(2, false),
                                bg!(3, false),
                            ],
                            1 => &[
                                if self.bg3_prio { bg!(2, true) } else { EMPTY },
                                spr!(3),
                                bg!(0, true),
                                bg!(1, true),
                                spr!(2),
                                bg!(0, false),
                                bg!(1, false),
                                spr!(1),
                                if self.bg3_prio { EMPTY } else { bg!(2, true) },
                                spr!(0),
                                bg!(2, false),
                            ],
                            2 | 3 | 4 | 5 => &[
                                spr!(3),
                                bg!(0, true),
                                spr!(2),
                                bg!(1, true),
                                spr!(1),
                                bg!(0, false),
                                spr!(0),
                                bg!(1, false),
                            ],
                            7 => &[
                                spr!(3),
                                spr!(2),
                                bg!(1, true),
                                spr!(1),
                                // BG 0 is draw regardless of prio
                                bg!(0, true),
                                bg!(0, false),
                                spr!(0),
                                bg!(2, false),
                            ],
                            _ => todo!("Background mode {} not implemented", self.bg_mode),
                        };
                        /// This macro gets a pixel if the given field is true
                        /// Used to avoid duplicate logic for getting the main screen and sub screen pixels
                        macro_rules! get_pixel {
                            ($field: tt) => {{
                                in_order_pixels
                                    .iter()
                                    // TODO: can probably combine these two lines
                                    .find(|bg_pixel| bg_pixel.0.is_some() && bg_pixel.$field)
                                    .map_or(None, |b| Some((b.0.unwrap(), b.3)))
                            }};
                        }
                        // Evaluate main and subscreen value
                        let subscreen_val = get_pixel!(2);
                        let mainscreen_val = get_pixel!(1);
                        // Can be none if the color window makes the sub screen transparent
                        let color_math_source =
                            if self.color_window_sub_region.compute(color_window_value) {
                                None
                            } else {
                                match self.color_math_src {
                                    ColorMathSource::Subscreen => {
                                        // Backdrop for the subscreen is the fixed color
                                        subscreen_val
                                            .map_or(Some(self.fixed_color_value()), |ss| Some(ss.0))
                                    }
                                    ColorMathSource::Fixed => Some(self.fixed_color_value()),
                                }
                            };
                        // Whether the window is masking the main layer
                        let hide_main = self.color_window_main_region.compute(color_window_value);
                        // Color math goes here
                        let p = if hide_main {
                            0
                        } else {
                            mainscreen_val
                                .map(|b| {
                                    if b.1 {
                                        match color_math_source {
                                            Some(c) => self.color_blend_mode.compute(b.0, c),
                                            None => b.0,
                                        }
                                    } else {
                                        b.0
                                    }
                                })
                                .unwrap_or(if self.color_math_enable_backdrop {
                                    match color_math_source {
                                        Some(c) => self.color_blend_mode.compute(self.cgram[0], c),
                                        None => self.cgram[0],
                                    }
                                } else {
                                    self.cgram[0]
                                })
                        };
                        // Set screen pixel
                        let pixel_value = if self.forced_blanking { 0 } else { p & 0x7FFF };
                        for y_off in 0..2 {
                            self.screen_buffer
                                [SCREEN_RESOLUTION[0] * (2 * y + y_off) + 2 * x + x_off] =
                                color_to_rgb_bytes(pixel_value, self.brightness)
                        }
                    }
                }
            }
        })
    }
    pub fn sprite_tile_slice_addr(&self, s: &Sprite, tile_y: usize) -> usize {
        let base_addr = 2 * self.oam_name_addr;
        // VRAM tile data is 16 tiles wide, so offset by 16 tiles for every tile down
        let tile_index = s.tile_index() + 16 * tile_y;
        // Sprites are always 4bpp
        const BYTES_PER_SPRITE: usize = 4 * 8;
        if tile_index < 0x100 {
            base_addr + BYTES_PER_SPRITE * tile_index
        } else {
            base_addr + 2 * self.oam_name_select + BYTES_PER_SPRITE * (tile_index - 0x100)
        }
    }
    pub fn can_write_vram(&self) -> bool {
        self.forced_blanking || self.is_in_vblank()
    }
    /// Returns the index of the first scanline in VBlank
    fn vblank_scanline(&self) -> usize {
        if self.overscan { 241 } else { 225 }
    }
    /// Returns [`true`] if the PPU is currently in the VBlank period, and [`false`] otherwise.
    /// Note that this is independant of the VBlank flag, which is cleared on read.
    /// This method will always return [`true`] if the PPU is in the VBlank period, regardless of
    /// whether the flag is set.
    pub fn is_in_vblank(&self) -> bool {
        self.cursor_y() >= self.vblank_scanline()
    }
    /// Returns [`true`] if the PPU is currently in HBlank.
    pub fn is_in_hblank(&self) -> bool {
        self.cursor_x() >= 274
    }
    /// X coordinate of the cursor
    pub fn cursor_x(&self) -> usize {
        self.dot_xy().0
    }
    /// Y coordinate of the cursor.
    /// Equivalent to the scanline number
    pub fn cursor_y(&self) -> usize {
        self.dot_xy().1
    }
    fn fixed_color_value(&self) -> u16 {
        rgb_to_color(self.fixed_color)
    }
    /// Get the screen output as RBG pixel output.
    /// The length will change depending on whether overscan is enabled.
    pub fn screen_data_rgb(&self) -> &[[u8; 3]] {
        let [w, h] = self.screen_resolution();
        &self.screen_buffer[0..(w * h)]
    }
    /// Get the screen resolution. May be variable depending on the overscan flag.
    pub fn screen_resolution(&self) -> [usize; 2] {
        [
            SCREEN_RESOLUTION[0],
            if self.overscan {
                SCREEN_HEIGHT_OVERSCAN
            } else {
                SCREEN_HEIGHT_NORMAL
            },
        ]
    }
}
