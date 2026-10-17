use derive_new::new;
use log::*;
use serde::{Deserialize, Serialize};
use serde_big_array::Array;
use wdc65816::{HasAddressBus, Processor};

use crate::{
    Cartridge, Cpu, InputPort, Ppu,
    apu::Apu,
    dma::{AddressAdjustMode as DmaAddressAdjustMode, Channel as DmaChannel},
    math::Math,
    ppu::{DOTS_PER_SCANLINE, MASTER_CYCLES_PER_DOT},
    utils::bit,
};
use paste::paste;

/// Clock speed of the APU ceramic resonator
pub const APU_CR_CLOCK_SPEED_HZ: u64 = 24_576_000;
/// Clock speed of the SPC700 (Clocked every 24 ceramic resonator clocks)
pub const APU_PROCESSOR_CLOCK_SPEED_HZ: u64 = APU_CR_CLOCK_SPEED_HZ / 24;
pub const MASTER_CLOCK_SPEED_HZ: u64 = 21_477_000;
pub const WRAM_SIZE: usize = 0x20000;
// Contains everything except the processor(s)
#[derive(Clone, Serialize, Deserialize, new)]
pub struct ExternalArchitecture {
    #[new(value = "Box::new(Array([0; WRAM_SIZE]))")]
    pub ram: Box<Array<u8, WRAM_SIZE>>,
    #[new(value = "[0; 4]")]
    pub cpu_to_apu_reg: [u8; 4],
    #[new(value = "[0; 4]")]
    pub apu_to_cpu_reg: [u8; 4],
    pub cartridge: Cartridge,
    #[new(default)]
    pub ppu: Ppu,
    // Math module for multiplication and division
    #[new(default)]
    pub math: Math,
    /// DMA Channels
    #[new(value = "[DmaChannel::default(); 8]")]
    pub dma_channels: [DmaChannel; 8],
    #[new(value = "[InputPort::default_standard_controller(); 2]")]
    pub input_ports: [InputPort; 2],
    /// The latched input ports, i.e. the states when the input was last latched
    #[new(value = "[InputPort::default_standard_controller(); 2]")]
    pub latched_input_port: [InputPort; 2],
    /// The index of the button to read from the latched controllers
    #[new(value = "[0; 2]")]
    pub latched_indexes: [usize; 2],
    #[new(value = "0")]
    total_master_clocks: u64,
    #[new(value = "0")]
    open_bus_value: u8,
    #[new(value = "false")]
    nmi_enabled: bool,
    /// Whether fast ROM access is enabled through MEMSEL
    #[new(value = "false")]
    fast_rom_enabled: bool,
    /// Current S-WRAM address
    #[new(value = "0")]
    pub wram_addr: usize,
}

// Todo: move somewhere
fn byte_from_bits(bits: [bool; 8]) -> u8 {
    bits.iter()
        .enumerate()
        .map(|(i, b)| u8::from(*b) << i)
        .sum()
}
impl ExternalArchitecture {
    pub fn read_byte(&mut self, addr: usize) -> (u8, u32) {
        if (0x7E_0000..0x80_0000).contains(&addr) {
            (self.ram[addr - 0x7E_0000], 8)
        } else if (addr % 0x80_0000) < 0x40_0000 && addr & 0xFFFF < 0x8000 {
            let a = addr & 0xFFFF;
            match a {
                0x0000..0x2000 => (self.ram[a], 6),
                0x2000..0x2100 => {
                    warn!("READ {:04X}", a);
                    (0, 6)
                }
                0x2100..0x2140 => (self.ppu.read_byte(a, self.open_bus_value), 6),
                0x2140..0x2180 => (self.apu_to_cpu_reg[a % 4], 6),
                // Read S-WRAM
                0x2180 => {
                    let v = self.ram[self.wram_addr % self.ram.len()];
                    self.wram_addr = (self.wram_addr + 1) % 0x20000;
                    (v, 8)
                }
                0x4002..0x4007 => (self.open_bus_value, 6),
                0x4016..=0x4017 => {
                    use InputPort::*;
                    let i = a - 0x4016;
                    let input_port = self.latched_input_port[i];
                    let value = match input_port {
                        StandardController {
                            a,
                            b,
                            x,
                            y,
                            up,
                            left,
                            right,
                            down,
                            start,
                            select,
                            r,
                            l,
                        } => {
                            let idx = self.latched_indexes[i];
                            self.latched_indexes[i] += 1;
                            if idx < 16 {
                                let v = [
                                    b, y, select, start, up, down, left, right, a, x, l, r, false,
                                    false, false, false,
                                ];
                                u8::from(v[idx])
                            } else {
                                1
                            }
                        }
                        Empty => 0,
                    };
                    (value, 16)
                }
                0x4210 => {
                    let v = u8::from(self.ppu.vblank) << 7;
                    self.ppu.vblank = false;
                    return (v | (self.open_bus_value & 0x70), 6);
                }
                0x4211 => {
                    let v = (u8::from(self.ppu.trigger_irq) << 7) | (self.open_bus_value & 0x7F);
                    self.ppu.trigger_irq = false;
                    (v, 6)
                }
                0x4212 => {
                    let v = (u8::from(self.ppu.is_in_vblank()) << 7)
                        | (u8::from(self.ppu.is_in_hblank()) << 6)
                        | (self.open_bus_value & 0x3E)
                        | u8::from(
                            self.ppu.cursor_y() == 1
                                && self.ppu.cursor_x() > 32
                                && self.ppu.cursor_x() < 95,
                        );
                    (v, 6)
                }
                0x4213 => {
                    // warn!("Read from RDIO");
                    (0, 6)
                }
                0x4214..0x4218 => (self.math.read_byte(a), 6),
                0x4218..0x4220 => {
                    // Read controller data
                    let i = (a / 2) % 2;
                    let j = a % 2;
                    let input_port = self.input_ports[i];
                    match input_port {
                        InputPort::Empty => (self.open_bus_value, 12),
                        InputPort::StandardController {
                            a,
                            b,
                            x,
                            y,
                            up,
                            left,
                            right,
                            down,
                            start,
                            select,
                            r,
                            l,
                        } => {
                            match j {
                                // Low byte
                                0 => (byte_from_bits([false, false, false, false, r, l, x, a]), 12),
                                1 => (
                                    byte_from_bits([right, left, down, up, start, select, y, b]),
                                    12,
                                ),
                                _ => unreachable!("Should be impossible"),
                            }
                        }
                    }
                }
                0x4300..0x4400 => {
                    let i = (a & 0xF0) >> 4;
                    let lsb = a & 0x0F;
                    if i < self.dma_channels.len() {
                        let d = &self.dma_channels[i];
                        let value = match lsb {
                            0 => {
                                d.transfer_pattern_index as u8
                                    | (u8::from(d.adjust_mode) << 3)
                                    | (u8::from(d.indirect) << 6)
                                    | (u8::from(d.direction) << 7)
                            }
                            1 => (d.dest_addr & 0xFF) as u8,
                            2 => d.src_addr.to_le_bytes()[0],
                            3 => d.src_addr.to_le_bytes()[1],
                            4 => d.src_bank as u8,
                            5 => if d.is_hdma() {
                                d.indirect_data_addr
                            } else {
                                d.byte_counter
                            }
                            .to_le_bytes()[0],
                            6 => if d.is_hdma() {
                                d.indirect_data_addr
                            } else {
                                d.byte_counter
                            }
                            .to_le_bytes()[1],
                            7 => {
                                if d.is_hdma() {
                                    d.indirect_bank as u8
                                } else {
                                    0
                                }
                            }
                            8 => d.current_hdma_table_addr.to_le_bytes()[0],
                            9 => d.current_hdma_table_addr.to_le_bytes()[1],
                            0xA => d.hdma_line_counter | (u8::from(d.hdma_repeat) << 7),
                            _ => {
                                debug!("Unknown read {:04X}", addr);
                                self.open_bus_value
                            }
                        };
                        (value, 6)
                    } else {
                        (0, 6)
                    }
                }
                0x6000..0x8000 => {
                    // Expansion
                    (self.cartridge.read_byte(addr), 6)
                }
                0x8000..=0xFFFF => (self.cartridge.read_byte(addr), 8),
                _ => {
                    warn!("Read unknown value {:04X}", addr);
                    (0, 6)
                }
            }
        } else {
            (
                self.cartridge.read_byte(addr),
                if addr > 0x80_0000 && self.fast_rom_enabled {
                    6
                } else {
                    8
                },
            )
        }
    }
    // Writes a byte without advancing anything
    // May trigger a DMA
    // Returns the number of master cycles needed to access the memory
    pub fn write_byte(&mut self, addr: usize, value: u8) -> u32 {
        if (0x7E0000..0x800000).contains(&addr) {
            self.ram[addr - 0x7E0000] = value;
            8
        } else {
            let a = addr % 0x80_0000;
            // Check for non-rom area
            if a < 0x40_0000 && a & 0xFFFF < 0x8000 {
                let a = a % 0x8000;
                match a {
                    (0..0x2000) => {
                        self.ram[a] = value;
                        6
                    }
                    (0x2000..0x2100) => {
                        // Open bus?
                        6
                    }
                    (0x2100..0x2140) => {
                        // PPU Registers
                        self.ppu.write_byte(a, value);
                        6
                    }
                    (0x2140..0x2180) => {
                        self.cpu_to_apu_reg[a % 4] = value;
                        6
                    }
                    0x2180 => {
                        let i = self.wram_addr % self.ram.len();
                        self.ram[i] = value;
                        self.wram_addr = (self.wram_addr + 1) % 0x20000;
                        6
                    }
                    0x2181 => {
                        self.wram_addr = (self.wram_addr & 0x1FF00) | value as usize;
                        8
                    }
                    0x2182 => {
                        self.wram_addr = (self.wram_addr & 0x100FF) | ((value as usize) << 8);
                        6
                    }
                    0x2183 => {
                        self.wram_addr =
                            ((self.wram_addr & 0xFFFF) | ((value as usize) << 16)) & 0x1FFFF;
                        6
                    }
                    0x4016 => {
                        // Latch controllers
                        if value & 0x01 == 0x01 {
                            self.latched_input_port = self.input_ports.clone();
                            self.latched_indexes = [0; 2];
                        }
                        12
                    }
                    0x4017 => {
                        warn!("Serial data port");
                        12
                    }
                    0x4200 => {
                        self.nmi_enabled = (value & 0x80) != 0;
                        self.ppu.timer_mode = crate::ppu::TimerMode::from(value >> 4);
                        if self.ppu.timer_mode == crate::ppu::TimerMode::Disabled {
                            self.ppu.trigger_irq = false;
                        }
                        6
                    }
                    0x4207 => {
                        self.ppu.h_timer = (self.ppu.h_timer & 0x0100) | value as u16;
                        6
                    }
                    0x4208 => {
                        self.ppu.h_timer = ((value as u16 & 0x01) << 8) | (self.ppu.h_timer & 0xFF);
                        6
                    }
                    0x4209 => {
                        self.ppu.v_timer = (self.ppu.v_timer & 0x0100) | value as u16;
                        6
                    }
                    0x420A => {
                        self.ppu.v_timer = ((value as u16 & 0x01) << 8) | (self.ppu.v_timer & 0xFF);
                        6
                    }
                    0x420B => {
                        (0..8).for_each(|i| {
                            if (value >> i) & 0x01 != 0 {
                                let d = &mut self.dma_channels[i];
                                d.is_executing = true;
                                d.num_bytes_transferred = 0;
                                d.triggered_by_hdma = false;
                            }
                        });
                        return 6;
                    }
                    0x420C => {
                        (0..8).for_each(|i| {
                            self.dma_channels[i].hdma_enable = bit(value, i);
                        });
                        6
                    }
                    0x4202..=0x4206 | 0x4214..=0x4217 => {
                        self.math.write_byte(a, value);
                        6
                    }
                    0x420D => {
                        self.fast_rom_enabled = value & 0x01 != 0;
                        6
                    }
                    0x4300..0x43FF => {
                        let lsb = a & 0x0F;
                        let r = (a & 0xF0) >> 4;
                        if r < 8 {
                            let d = &mut self.dma_channels[r];
                            // DMA register
                            match lsb {
                                0 => {
                                    d.transfer_pattern_index = (value & 0x07) as usize;
                                    d.adjust_mode = match value & 0x18 {
                                        0x00 => DmaAddressAdjustMode::Increment,
                                        0x10 => DmaAddressAdjustMode::Decrement,
                                        _ => DmaAddressAdjustMode::Fixed,
                                    };
                                    d.indirect = (value & 0x40) != 0;
                                    d.direction = (value & 0x80) != 0;
                                }
                                1 => {
                                    d.dest_addr = 0x2100 + value as usize;
                                }
                                2 => {
                                    // Address low byte
                                    d.src_addr = (d.src_addr & 0xFF00) | value as u16;
                                    d.hdma_table_addr = d.src_addr;
                                }
                                3 => {
                                    // Address high byte
                                    d.src_addr = (d.src_addr & 0x00FF) | (value as u16 * 0x100);
                                    d.hdma_table_addr = d.src_addr;
                                }
                                4 => {
                                    // Address bank
                                    d.src_bank = value;
                                    d.hdma_table_bank = value;
                                }
                                5 => {
                                    // Byte counter low byte
                                    d.byte_counter = (d.byte_counter & 0xFF00) | value as u16;
                                    d.indirect_data_addr = d.byte_counter;
                                }
                                6 => {
                                    // Byte counter high byte
                                    d.byte_counter =
                                        (d.byte_counter & 0x00FF) | (value as u16 * 0x100);
                                    d.indirect_data_addr = d.byte_counter;
                                }
                                7 => {
                                    d.indirect_bank = value;
                                }
                                8 => {
                                    d.current_hdma_table_addr =
                                        (d.current_hdma_table_addr & 0xFF00) + value as u16;
                                }
                                9 => {
                                    d.current_hdma_table_addr = (value as u16) * 0x100
                                        + (d.current_hdma_table_addr & 0x00FF);
                                }
                                0xA => match value {
                                    0 => {}
                                    1..=0x80 => {
                                        d.hdma_line_counter = value;
                                        d.hdma_repeat = false;
                                    }
                                    0x81..=0xFF => {
                                        d.hdma_line_counter = value - 0x80;
                                        d.hdma_repeat = true
                                    }
                                },
                                _ => {
                                    warn!("Write to unknown DMA register {:04X} {:02X}", a, value);
                                }
                            }
                        }
                        6
                    }
                    0x6000..0x8000 => {
                        // Expansion
                        self.cartridge.write_byte(addr, value);
                        6
                    }
                    _ => {
                        warn!("Write to unknown register addr={addr:04X} value={value:02X}");
                        6
                    }
                }
            } else {
                self.cartridge.write_byte(addr, value);
                if addr >= 0x80_00_00 && self.fast_rom_enabled {
                    6
                } else {
                    8
                }
            }
        }
    }
    pub fn advance(&mut self, master_clocks: u32) {
        self.total_master_clocks += master_clocks as u64;
        self.ppu.advance_master_clock(master_clocks);
    }
}
impl HasAddressBus for ExternalArchitecture {
    fn io(&mut self) {
        self.advance(6);
    }
    fn read(&mut self, address: usize) -> u8 {
        let (v, clks) = self.read_byte(address);
        self.advance(clks);
        self.open_bus_value = v;
        v
    }
    fn write(&mut self, address: usize, value: u8) {
        let clks = self.write_byte(address, value);
        self.advance(clks);
    }
}

/// The entire S.N.E.S. Console
#[derive(Clone, Serialize, Deserialize)]
pub struct Console {
    /// The CPU is the driving force of the console.
    /// It advances the rest of the console through read and write methods in rest.
    cpu: Cpu,
    apu: Apu,
    rest: ExternalArchitecture,
}

// Expose a field in the `rest` struct via a console method
macro_rules! rest_field {
    ($field: ident, $type: ty) => {
        paste! {
            pub fn [<$field _mut>](&mut self) -> &mut $type {
                &mut self.rest.$field
            }
            pub fn $field(&self) -> &$type {
                &self.rest.$field
            }
        }
    };
}
impl Console {
    rest_field! {ppu, Ppu}
    rest_field! {ram, Box<Array<u8, WRAM_SIZE>>}
    rest_field! {cartridge, Cartridge}
    rest_field! {dma_channels, [DmaChannel; 8]}
    rest_field! {total_master_clocks, u64}
    rest_field! {input_ports, [InputPort; 2]}
    rest_field! {apu_to_cpu_reg, [u8; 4]}
    rest_field! {cpu_to_apu_reg, [u8; 4]}
    pub fn cpu(&self) -> &Processor {
        &self.cpu.core
    }
    pub fn cpu_mut(&mut self) -> &mut Processor {
        &mut self.cpu.core
    }
    pub fn apu(&self) -> &Apu {
        &self.apu
    }
    pub fn apu_mut(&mut self) -> &mut Apu {
        &mut self.apu
    }
    pub fn apu_opcode(&self) -> u8 {
        0
    }
    pub fn with_cartridge(cartridge_data: &[u8]) -> Console {
        let mut c = Console {
            cpu: Cpu::default(),
            apu: Apu::default(),
            rest: ExternalArchitecture::new(Cartridge::from_data(cartridge_data)),
        };
        c.reset();
        debug!("Initialized PC to {:X}", c.cpu.core.pc);
        c
    }
    pub fn step_cpu(&mut self) {
        let vblank = self.ppu().is_in_vblank();
        let hblank = self.ppu().is_in_hblank() && !vblank;
        self.cpu.step(&mut self.rest);
        if !vblank && self.ppu().is_in_vblank() {
            // Trigger NMI
            if self.rest.nmi_enabled {
                self.cpu.on_nmi(&mut self.rest);
            }
            // Reset all HDMA channels
            self.rest.dma_channels.iter_mut().for_each(|d| {
                d.hdma_line_counter = 0;
            });
        }
        if self.ppu().trigger_irq {
            self.cpu.on_irq(&mut self.rest);
        }
        // the timing here is maybe a little bit off, but if we just exited vblank, set up the hblank DMA registers
        if vblank && !self.ppu().is_in_vblank() {
            (0..self.rest.dma_channels.len()).for_each(|i| {
                macro_rules! d {
                    () => {
                        self.rest.dma_channels[i]
                    };
                }
                // Set line counter to 0 (will trigger an HDMA at scanline 0 if the channel is enabled)
                d!().hdma_line_counter = 0;
                // Copy table address
                d!().current_hdma_table_addr = d!().hdma_table_addr;
            });
        }
        // I we just entered HBlank outside of VBlank
        if !vblank && !hblank && self.ppu().is_in_hblank() {
            // Trigger HDMAs
            (0..self.rest.dma_channels.len()).for_each(|i| {
                let mut d = self.rest.dma_channels[i].clone();
                if d.hdma_enable {
                    match d.hdma_line_counter {
                        0 => {
                            // Read next byte
                            match self.rest.read_byte(d.current_hdma_table_addr(0)).0 {
                                0 => {
                                    // Noop
                                }
                                lc => {
                                    // Get line counter
                                    match lc {
                                        0 => unreachable!(),
                                        0x01..=0x80 => {
                                            d.hdma_repeat = false;
                                            d.hdma_line_counter = lc;
                                        }
                                        0x81..=0xFF => {
                                            d.hdma_repeat = true;
                                            d.hdma_line_counter = lc - 0x80;
                                        }
                                    }
                                    // Get data address
                                    if d.indirect {
                                        d.indirect_data_addr =
                                            u16::from_le_bytes(
                                                [
                                                    self.rest
                                                        .read_byte(
                                                            d.current_hdma_table_addr(1) as usize
                                                        )
                                                        .0,
                                                    self.rest
                                                        .read_byte(
                                                            d.current_hdma_table_addr(2) as usize
                                                        )
                                                        .0,
                                                ],
                                            );
                                    } else {
                                        d.src_addr = d.current_hdma_table_addr(1) as u16;
                                    }
                                    d.inc_table_addr();
                                    // Trigger DMA
                                    d.is_executing = true;
                                    d.triggered_by_hdma = true;
                                    d.num_bytes_transferred = 0;
                                    // Since we just went over a scanline here, dec line counter
                                    d.hdma_line_counter -= 1;
                                    self.rest.advance(18);
                                }
                            }
                        }
                        _ => {
                            d.hdma_line_counter -= 1;
                            if d.hdma_repeat {
                                d.is_executing = true;
                                d.triggered_by_hdma = true;
                                d.num_bytes_transferred = 0;
                            }
                        }
                    }
                }
                self.rest.dma_channels[i] = d;
            })
        }
    }
    pub fn step_apu(&mut self) {
        self.rest.apu_to_cpu_reg = self.apu.step(&mut self.rest.cpu_to_apu_reg);
    }
    // Returns whether the APU is "behind" the CPU, i.e. it has advanced fewer master cycles
    pub fn apu_is_behind(&self) -> bool {
        *self.apu.total_cr_clocks() as u64 * MASTER_CLOCK_SPEED_HZ
            < self.rest.total_master_clocks as u64 * APU_CR_CLOCK_SPEED_HZ
    }
    /// Advance a given number of instructions
    pub fn advance_instructions(&mut self, num_instructions: u32) {
        (0..num_instructions).for_each(|_| {
            self.step_cpu();
            while self.apu_is_behind() {
                // Catch up the APU
                self.step_apu();
            }
        });
    }
    /// Get the opcode that the console will execute on the next call to [`Console::advance_instructions``]
    /// NOTE: The opcode must be from the cartridge ROM
    pub fn opcode(&self) -> u8 {
        self.rest.cartridge.read_byte(self.pc())
    }
    /// Get the current program counter of the console.
    /// This is the untransformed address, the cartridge will transform it before reading from its data.
    /// TODO: Move this to either CPU or wdc65816
    pub fn pc(&self) -> usize {
        self.cpu.core.pbr as usize * 0x10000 + self.cpu.core.pc as usize
    }
    /// Reset the console
    pub fn reset(&mut self) {
        self.cpu.reset(&mut self.rest);
        self.apu.reset();
        self.rest.apu_to_cpu_reg = [0; 4];
        self.rest.cpu_to_apu_reg = [0; 4];
    }
    /// Read a byte in CPU space
    /// NOTE: Only reads from the cartridge
    /// TODO: Find a way to handle reading from everywhere without making self mutable
    pub fn read_byte_cpu(&self, address: usize) -> u8 {
        self.rest.cartridge.read_byte(address)
    }
}
