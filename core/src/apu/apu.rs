use derive_new::new;
use std::collections::VecDeque;

use crate::{apu::Dsp, utils::bit};
use serde::{Deserialize, Serialize};
use serde_big_array::Array;
use spc700::{HasAddressBus, IPL, Processor as Spc700Processor};

use derivative::Derivative;
use paste::paste;

pub const APU_RAM_SIZE: usize = 0x10000;
/// The number of ceramic resonator clock cycles per SPC700 clock
pub const CR_CLOCK_PER_CPU_CYCLE: u64 = 24;
/// The number of ceramic resonator clock cycles per sample
pub const CR_CLOCKS_PER_SAMPLE: u64 = 32 * CR_CLOCK_PER_CPU_CYCLE;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, new)]
pub struct ApuTimer {
    #[new(value = "false")]
    pub enabled: bool,
    // TODO: Remove these aliases before launch
    // Set by program
    #[new(value = "0")]
    #[serde(alias = "timer_target")]
    pub target: u8,
    // Automatically counts up
    #[new(value = "0")]
    #[serde(alias = "timer_value")]
    pub value: u8,
    /// Really u4
    #[new(value = "0")]
    pub counter: u8,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Apu {
    pub core: Spc700Processor,
    pub rest: ApuMemory,
}

// Internal struct used to advance the APU core
#[derive(Clone, Derivative, Serialize, Deserialize)]
#[derivative(Default)]
pub struct ApuMemory {
    #[derivative(Default(value = "Box::new(Array([0; APU_RAM_SIZE]))"))]
    pub ram: Box<Array<u8, APU_RAM_SIZE>>,
    pub cpu_to_apu_reg: [u8; 4],
    pub apu_to_cpu_reg: [u8; 4],
    pub timers: [ApuTimer; 3],
    /// Total number of ceramic resonator clocks that have passed
    pub total_cr_clocks: u64,
    /// Total number of SPC700 cycles that have elapsed
    pub total_core_clocks: u64,
    #[derivative(Default(value = "true"))]
    pub expose_ipl_rom: bool,
    pub dsp_addr: u8,
    pub dsp: Dsp,
    pub dsp_read_only: bool,
    /// Test register flag to enable/disable timers
    #[derivative(Default(value = "true"))]
    pub timers_enabled: bool,
    /// Disable reading RAM. Set on the TEST register.
    pub disable_ram_read: bool,
    /// Disable writing to RAM. Set on the TEST register.
    pub disable_ram_write: bool,
    /// Halt timers
    pub halt_timers: bool,
}

impl ApuMemory {
    /// Advance a number of ceramic resonator clocks
    // TODO: Maybe, make it advance by SPC700 clocks (CR clocks / 24)
    pub fn advance_cr_clocks(&mut self, clocks: u64) {
        // Advance
        (0..clocks).for_each(|_| {
            self.total_cr_clocks += 1;
            // Clock timers
            if self.total_cr_clocks % CR_CLOCK_PER_CPU_CYCLE == 0 {
                let cycles = self.total_cr_clocks / CR_CLOCK_PER_CPU_CYCLE;
                // Clock the timers every 128 (timers 0 and 1) or 16 (timer 2) APU cycles
                if !self.halt_timers && self.timers_enabled {
                    [128, 128, 16]
                        .into_iter()
                        .enumerate()
                        .for_each(|(i, clks)| {
                            if cycles % clks == 0 {
                                let t = &mut self.timers[i];
                                // Increment timer and increment counter if it overflows
                                t.value = t.value.wrapping_add(1);
                                if t.value >= t.target {
                                    t.counter = t.counter.wrapping_add(1);
                                    t.value = 0;
                                }
                            }
                        });
                }
                // Generate new sample
                if self.total_cr_clocks % CR_CLOCKS_PER_SAMPLE == 0 {
                    self.dsp.generate_sample(self.ram.as_mut_slice());
                }
            }
        });
    }
}

impl HasAddressBus for ApuMemory {
    fn io(&mut self) {
        self.total_core_clocks += 1;
        // Advance by 2 cycles since the SPC700 is only clocked on every other clock
        self.advance_cr_clocks(CR_CLOCK_PER_CPU_CYCLE);
    }
    fn read(&mut self, address: usize) -> u8 {
        self.total_core_clocks += 1;
        self.advance_cr_clocks(CR_CLOCK_PER_CPU_CYCLE);
        match address {
            0xF0 => 0,
            0xF1 => 0,
            0x00F2 => self.dsp_addr as u8,
            0x00F3 => self.dsp.read(self.dsp_addr as usize),
            0x00F4..0x00F8 => self.cpu_to_apu_reg[address - 0x00F4],
            0x00FD..0x0100 => {
                let v = self.timers[address - 0x00FD].counter;
                self.timers[address - 0x00FD].counter = 0;
                v & 0x0F
            }
            0x0000..0xFFC0 => {
                if self.disable_ram_read {
                    0
                } else {
                    self.ram[address]
                }
            }
            0xFFC0..0x1_0000 => {
                if self.disable_ram_read {
                    0
                } else {
                    if self.expose_ipl_rom {
                        IPL[address - 0xFFC0]
                    } else {
                        self.ram[address]
                    }
                }
            }
            _ => unreachable!("Invalid APU read address: {:X}", address),
        }
    }
    fn write(&mut self, address: usize, value: u8) {
        self.total_core_clocks += 1;
        self.advance_cr_clocks(CR_CLOCK_PER_CPU_CYCLE);
        match address {
            0xF0 => {
                self.halt_timers = bit(value, 0);
                self.disable_ram_write = !bit(value, 1);
                self.disable_ram_read = bit(value, 2);
                self.timers_enabled = bit(value, 3);
                if value >= 0x10 {
                    todo!("Write APU Test register {:02X}", value);
                }
            }
            0x00F1 => {
                self.expose_ipl_rom = (value & 0x80) != 0;
                if value & 0x10 != 0 {
                    self.cpu_to_apu_reg[0] = 0x00;
                    self.cpu_to_apu_reg[1] = 0x00;
                }
                if value & 0x20 != 0 {
                    self.cpu_to_apu_reg[2] = 0x00;
                    self.cpu_to_apu_reg[3] = 0x00;
                }
                (0..3).for_each(|i| {
                    if bit(value, i) {
                        self.timers[i].enabled = false;
                        self.timers[i].value = 0;
                        self.timers[i].counter = 0;
                    }
                });
            }
            0x00F2 => {
                self.dsp_addr = value & 0x7F;
                self.dsp_read_only = bit(value, 7);
            }
            0x00F3 => {
                if !self.dsp_read_only {
                    self.dsp.write(self.dsp_addr as usize, value);
                }
            }
            0x00F4..0x00F8 => {
                self.apu_to_cpu_reg[address - 0x00F4] = value;
            }
            0x00FA..0x00FD => {
                self.timers[address - 0x00FA].target = value;
            }
            _ => {
                if !self.disable_ram_write {
                    self.ram[address] = value;
                }
            }
        }
    }
}

// Expose a field in the `rest` struct via a method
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
impl Apu {
    rest_field! {total_cr_clocks, u64}
    rest_field! {total_core_clocks, u64}
    rest_field! {dsp, Dsp}
    rest_field! {timers, [ApuTimer; 3]}
    pub fn ram(&self) -> &[u8] {
        self.rest.ram.as_slice()
    }
    /// Takes the CPU to APU side registers and returns the values written to the APU to CPU registers
    pub fn step(&mut self, cpu_reg: &mut [u8; 4]) -> [u8; 4] {
        // Still advance if the core is halted
        if self.core.is_halted {
            self.rest.advance_cr_clocks(CR_CLOCK_PER_CPU_CYCLE);
        } else {
            self.rest.cpu_to_apu_reg = cpu_reg.clone();
            self.core.step(&mut self.rest);
            *cpu_reg = self.rest.cpu_to_apu_reg;
        }
        self.rest.apu_to_cpu_reg
    }
    /// Reads from ram, and thus doesn't require a mutable reference
    pub fn read_ram(&self, address: usize) -> u8 {
        match address {
            0x0000..0xFFC0 => self.rest.ram[address],
            0xFFC0..0x10000 => {
                if self.rest.expose_ipl_rom {
                    IPL[address - 0xFFC0]
                } else {
                    self.rest.ram[address]
                }
            }
            _ => 0,
        }
    }
    /// Reads the next opcode to be executed, assuming it is in RAM
    pub fn opcode(&self) -> u8 {
        self.read_ram(self.core.pc as usize)
    }
    pub fn sample_queue(&mut self) -> VecDeque<f32> {
        let mut s = VecDeque::new();
        std::mem::swap(&mut self.rest.dsp.sample_queue, &mut s);
        s
    }

    pub fn reset(&mut self) {
        self.core.reset();
        self.rest.expose_ipl_rom = true;
        self.rest.timers.iter_mut().for_each(|i| {
            i.counter = 0;
            i.enabled = false;
        });
        self.rest.apu_to_cpu_reg = [0; 4];
        // Silence every voice
        self.rest.dsp.voices.iter_mut().for_each(|c| c.key_off());
    }
}
