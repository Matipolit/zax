//! Checks that `shaders/ui.spv`, which the crate includes, was compiled from `shaders/ui.wgsl` as
//! it is now. The SPIR-V is compiled ahead of time and kept in the repository, so a build
//! compiles no shader compiler: naga and what it pulls in were a sixth of a clean build.
//!
//! After changing the WGSL, build once with `--features shaders`: that compiles it with naga
//! and rewrites `shaders/ui.spv` and the hash of the WGSL it came from.

const WGSL: &str = "shaders/ui.wgsl";
#[cfg(feature = "shaders")]
const SPV: &str = "shaders/ui.spv";
const STAMP: &str = "shaders/ui.spv.wgsl-hash";

fn main() {
    println!("cargo:rerun-if-changed={WGSL}");
    println!("cargo:rerun-if-changed={STAMP}");
    let source = std::fs::read_to_string(WGSL).expect("read the shader");
    let hash = format!("{:016x}\n", fnv1a(source.as_bytes()));
    #[cfg(feature = "shaders")]
    compile(&source, &hash);
    if std::fs::read_to_string(STAMP).ok().as_deref() != Some(hash.as_str()) {
        panic!("{WGSL} changed since shaders/ui.spv was compiled from it: build once with `--features shaders` to compile it again");
    }
}

/// FNV-1a, 64 bits: stable across Rust versions, unlike std's hasher.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

/// Compiles the WGSL to SPIR-V with naga and writes it, with the WGSL's hash, into `shaders/`.
#[cfg(feature = "shaders")]
fn compile(source: &str, hash: &str) {
    let module = match naga::front::wgsl::parse_str(source) {
        Ok(module) => module,
        Err(err) => panic!("{}", err.emit_to_string(source)),
    };
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::IMMEDIATES)
        .validate(&module)
        .unwrap_or_else(|err| panic!("{}", err.emit_to_string(source)));
    // Not ADJUST_COORDINATE_SPACE: the shader already speaks Vulkan's clip space (y down), and
    // naga's flip for WebGPU's would turn every frame upside down. Not DEBUG, which naga's default
    // adds when this script is built with debug assertions: the output is the same whichever
    // profile builds it, and the same as release builds embedded when this ran on every build.
    let mut options = naga::back::spv::Options { lang_version: (1, 3), ..Default::default() };
    options.flags.remove(naga::back::spv::WriterFlags::ADJUST_COORDINATE_SPACE | naga::back::spv::WriterFlags::DEBUG);
    let words = naga::back::spv::write_vec(&module, &info, &options, None).expect("write SPIR-V");
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    // Written only when different: a write would make the next build run this again.
    write_if_changed(SPV, &bytes);
    write_if_changed(STAMP, hash.as_bytes());
}

#[cfg(feature = "shaders")]
fn write_if_changed(path: &str, bytes: &[u8]) {
    if std::fs::read(path).ok().as_deref() != Some(bytes) {
        std::fs::write(path, bytes).unwrap_or_else(|err| panic!("write {path}: {err}"));
    }
}
