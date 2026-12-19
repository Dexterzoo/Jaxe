//! Exercise the six oversized output layouts with matching pixel shaders.
//! Use a private created-shaders.bin, never a title asset checked into Git.
#![cfg(all(windows, feature = "host"))]

use jaxe_shader::emit::{self, host::Host, validator::Validator};
use jaxe_shader::{Container, FourCC};
use std::collections::HashMap;

fn counts(dxil: &[u8]) -> [u8; 4] {
    let c = Container::parse(dxil).unwrap();
    c.part(FourCC::PSV0).unwrap().data[16..20]
        .try_into()
        .unwrap()
}

#[test]
#[ignore = "requires JAXE_TEST_SHADER_CACHE, DXIL validator and a D3D12 mesh shader device"]
fn wide_mesh_outputs_validate_and_link_without_losing_vertices() {
    let pairs = [
        ("72da0ba1efaec1e0", "f337b57e3bff37d6"),
        ("2475023fb5517763", "fbea37db116d7554"),
        ("df0816d7d5f1f1a2", "566d495fd1b1fbd6"),
        ("7984977f257b22a1", "f02a614d42acda00"),
        ("ba7d59cbdc728d60", "9a983320ff30370d"),
        ("5fd6ab0653f0f0b7", "2961e769455ec832"),
    ];
    let data = std::fs::read(std::env::var_os("JAXE_TEST_SHADER_CACHE").unwrap()).unwrap();
    let mut records = data.strip_prefix(b"VICPSHD1").unwrap();
    let mut samples = HashMap::new();
    while let Some((size, rest)) = records.split_first_chunk::<4>() {
        let (input, tail) = rest.split_at(u32::from_le_bytes(*size) as usize);
        records = tail;
        let key = blake3::hash(input).to_hex();
        let id = &key[..16];
        if pairs.iter().any(|&(ms, ps)| id == ms || id == ps) {
            samples.insert(id.to_owned(), input);
        }
    }

    emit::set_host_amd(true);
    emit::set_host_rdna(true);
    emit::set_host_max_wave(64);
    emit::set_host_native_16bit(true);
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    let host = Host::new().unwrap();
    for (mesh, pixel) in pairs {
        let mut ms = emit::translate(samples[mesh]).unwrap();
        let mut ps = emit::translate(samples[pixel]).unwrap();
        assert_eq!(counts(&ms.dxil), counts(samples[mesh]), "{mesh}");
        validator
            .validate(&mut ms.dxil)
            .unwrap_or_else(|e| panic!("{mesh}: {e}"));
        validator
            .validate(&mut ps.dxil)
            .unwrap_or_else(|e| panic!("{pixel}: {e}"));
        host.mesh_pipeline(&ms, &ps)
            .unwrap_or_else(|e| panic!("{mesh} / {pixel}: {e}"));
    }
}
