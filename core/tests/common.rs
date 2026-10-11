#[macro_export]
macro_rules! rom_test {
    ($name: expr, $file: expr) => {
        rom_test! {$name, $file, 60 * 1}
    };
    ($name: expr, $file: expr, $num_frames: expr) => {
        paste! {
            #[test]
            fn [<test_$name>] () {
                let mut c = Console::with_cartridge(include_bytes!($file));
                (0..($num_frames)).for_each(|_| {
                    loop {
                        let v = c.ppu().is_in_vblank();
                        c.advance_instructions(1);
                        if !v && c.ppu().is_in_vblank() {
                            break;
                        }
                    }
                });
                // Write output to BMP image
                const W: u32 = super_yane::ppu::SCREEN_RESOLUTION[0] as u32;
                const H: u32 = super_yane::ppu::SCREEN_HEIGHT_NORMAL as u32;
                let image = image::ImageBuffer::from_fn(W, H, |x, y|
                    image::Rgb::from(c.ppu().screen_data_rgb()[(x + W * y) as usize]));
                let mut path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
                path.push("tests/screenshots");
                let file_name = std::path::Path::new($file).file_name().map(|f| f.to_str()).flatten().unwrap();
                let file_name = format!("{}.png", file_name);
                path.push(file_name);
                image.save_with_format(path, image::ImageFormat::Png).unwrap();
                // Asset against snapshot
                assert_binary_snapshot!(
                    ".bin",
                    c
                        .ppu()
                        .screen_data_rgb()
                        .as_flattened()
                        .to_vec()
                );
            }
        }
    };
}

#[macro_export]
macro_rules! cpu_rom_test {
    ($name: expr) => {
        cpu_rom_test! {$name, 60 * 1}
    };
    ($name: expr, $num_frame: expr) => {
        rom_test! {$name, concat!("./roms/CPU", stringify!([<$name:upper>]), ".sfc"), $num_frame}
    };
}
#[macro_export]
macro_rules! spc_rom_test {
    ($name: expr) => {
        spc_rom_test! {$name, 60 * 30}
    };
    ($name: expr, $num_frame: expr) => {
        rom_test! {$name, concat!("./roms/SPC700", stringify!([<$name:upper>]), ".sfc"), $num_frame}
    };
}
