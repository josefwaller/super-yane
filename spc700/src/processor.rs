use std::fmt::{Debug, Display};

use derivative::Derivative;
use serde::{Deserialize, Serialize};

use crate::{ProgramStatusWord, opcodes::*};

#[derive(Copy, Clone, Debug, Serialize, Deserialize, Derivative)]
#[derivative(PartialEq)]
pub struct Processor {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub psw: ProgramStatusWord,
    /// Whether the processor has been halted (STOP or SLEEP encountered)
    #[derivative(PartialEq = "ignore")]
    pub is_halted: bool,
}

pub trait HasAddressBus {
    fn io(&mut self);
    fn read(&mut self, address: usize) -> u8;
    fn write(&mut self, address: usize, value: u8);
}

impl Display for Processor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "A={:02X} X={:02X} Y={:02X} SP={:02X} PC={:04X} PSW=[{}]",
            self.a, self.x, self.y, self.sp, self.pc, self.psw,
        )
    }
}

impl Processor {
    fn read_u16(&self, addr: usize, bus: &mut impl HasAddressBus) -> u16 {
        let low = bus.read(addr);
        let high = bus.read((addr as u16).wrapping_add(1) as usize);
        u16::from_le_bytes([low, high])
    }
    fn read_u16_wrapping(&self, addr: usize, bus: &mut impl HasAddressBus) -> u16 {
        let low = bus.read(addr);
        let high = bus.read(
            ((addr % 0x100) as u8).wrapping_add(1) as usize + (addr / 0x100 * 0x100) as usize,
        );
        u16::from_le_bytes([low, high])
    }
    fn push_to_stack_u8(&mut self, val: u8, bus: &mut impl HasAddressBus) {
        bus.write(self.sp as usize + 0x100, val);
        self.sp = self.sp.wrapping_sub(1);
    }
    fn pull_from_stack_u8(&mut self, bus: &mut impl HasAddressBus) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        let val = bus.read(self.sp as usize + 0x100);
        val
    }
    fn push_to_stack_u16(&mut self, val: u16, bus: &mut impl HasAddressBus) {
        let [l, h] = val.to_le_bytes();
        self.push_to_stack_u8(h, bus);
        self.push_to_stack_u8(l, bus);
    }
    fn pull_from_stack_u16(&mut self, bus: &mut impl HasAddressBus) -> u16 {
        let l = self.pull_from_stack_u8(bus);
        let h = self.pull_from_stack_u8(bus);
        u16::from_le_bytes([l, h])
    }

    /// Set the N and Z flags based on the value provided
    fn set_nz(&mut self, v: u8) {
        self.psw.z = v == 0;
        self.psw.n = (v & 0x80) != 0;
    }
    fn set_nz_16le(&mut self, l: u8, h: u8) {
        self.psw.z = l == 0 && h == 0;
        self.psw.n = (h & 0x80) != 0;
    }
    /// Read the next value at the PC (and increment the PC) and branch if `value` is true.
    /// If `value` is false, just increment the PC.
    fn read_and_branch_if(&mut self, value: bool, bus: &mut impl HasAddressBus) {
        if value {
            self.branch_imm(bus);
        } else {
            self.pc = self.pc.wrapping_add(1);
        }
    }

    // FUNCTIONS USED IN MACROS
    // COMBINED WITH ONE OR MORE ADDRESSING MODE FUNCTIONS
    fn adc(&mut self, l: u8, r: u8) -> u8 {
        let (v, c1) = l.overflowing_add(r);
        let (v, c2) = v.overflowing_add(self.psw.c.into());
        self.psw.h = (l & 0x0F) + (r & 0x0F) + u8::from(self.psw.c) > 0x0F;
        self.psw.c = c1 | c2;
        self.psw.v = ((l ^ v) & (r ^ v)) & 0x80 != 0;
        self.set_nz(v);
        v
    }
    fn and(&mut self, l: u8, r: u8) -> u8 {
        let v = l & r;
        self.set_nz(v);
        v
    }
    fn asl(&mut self, v: u8) -> u8 {
        let v = v.rotate_left(1);
        self.set_nz(v & 0xFE);
        self.psw.c = (v & 0x01) != 0;
        v & 0xFE
    }
    fn branch_imm(&mut self, bus: &mut impl HasAddressBus) {
        let offset_addr = self.imm(bus);
        let offset = bus.read(offset_addr as usize);
        bus.io();
        bus.io();
        self.pc = ((self.pc as isize).wrapping_add((offset as i8) as isize)
            % (u16::MAX as isize + 1)) as u16;
    }
    fn call(&mut self, addr: u16, bus: &mut impl HasAddressBus) {
        bus.read(0x100 + self.sp as usize);
        self.push_to_stack_u16(self.pc, bus);
        bus.read(0x100 + self.sp as usize);
        self.pc = addr;
    }
    fn cmp(&mut self, lhs: u8, rhs: u8) -> u8 {
        let (r, c) = lhs.overflowing_sub(rhs);
        self.set_nz(r);
        self.psw.c = !c;
        lhs
    }
    fn cmpw(&mut self, lhs: u16, rhs: u16) {
        let (r, c) = lhs.overflowing_sub(rhs);
        self.psw.n = r & 0x8000 != 0;
        self.psw.z = r == 0;
        self.psw.c = !c;
    }
    fn dec(&mut self, v: u8) -> u8 {
        let v = v.wrapping_sub(1);
        self.set_nz(v);
        v
    }
    fn eor(&mut self, a: u8, b: u8) -> u8 {
        let v = a ^ b;
        self.set_nz(v);
        v
    }
    fn inc(&mut self, v: u8) -> u8 {
        let v = v.wrapping_add(1);
        self.set_nz(v);
        v
    }
    fn lsr(&mut self, v: u8) -> u8 {
        let v = v.rotate_right(1);
        self.psw.c = (v & 0x80) != 0;
        let v = v & 0x7F;
        self.set_nz(v);
        v
    }
    fn mov(&mut self, _a: u8, b: u8) -> u8 {
        self.set_nz(b);
        b
    }
    // Move without setting flags
    fn mov_no_flags(&mut self, _a: u8, b: u8) -> u8 {
        b
    }
    fn or(&mut self, a: u8, b: u8) -> u8 {
        let v = a | b;
        self.set_nz(v);
        v
    }
    fn rol(&mut self, v: u8) -> u8 {
        let c = (v & 0x80) != 0;
        let v = (v << 1) + u8::from(self.psw.c);
        self.set_nz(v);
        self.psw.c = c;
        v
    }
    fn ror(&mut self, v: u8) -> u8 {
        let c = (v & 0x01) != 0;
        let v = (v >> 1) | (u8::from(self.psw.c) << 7);
        self.set_nz(v);
        self.psw.c = c;
        v
    }
    fn sbc(&mut self, lhs: u8, rhs: u8) -> u8 {
        self.adc(lhs, rhs ^ 0xFF)
    }
    fn tclr(&mut self, v: u8) -> u8 {
        // TCLR and TSET compute the subtraction, which is only used
        // to set the flags
        self.set_nz(self.a.wrapping_sub(v));
        let v = v & !self.a;
        v
    }
    fn tset(&mut self, v: u8) -> u8 {
        self.set_nz(self.a.wrapping_sub(v));
        let v = v | self.a;
        v
    }

    // ADDRESSING MODE FUNCTIONS
    // RETURNS THE ADDRESS OF THE VALUE, RATHER THAN THE VALUE ITSELF

    /// Immediate addressing
    fn imm(&mut self, _bus: &mut impl HasAddressBus) -> usize {
        let pc = self.pc;
        self.pc = self.pc.wrapping_add(1);
        pc as usize
    }
    /// Direct page addressing with offset
    fn d_off(&mut self, r: u8, bus: &mut impl HasAddressBus) -> usize {
        let addr = bus.read(self.pc as usize);
        self.pc = self.pc.wrapping_add(1);
        // Essentially an IO cycle
        bus.read(self.pc as usize);
        0x100 * usize::from(self.psw.p) + addr.wrapping_add(r) as usize
    }
    /// Direct page addressing
    fn d(&mut self, bus: &mut impl HasAddressBus) -> usize {
        let addr = bus.read(self.pc as usize);
        self.pc = self.pc.wrapping_add(1);
        0x100 * usize::from(self.psw.p) + addr as usize
    }
    /// Direct page with X offset
    fn dx(&mut self, bus: &mut impl HasAddressBus) -> usize {
        self.d_off(self.x, bus)
    }
    /// Direct page with Y offset
    fn dy(&mut self, bus: &mut impl HasAddressBus) -> usize {
        self.d_off(self.y, bus)
    }
    /// Direct page word.
    /// Returns the address of the [low, high] bytes.
    /// May page wrap.
    fn dw(&mut self, bus: &mut impl HasAddressBus) -> [usize; 2] {
        let addr = bus.read(self.pc as usize);
        self.pc = self.pc.wrapping_add(1);
        let off = 0x100 * usize::from(self.psw.p);
        [off + addr as usize, off + addr.wrapping_add(1) as usize]
    }
    fn ix(&mut self, _bus: &mut impl HasAddressBus) -> usize {
        0x100 * usize::from(self.psw.p) + self.x as usize
    }
    fn idx(&mut self, bus: &mut impl HasAddressBus) -> usize {
        let addr = self.d_off(self.x, bus);
        let a = self.read_u16_wrapping(addr, bus) as usize;
        a
    }
    fn idy(&mut self, bus: &mut impl HasAddressBus) -> usize {
        let addr = self.d(bus);
        let a = self
            .read_u16_wrapping(addr, bus)
            .wrapping_add(self.y as u16) as usize;
        // Essentially an IO cycle
        bus.read(self.pc as usize);
        a
    }
    fn abs_off(&mut self, r: u8, bus: &mut impl HasAddressBus) -> usize {
        let addr = self.pc as usize;
        self.pc = self.pc.wrapping_add(2);
        let addr = self.read_u16(addr, bus).wrapping_add(r as u16);
        // IO cycle
        bus.read(self.pc as usize);
        addr as usize
    }
    fn abs(&mut self, bus: &mut impl HasAddressBus) -> usize {
        let addr = self.pc as usize;
        self.pc = self.pc.wrapping_add(2);
        self.read_u16(addr, bus) as usize
    }
    fn absx(&mut self, bus: &mut impl HasAddressBus) -> usize {
        self.abs_off(self.x, bus)
    }
    fn absy(&mut self, bus: &mut impl HasAddressBus) -> usize {
        self.abs_off(self.y, bus)
    }
    fn mb(&mut self, bus: &mut impl HasAddressBus) -> bool {
        let value = u16::from_le_bytes([
            bus.read(self.pc as usize),
            bus.read(self.pc.wrapping_add(1) as usize),
        ]);
        self.pc = self.pc.wrapping_add(2);
        let addr = value & 0x1FFF;
        let bit = value >> 13;
        let value = bus.read(addr as usize);
        (value & (0x01 << bit)) != 0
    }
    pub fn step(&mut self, bus: &mut impl HasAddressBus) {
        if !self.is_halted {
            // Read opcode
            let opcode = bus.read(self.pc as usize);
            self.pc = self.pc.wrapping_add(1);
            self.execute_opcode(opcode, bus);
        }
    }
    pub fn execute_opcode(&mut self, opcode: u8, bus: &mut impl HasAddressBus) {
        // Utility macro to create the YA register from the Y and A registers
        macro_rules! ya {
            () => {
                (self.y as u16 * 0x100 + self.a as u16)
            };
        }
        /// Read a value into a register
        macro_rules! read_reg {
            ($register: ident, $addr: ident) => {{
                let addr = self.$addr(bus);
                self.$register = bus.read(addr);
                self.set_nz(self.$register);
            }};
        }
        /// Write a register's value
        macro_rules! write_reg {
            ($register: ident, $addr: ident) => {{
                let addr = self.$addr(bus);
                bus.write(addr, self.$register);
            }};
        }
        macro_rules! trans_reg {
            ($dst: ident, $src: ident) => {{
                bus.read(self.pc as usize);
                self.$dst = self.$src;
                self.psw.z = self.$dst == 0;
                self.psw.n = (self.$dst & 0x80) != 0;
            }};
        }
        /// Macro for operations that write to a register
        macro_rules! write_to_reg {
            ($reg: ident, $addr: ident, $op: ident) => {{
                let addr = self.$addr(bus);
                self.$reg = self.$op(self.$reg, bus.read(addr));
            }};
        }
        macro_rules! write_from_reg {
            ($reg: ident, $addr: ident, $op: ident) => {{
                let addr = self.$addr(bus);
                let value = bus.read(addr);
                bus.write(addr, self.$op(value, self.$reg));
            }};
        }
        /// Macro for RMW operations (read and write to the same memory locations)
        macro_rules! rmw {
            ($addr: ident, $op: ident) => {{
                let addr = self.$addr(bus);
                let value = bus.read(addr);
                let value = self.$op(value);
                bus.write(addr, value);
            }};
        }
        /// Read from memory using two addressing modes, but do not write.
        /// Only used for CMP
        macro_rules! read_from_mem {
            ($dest: ident, $src: ident, $op: ident) => {{
                let src_addr = self.$src(bus);
                let src = bus.read(src_addr);
                let dest_addr = self.$dest(bus);
                let dest = bus.read(dest_addr);
                self.$op(dest, src);
                bus.io();
            }};
        }

        /// Macro for operations that read and write to separate memory locations
        macro_rules! write_to_mem {
            ($dest: ident, $src: ident, $op: ident) => {{
                let src_addr = self.$src(bus);
                let src = bus.read(src_addr);
                let dest_addr = self.$dest(bus);
                let dest = bus.read(dest_addr);
                let val = self.$op(dest, src);
                bus.write(dest_addr, val);
            }};
        }
        macro_rules! implied {
            ($todo: expr) => {{
                bus.read(self.pc as usize);
                $todo;
            }};
        }
        /// Methods that affect the A register but only take one parameter
        macro_rules! a {
            ($op: ident) => {{
                // IO cycle
                bus.read(self.pc as usize);
                self.a = self.$op(self.a);
            }};
        }
        macro_rules! a_d {
            ($op: ident) => {
                write_to_reg!(a, d, $op)
            };
        }
        macro_rules! a_dx {
            ($op: ident) => {
                write_to_reg!(a, dx, $op)
            };
        }
        macro_rules! a_idx {
            ($op: ident) => {
                write_to_reg!(a, idx, $op)
            };
        }
        macro_rules! a_idy {
            ($op:ident) => {
                write_to_reg!(a, idy, $op)
            };
        }
        macro_rules! a_ix {
            ($op: ident) => {{
                bus.read(self.pc as usize);
                let addr = self.ix(bus);
                let value = bus.read(addr);
                self.a = self.$op(self.a, value);
            }};
        }
        macro_rules! a_imm {
            ($op: ident) => {
                write_to_reg!(a, imm, $op)
            };
        }
        /// A, Absolute
        macro_rules! a_abs {
            ($op: ident) => {
                write_to_reg!(a, abs, $op)
            };
        }
        macro_rules! x_imm {
            ($op: ident) => {
                write_to_reg!(x, imm, $op)
            };
        }
        macro_rules! x_d {
            ($op: ident) => {
                write_to_reg!(x, d, $op)
            };
        }
        macro_rules! x_dy {
            ($op: ident) => {{
                write_to_reg!(x, dy, $op);
            }};
        }
        macro_rules! x_abs {
            ($op: ident) => {
                write_to_reg!(x, abs, $op)
            };
        }
        macro_rules! y_imm {
            ($op: ident) => {
                write_to_reg!(y, imm, $op)
            };
        }
        macro_rules! y_d {
            ($op: ident) => {
                write_to_reg!(y, d, $op)
            };
        }
        macro_rules! y_dx {
            ($op: ident) => {{
                write_to_reg!(y, dx, $op);
            }};
        }
        macro_rules! y_abs {
            ($op: ident) => {
                write_to_reg!(y, abs, $op)
            };
        }
        /// Absolute (RMW)
        macro_rules! abs {
            ($op: ident) => {
                rmw!(abs, $op)
            };
        }
        /// A, Absolute X
        macro_rules! a_absx {
            ($op: ident) => {
                write_to_reg!(a, absx, $op)
            };
        }
        /// A, Absolute Y
        macro_rules! a_absy {
            ($op: ident) => {
                write_to_reg!(a, absy, $op)
            };
        }
        macro_rules! d {
            ($op: ident) => {
                rmw!(d, $op)
            };
        }
        macro_rules! dx {
            ($op: ident) => {
                rmw!(dx, $op)
            };
        }
        macro_rules! d_d {
            ($op: ident) => {
                write_to_mem!(d, d, $op)
            };
        }
        macro_rules! d_imm {
            ($op: ident) => {
                write_to_mem!(d, imm, $op)
            };
        }
        /// Indexed Indirect (X), (Y)
        macro_rules! ix_iy {
            ($op: ident) => {{
                // Read next PC (basically an IO operation)
                bus.read(self.pc as usize);
                let lhs = bus.read(0x100 * usize::from(self.psw.p) + self.x as usize);
                let rhs = bus.read(0x100 * usize::from(self.psw.p) + self.y as usize);
                let result = self.$op(lhs, rhs);
                bus.write(0x100 * usize::from(self.psw.p) + self.x as usize, result);
            }};
        }

        macro_rules! ix_a {
            ($op: ident) => {{
                // IO
                bus.read(self.pc as usize);
                write_from_reg!(a, ix, $op)
            }};
        }
        macro_rules! idy_a {
            ($op: ident) => {{ write_from_reg!(a, idy, $op) }};
        }
        macro_rules! idx_a {
            ($op: ident) => {{ write_from_reg!(a, idx, $op) }};
        }
        macro_rules! dx_a {
            ($op: ident) => {
                write_from_reg!(a, dx, $op)
            };
        }
        macro_rules! dx_y {
            ($op: ident) => {
                write_from_reg!(y, dx, $op)
            };
        }
        macro_rules! dy_x {
            ($op: ident) => {
                write_from_reg!(x, dy, $op)
            };
        }
        macro_rules! d_a {
            ($op: ident) => {
                write_from_reg!(a, d, $op)
            };
        }
        macro_rules! d_x {
            ($op: ident) => {
                write_from_reg!(x, d, $op)
            };
        }
        macro_rules! d_y {
            ($op: ident) => {
                write_from_reg!(y, d, $op)
            };
        }
        macro_rules! absx_a {
            ($op: ident) => {
                write_from_reg!(a, absx, $op)
            };
        }
        macro_rules! absy_a {
            ($op: ident) => {
                write_from_reg!(a, absy, $op)
            };
        }
        macro_rules! abs_a {
            ($op: ident) => {
                write_from_reg!(a, abs, $op)
            };
        }
        macro_rules! abs_x {
            ($op: ident) => {
                write_from_reg!(x, abs, $op)
            };
        }
        macro_rules! abs_y {
            ($op: ident) => {
                write_from_reg!(y, abs, $op)
            };
        }
        // CUstom implementation for TSET/TCLR which read data twice
        macro_rules! tabs {
            ($op: ident) => {{
                let addr = self.abs(bus);
                let data = bus.read(addr);
                bus.read(addr);
                let data = self.$op(data);
                bus.write(addr, data);
            }};
        }
        macro_rules! read_bit_func {
            ($flag: ident, $op: tt, $negate: expr) => {{
                // Todo maybe: Move MB to a macro param
                let bit = self.mb(bus);
                let bit = if $negate { !bit } else { bit };
                let val = (bit $op self.psw.$flag);
                self.psw.$flag = val;
            }};
            ($flag: ident, $op: tt) => {{ read_bit_func!($flag, $op, false) }};
        }
        macro_rules! branch_d_if_bit_eq {
            ($val: expr) => {{
                let bit = opcode >> 5;
                let addr = self.d(bus);
                let val = bus.read(addr as usize);
                self.read_and_branch_if((val >> bit) & 0x01 == $val, bus);
            }};
        }
        macro_rules! branch_on_flag {
            ($flag: ident, $val: expr) => {{
                self.read_and_branch_if(u8::from(self.psw.$flag) == $val, bus);
            }};
        }
        macro_rules! cbne {
            ($addr: ident) => {{
                let addr = self.$addr(bus);
                let value = bus.read(addr as usize);
                self.read_and_branch_if(self.a != value, bus);
            }};
        }
        macro_rules! pop_reg {
            () => {{
                bus.read(self.pc as usize);
                bus.read(0x100 + self.sp as usize);
                self.pull_from_stack_u8(bus)
            }};
        }
        macro_rules! push_reg {
            ($r: expr) => {{
                bus.read(self.pc as usize);
                self.push_to_stack_u8($r, bus);
                bus.read(0x100 + self.sp as usize);
            }};
        }
        // When the bit location is in the top 3 bits of the opcode
        macro_rules! opcode_bit_func {
            ($addr: ident) => {{
                let bit = opcode >> 5;
                let addr = self.$addr(bus);
                let val = bus.read(addr as usize);
                (bit, addr, val)
            }};
        }
        // When the bit location is in the top 3 bits of the address
        macro_rules! addr_bit_func {
            ($addr: ident) => {{
                let addr = self.$addr(bus);
                let bit = addr >> 13;
                let addr = addr & 0x1FFF;
                let val = bus.read(addr as usize);
                (bit, addr, val)
            }};
        }
        macro_rules! inc {
            ($reg: ident) => {{
                bus.io();
                self.$reg = self.inc(self.$reg);
            }};
        }
        macro_rules! ya_d {
            ($op: ident) => {{
                {
                    // Address low high
                    let [al, ah] = self.dw(bus);
                    let l = bus.read(al);
                    bus.read(al);
                    let h = bus.read(ah);
                    self.a = self.$op(self.a, l);
                    self.y = self.$op(self.y, h);
                    self.set_nz_16le(self.a, self.y);
                }
            }};
        }
        match opcode {
            ADC_A_ABS => a_abs!(adc),
            ADC_A_ABSX => a_absx!(adc),
            ADC_A_ABSY => a_absy!(adc),
            ADC_A_D => a_d!(adc),
            ADC_A_DX => a_dx!(adc),
            ADC_A_IDX => a_idx!(adc),
            ADC_A_IDY => a_idy!(adc),
            ADC_A_IX => a_ix!(adc),
            ADC_A_IMM => a_imm!(adc),
            ADC_IX_IY => ix_iy!(adc),
            ADC_D_D => d_d!(adc),
            ADC_D_IMM => d_imm!(adc),
            ADDW_YA_D => {
                self.psw.c = false;
                ya_d!(adc)
            }
            AND_IX_IY => ix_iy!(and),
            AND_A_IMM => a_imm!(and),
            AND_A_IX => a_ix!(and),
            AND_A_IDY => a_idy!(and),
            AND_A_IDX => a_idx!(and),
            AND_A_D => a_d!(and),
            AND_A_DX => a_dx!(and),
            AND_A_ABS => a_abs!(and),
            AND_A_ABSX => a_absx!(and),
            AND_A_ABSY => a_absy!(and),
            AND_D_D => d_d!(and),
            AND_D_IMM => d_imm!(and),
            AND1_C_NMB => read_bit_func!(c, &, true),
            AND1_C_MB => read_bit_func!(c, &),
            ASL_A => a!(asl),
            ASL_D => d!(asl),
            ASL_DX => dx!(asl),
            ASL_ABS => abs!(asl),
            // BBS
            opcode if opcode & 0x1F == BBS_D_R_MASK => branch_d_if_bit_eq!(1),
            // BBC
            opcode if opcode & 0x1F == BBC_D_R_MASK => branch_d_if_bit_eq!(0),
            BCC_R => branch_on_flag!(c, 0),
            BCS_R => branch_on_flag!(c, 1),
            BEQ_R => branch_on_flag!(z, 1),
            BNE_R => branch_on_flag!(z, 0),
            BMI_R => branch_on_flag!(n, 1),
            BPL_R => branch_on_flag!(n, 0),
            BVC_R => branch_on_flag!(v, 0),
            BVS_R => branch_on_flag!(v, 1),
            BRA_R => self.branch_imm(bus),
            BRK => {
                bus.read(self.pc as usize);
                self.push_to_stack_u16(self.pc, bus);
                self.push_to_stack_u8(self.psw.to_byte(), bus);
                // IO cycle
                bus.read(self.sp as usize + 0x100);
                self.psw.b = true;
                self.psw.i = false;
                self.pc = u16::from_le_bytes([bus.read(0xFFDE), bus.read(0xFFDF)]);
            }
            CALL_ABS => {
                let addr = self.abs(bus);
                self.call(addr as u16, bus);
                // IO
                bus.read(0x100 + self.sp as usize);
            }
            CBNE_DX_R => cbne!(dx),
            CBNE_D_R => cbne!(d),
            opcode if opcode & 0x1F == CLR1_D => {
                let (bit, addr, val) = opcode_bit_func!(d);
                let val = val & !(0x01 << bit);
                bus.write(addr as usize, val);
            }
            CLRC => implied!(self.psw.c = false),
            CLRP => implied!(self.psw.p = false),
            CLRV => implied!({
                self.psw.v = false;
                self.psw.h = false;
            }),
            CMP_A_IMM => a_imm!(cmp),
            CMP_A_IX => a_ix!(cmp),
            CMP_A_IDY => a_idy!(cmp),
            CMP_A_IDX => a_idx!(cmp),
            CMP_A_D => a_d!(cmp),
            CMP_A_DX => a_dx!(cmp),
            CMP_A_ABS => a_abs!(cmp),
            CMP_A_ABSX => a_absx!(cmp),
            CMP_A_ABSY => a_absy!(cmp),
            CMP_IX_IY => ix_iy!(cmp),
            CMP_D_D => d_d!(cmp),
            CMP_D_IMM => read_from_mem!(d, imm, cmp),
            CMP_X_IMM => x_imm!(cmp),
            CMP_X_D => x_d!(cmp),
            CMP_X_ABS => x_abs!(cmp),
            CMP_Y_IMM => y_imm!(cmp),
            CMP_Y_D => y_d!(cmp),
            CMP_Y_ABS => y_abs!(cmp),
            CMPW_YA_D => {
                let [al, ah] = self.dw(bus);
                let l = bus.read(al);
                let h = bus.read(ah);
                self.cmpw(
                    u16::from_le_bytes([self.a, self.y]),
                    u16::from_le_bytes([l, h]),
                );
            }
            DAA_A => implied!({
                bus.read(self.pc as usize);
                if self.psw.c || self.a > 0x99 {
                    self.a = self.a.wrapping_add(0x60);
                    self.psw.c = true;
                }
                if self.psw.h || (self.a & 0x0F) > 0x09 {
                    self.a = self.a.wrapping_add(0x06);
                }
                self.set_nz(self.a);
            }),
            DAS_A => implied!({
                bus.read(self.pc as usize);
                if !self.psw.c || self.a > 0x99 {
                    self.a = self.a.wrapping_sub(0x60);
                    self.psw.c = false;
                }
                if !self.psw.h || (self.a & 0x0F) > 0x09 {
                    self.a = self.a.wrapping_sub(0x06)
                }
                self.set_nz(self.a);
            }),
            DBNZ_Y_R => {
                self.y = self.y.wrapping_sub(1);
                self.read_and_branch_if(self.y != 0, bus);
            }
            DBNZ_D_R => {
                let addr = self.d(bus);
                let val = bus.read(addr as usize).wrapping_sub(1);
                bus.write(addr as usize, val);
                self.read_and_branch_if(val != 0, bus);
            }
            DEC_A => a!(dec),
            DEC_X => implied!(self.x = self.dec(self.x)),
            DEC_Y => implied!(self.y = self.dec(self.y)),
            DEC_D => d!(dec),
            DEC_DX => dx!(dec),
            DEC_ABS => abs!(dec),
            DECW_D => {
                let [al, ah] = self.dw(bus);
                let l = bus.read(al);
                let mut h = bus.read(ah);
                let (l, c) = l.overflowing_sub(1);
                bus.write(al, l);
                if c {
                    h = h.wrapping_sub(1);
                    self.psw.z = false;
                }
                bus.write(ah, h);
                self.psw.z = l == 0 && h == 0;
                self.psw.n = (h & 0x80) != 0;
            }
            DI => implied!({
                bus.read(self.pc as usize);
                self.psw.i = false;
            }),
            DIV_YA_X => {
                self.psw.h = (self.x & 0x0F) <= (self.y & 0x0F);
                (0..11).for_each(|_| bus.io());
                let ya = ya!() as u32;
                let x = self.x as u32;
                let (q, r) = if (self.y as u32) < (x << 1) {
                    (ya / x, ya % x)
                } else {
                    (
                        (255 - ((ya - (x << 9)) / (256 - x))),
                        (x + (ya - (x << 9)) % (256 - x)),
                    )
                };
                self.psw.v = if self.x == 0 {
                    true
                } else {
                    ya!() / self.x as u16 > 0xFF
                };
                self.a = (q & 0xFF) as u8;
                self.y = (r & 0xFF) as u8;
                self.set_nz(self.a);
            }
            EI => implied!({
                bus.read(self.pc as usize);
                self.psw.i = true;
            }),
            EOR_IX_IY => ix_iy!(eor),
            EOR_A_IMM => a_imm!(eor),
            EOR_A_IX => a_ix!(eor),
            EOR_A_IDY => a_idy!(eor),
            EOR_A_IDX => a_idx!(eor),
            EOR_A_D => a_d!(eor),
            EOR_A_DX => a_dx!(eor),
            EOR_A_ABS => a_abs!(eor),
            EOR_A_ABSX => a_absx!(eor),
            EOR_A_ABSY => a_absy!(eor),
            EOR_D_D => d_d!(eor),
            EOR_D_IMM => d_imm!(eor),
            EOR1_C_MB => {
                let (bit, addr, val) = addr_bit_func!(abs);
                self.psw.c ^= ((val >> bit) & 0x01) != 0;
                bus.read(addr);
            }
            INC_A => a!(inc),
            INC_X => inc!(x),
            INC_Y => inc!(y),
            INC_D => d!(inc),
            INC_DX => dx!(inc),
            INC_ABS => abs!(inc),
            INCW_D => {
                let [al, ah] = self.dw(bus);
                let l = bus.read(al);
                let h = bus.read(ah);
                let (l, c) = l.overflowing_add(1);
                bus.write(al, l);
                let h = h.wrapping_add(u8::from(c));
                bus.write(ah, h);
                self.set_nz_16le(l, h);
            }
            JMP_IAX => {
                let addr = self.absx(bus);
                let addr = self.read_u16(addr, bus);
                self.pc = addr;
            }
            JMP_ABS => {
                self.pc = self.abs(bus) as u16;
            }
            LSR_A => a!(lsr),
            LSR_D => d!(lsr),
            LSR_DX => dx!(lsr),
            LSR_ABS => abs!(lsr),
            MOV_IX_A => ix_a!(mov_no_flags),
            MOV_IDY_A => idy_a!(mov_no_flags),
            MOV_IDX_A => idx_a!(mov_no_flags),
            MOV_DX_A => dx_a!(mov_no_flags),
            MOV_DX_Y => dx_y!(mov_no_flags),
            MOV_DY_X => dy_x!(mov_no_flags),
            MOV_D_A => d_a!(mov_no_flags),
            MOV_D_X => d_x!(mov_no_flags),
            MOV_D_Y => d_y!(mov_no_flags),
            MOV_ABSX_A => absx_a!(mov_no_flags),
            MOV_ABSY_A => absy_a!(mov_no_flags),
            MOV_ABS_A => abs_a!(mov_no_flags),
            MOV_ABS_X => abs_x!(mov_no_flags),
            MOV_ABS_Y => abs_y!(mov_no_flags),
            MOV_A_IMM => a_imm!(mov),
            MOV_A_IX => a_ix!(mov),
            MOV_A_IDY => a_idy!(mov),
            MOV_A_IDX => a_idx!(mov),
            MOV_A_D => a_d!(mov),
            MOV_A_DX => a_dx!(mov),
            MOV_A_ABS => a_abs!(mov),
            MOV_A_ABSX => a_absx!(mov),
            MOV_A_ABSY => a_absy!(mov),
            MOV_X_IMM => x_imm!(mov),
            MOV_X_D => x_d!(mov),
            MOV_X_DY => x_dy!(mov),
            MOV_X_ABS => x_abs!(mov),
            MOV_Y_IMM => y_imm!(mov),
            MOV_Y_D => y_d!(mov),
            MOV_Y_DX => y_dx!(mov),
            MOV_Y_ABS => y_abs!(mov),
            MOV_A_X => trans_reg!(a, x),
            MOV_A_Y => trans_reg!(a, y),
            MOV_SP_X => {
                bus.read(self.pc as usize);
                // No flags set
                self.sp = self.x;
            }
            MOV_X_A => trans_reg!(x, a),
            MOV_X_SP => trans_reg!(x, sp),
            MOV_A_XINC => implied!({
                let addr = self.ix(bus);
                let value = bus.read(addr);
                self.a = value;
                self.set_nz(value);
                self.x = self.x.wrapping_add(1);
                bus.write(addr, value);
            }),
            MOV_XINC_A => implied!({
                let addr = self.ix(bus);
                bus.read(addr);
                self.x = self.x.wrapping_add(1);
                bus.write(addr, self.a);
            }),
            MOV_Y_A => trans_reg!(y, a),
            MOV_D_D => {
                // Custom implementation for MOV (doesn't read from DEST)
                let src_addr = self.d(bus);
                let val = bus.read(src_addr);
                let dest_addr = self.d(bus);
                bus.write(dest_addr, val);
            }
            MOV_D_IMM => d_imm!(mov_no_flags),
            MOV1_C_MB => {
                let (bit, _addr, val) = addr_bit_func!(abs);
                self.psw.c = (val & (0x01 << bit)) != 0;
            }
            MOV1_MB_C => {
                let (bit, addr, val) = addr_bit_func!(abs);
                let mask = 1 << bit;
                let val = if self.psw.c { val | mask } else { val & !mask };
                // IO cycle
                bus.read(addr as usize);
                bus.write(addr as usize, val);
            }
            MOVW_D_YA => {
                let [al, ah] = self.dw(bus);
                bus.write(al, self.a);
                bus.write(ah, self.y);
            }
            MOVW_YA_D => ya_d!(mov),
            MUL_YA => {
                let res = self.y as u16 * self.a as u16;
                self.a = (res & 0xFF) as u8;
                self.y = (res >> 8) as u8;
                // IO cycles
                (0..8).for_each(|_| {
                    bus.read(self.pc as usize);
                });
                // Only uses Y for flags (i guess)
                self.set_nz(self.y);
            }
            NOP => {
                // IO
                bus.read(self.pc as usize);
            }
            NOT1_MB => {
                let (bit, addr, val) = addr_bit_func!(abs);
                let val = val ^ (0x01 << bit);
                bus.write(addr as usize, val);
            }
            NOTC => {
                // IO cycles
                bus.read(self.pc as usize);
                bus.read(self.pc as usize);
                self.psw.c = !self.psw.c
            }
            OR_IX_IY => ix_iy!(or),
            OR_A_IMM => a_imm!(or),
            OR_A_IX => a_ix!(or),
            OR_A_IDY => a_idy!(or),
            OR_A_IDX => a_idx!(or),
            OR_A_D => a_d!(or),
            OR_A_DX => a_dx!(or),
            OR_A_ABS => a_abs!(or),
            OR_A_ABSX => a_absx!(or),
            OR_A_ABSY => a_absy!(or),
            OR_D_D => d_d!(or),
            OR_D_IMM => d_imm!(or),
            OR1_C_MB => {
                let (bit, addr, val) = addr_bit_func!(abs);
                self.psw.c |= (val & (0x01 << bit)) != 0;
                bus.read(addr);
            }
            OR1_C_NMB => {
                let (bit, addr, val) = addr_bit_func!(abs);
                self.psw.c |= !((val & (0x01 << bit)) != 0);
                bus.read(addr);
            }
            PCALL => {
                let addr = self.imm(bus);
                self.call(0xFF00 + bus.read(addr as usize) as u16, bus);
            }
            POP_A => self.a = pop_reg!(),
            POP_X => self.x = pop_reg!(),
            POP_Y => self.y = pop_reg!(),
            PUSH_A => push_reg!(self.a),
            PUSH_X => push_reg!(self.x),
            PUSH_Y => push_reg!(self.y),
            PUSH_PSW => push_reg!(self.psw.to_byte()),
            POP_PSW => self.psw = ProgramStatusWord::from_byte(pop_reg!()),
            RET => {
                // IO
                bus.read(self.pc as usize);
                bus.read(0x100 + self.sp as usize);
                self.pc = self.pull_from_stack_u16(bus)
            }
            RETI => {
                // IO
                bus.read(self.pc as usize);
                bus.read(0x100 + self.sp as usize);
                self.psw = ProgramStatusWord::from_byte(self.pull_from_stack_u8(bus));
                self.pc = self.pull_from_stack_u16(bus);
            }
            ROL_A => a!(rol),
            ROL_D => d!(rol),
            ROL_DX => dx!(rol),
            ROL_ABS => abs!(rol),
            ROR_A => a!(ror),
            ROR_D => d!(ror),
            ROR_DX => dx!(ror),
            ROR_ABS => abs!(ror),
            SBC_IX_IY => ix_iy!(sbc),
            SBC_A_IMM => a_imm!(sbc),
            SBC_A_IX => a_ix!(sbc),
            SBC_A_IDY => a_idy!(sbc),
            SBC_A_IDX => a_idx!(sbc),
            SBC_A_D => a_d!(sbc),
            SBC_A_DX => a_dx!(sbc),
            SBC_A_ABS => a_abs!(sbc),
            SBC_A_ABSX => a_absx!(sbc),
            SBC_A_ABSY => a_absy!(sbc),
            SBC_D_D => d_d!(sbc),
            SBC_D_IMM => d_imm!(sbc),
            SLEEP | STOP => {
                self.is_halted = true;
            }
            SUBW_YA_D => {
                self.psw.c = true;
                ya_d!(sbc)
            }
            opcode if opcode & 0x1F == SET1_MASK => {
                let (bit, addr, val) = opcode_bit_func!(d);
                let val = val | (0x01 << bit);
                bus.write(addr as usize, val);
            }
            SETC => implied!(self.psw.c = true),
            SETP => implied!(self.psw.p = true),
            opcode if opcode & 0x0F == TCALL_MASK => {
                bus.read(self.pc as usize);
                let offset = opcode >> 4;
                let addr = self.read_u16(0xFFDE - 2 * offset as usize, bus);
                self.call(addr, bus);
            }
            TCLR1_ABS => tabs!(tclr),
            TSET1_ABS => tabs!(tset),
            XCN_A => {
                (0..4).for_each(|_| {
                    bus.read(self.pc as usize);
                });
                self.a = self.a.rotate_left(4);
                self.set_nz(self.a);
            }
            _ => panic!("Unimplemented SPC700 opcode: {:2X}", opcode),
        }
    }
    pub fn reset(&mut self) {
        self.pc = 0xFFC0;
        self.psw = ProgramStatusWord::default();
        self.is_halted = false;
    }
}

impl Default for Processor {
    fn default() -> Self {
        Processor {
            a: 0,
            x: 0,
            y: 0,
            sp: 0,
            pc: 0xFFC0,
            psw: ProgramStatusWord::default(),
            is_halted: false,
        }
    }
}
