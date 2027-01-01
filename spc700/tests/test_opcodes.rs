use std::path::{Path, PathBuf};

use serde::Deserialize;
use spc700::{HasAddressBus, Processor, ProgramStatusWord};

struct Mem {
    ram: [u8; 0x10000],
    log: Vec<(usize, u8, bool)>,
}

/// Processor state read from the test file
#[derive(Deserialize, Clone)]
struct ProcessorState {
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub sp: u8,
    pub pc: u16,
    pub psw: u8,
    // Second value is actually a u8
    pub ram: Vec<[usize; 2]>,
}
impl From<ProcessorState> for Processor {
    fn from(value: ProcessorState) -> Self {
        Processor {
            a: value.a,
            x: value.x,
            y: value.y,
            sp: value.sp,
            pc: value.pc,
            psw: ProgramStatusWord::from_byte(value.psw),
            is_halted: false,
        }
    }
}
/// Test data read from the test file
#[derive(Deserialize, Clone)]
struct TestData {
    pub name: String,
    #[serde(rename = "initial")]
    pub initial_state: ProcessorState,
    #[serde(rename = "final")]
    pub final_state: ProcessorState,
}

impl HasAddressBus for Mem {
    fn io(&mut self) {}
    fn read(&mut self, address: usize) -> u8 {
        let value = self.ram[address];
        println!("READ {:04X} {:02X}", address, value);
        value
    }
    fn write(&mut self, address: usize, value: u8) {
        println!("WRITE {:04X} {:02X}", address, value);
        self.ram[address] = value;
    }
}

#[test]
fn test_opcodes() -> Result<(), Box<dyn std::error::Error>> {
    let mut success_count: usize = 0;
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    println!("{:?}", path);
    path.push("tests/single_step_tests_spc700/v1/");
    println!("{:?}", path);
    for file in std::fs::read_dir(path)? {
        let file_path = file?.path();
        if !file_path.extension().is_some_and(|e| e == "json") {
            continue;
        }
        println!("{:?}", file_path);
        let datas: Vec<TestData> =
            serde_json::from_str(std::fs::read_to_string(file_path)?.as_str())?;
        for data in datas.into_iter() {
            // Load memory
            let mut mem = Mem {
                ram: [0; 0x10000],
                log: Vec::new(),
            };
            data.initial_state.ram.iter().for_each(|[addr, value]| {
                println!("INITIAL RAM {:04X} {:02X}", addr, value);
                mem.ram[*addr] = *value as u8;
            });
            // Load Processor
            let mut p = Processor::from(data.initial_state);
            let initial_p = p.clone();
            // Step
            p.step(&mut mem);
            // Load final state
            let final_p = Processor::from(data.final_state);
            assert!(
                p == final_p,
                "Failed test {}: Processor state did not match\ninitial:  {}\nexpected: {}\nactual:   {}\nsucceeded: {}",
                data.name,
                initial_p,
                final_p,
                p,
                success_count
            );
            success_count += 1;
        }
    }
    Ok(())
}
