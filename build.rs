//! Compiles the WGSL shader to SPIR-V with naga, so building needs no shader compiler.

use std::path::PathBuf;

fn main() {
    let src_path = "shaders/ui.wgsl";
    println!("cargo:rerun-if-changed={src_path}");
    let source = std::fs::read_to_string(src_path).expect("read the shader");
    let module = match naga::front::wgsl::parse_str(&source) {
        Ok(module) => module,
        Err(err) => panic!("{}", err.emit_to_string(&source)),
    };
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::IMMEDIATES)
        .validate(&module)
        .unwrap_or_else(|err| panic!("{}", err.emit_to_string(&source)));
    // Not ADJUST_COORDINATE_SPACE: the shader already speaks Vulkan's clip space (y down), and
    // naga's flip for WebGPU's would turn every frame upside down.
    let mut options = naga::back::spv::Options { lang_version: (1, 3), ..Default::default() };
    options.flags.remove(naga::back::spv::WriterFlags::ADJUST_COORDINATE_SPACE);
    let words = naga::back::spv::write_vec(&module, &info, &options, None).expect("write SPIR-V");
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("ui.spv");
    std::fs::write(out, bytes).expect("write the SPIR-V");
}
