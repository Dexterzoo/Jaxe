//! Offline check with a local created-shaders.bin. No game data is shipped.
#![cfg(all(windows, feature = "host"))]

use jaxe_shader::emit::{
    self,
    host::{Host, stub_vs},
    validator::Validator,
};
use std::{collections::HashMap, fs, process::Command};

const ALPHA: [&str; 9] = [
    "f1406e86aae17e7e",
    "0fbc5c91bdab02d2",
    "59b1ba494f18c894",
    "b37565055f2f7d3b",
    "c5d4ff74b695d1f2",
    "35dff73759428365",
    "43fc2af1f70920f1",
    "c10e7d95d8266d2a",
    "b8ca32a6899b87fb",
];
const FALLBACK: [&str; 3] = ["4bb6ceeea27c569d", "617abdf6d571589a", "cf6a7269ef722b15"];
const LOADING: [(&str, &str); 3] = [
    ("b33a788ba3adc9bf", "7b5e713a559fc728"),
    ("c6181160bd6502cd", "2cbe6dcb808ceb68"),
    ("c6a7e6643a363179", "467477a19ec4864e"),
];
const COMPUTE: [&str; 4] = [
    "3e28ebd6128bd351",
    "3e7c51f5a390d0f0",
    "0a5ecfee6b79e13b",
    "5cf00dc39042edaf",
];

fn dump(dxil: &[u8]) -> String {
    let path = std::env::temp_dir().join(format!("jaxe-live-{}.dxil", std::process::id()));
    fs::write(&path, dxil).unwrap();
    let result = Command::new("dxc").arg("-dumpbin").arg(&path).output();
    fs::remove_file(path).unwrap();
    let result = result.unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout).unwrap()
}

#[test]
#[ignore = "requires JAXE_TEST_SHADER_CACHE, DXC, DXIL validator and a D3D12 device"]
fn rx6000_live_views_reach_the_driver() {
    let cache = fs::read(std::env::var_os("JAXE_TEST_SHADER_CACHE").unwrap()).unwrap();
    let mut records = cache.strip_prefix(b"VICPSHD1").unwrap();
    let mut samples = HashMap::new();
    while let Some((size, rest)) = records.split_first_chunk::<4>() {
        let (input, tail) = rest.split_at(u32::from_le_bytes(*size) as usize);
        records = tail;
        let hash = blake3::hash(input).to_hex();
        let id = &hash[..16];
        if ALPHA.contains(&id)
            || FALLBACK.contains(&id)
            || COMPUTE.contains(&id)
            || id == "012a82c089afd62f"
            || LOADING.iter().any(|&(vs, ps)| vs == id || ps == id)
        {
            samples.insert(id.to_owned(), input);
        }
    }
    emit::set_host_amd(true);
    emit::set_host_rdna(true);
    emit::set_host_rdna2(true);
    emit::set_host_rx6000(true);
    emit::set_host_max_wave(64);
    emit::set_host_native_16bit(true);
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    let host = Host::new().unwrap();
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    let mut translate = |id: &str| {
        let shader = emit::translate(samples[id]).unwrap();
        validator.validate(&mut shader.dxil.clone()).unwrap();
        shader
    };
    // A forced profile on another adapter must not activate the RX 6000 path.
    emit::set_host_rx6000(false);
    assert!(!emit::guard_pixel_lanes());
    let control = translate("012a82c089afd62f");
    let prior = translate(ALPHA[0]);
    emit::set_host_rx6000(true);
    assert!(emit::guard_pixel_lanes());
    assert_ne!(prior.dxil, translate(ALPHA[0]).dxil);
    for ps in FALLBACK {
        let shader = translate(ps);
        assert!(emit::live_quads_fell_back().is_some(), "{ps}");
        host.pipeline(&stub_vs(&shader).unwrap(), &shader).unwrap();
    }
    for ps in ALPHA {
        let shader = translate(ps);
        assert!(emit::live_quads_fell_back().is_none(), "{ps}");
        let asm = dump(&shader.dxil);
        assert!(asm.contains("call i32 @dx.op.waveReadLaneAt.i32"), "{ps}");
        assert!(asm.contains("call i1 @dx.op.isHelperLane"), "{ps}");
        assert!(asm.contains("call void @dx.op.discard"), "{ps}");
        if ALPHA[..2].contains(&ps) {
            let (before, after) = asm.split_once("call void @dx.op.discard").unwrap();
            assert_eq!(
                before.matches("call i32 @dx.op.quadReadLaneAt").count(),
                4,
                "{ps}"
            );
            let (mask, _) = after.split_once("call i32 @dx.op.waveReadLaneAt").unwrap();
            assert!(mask.contains("call i1 @dx.op.isHelperLane"), "{ps}");
            assert!(mask.contains("@dx.op.waveActiveBallot"), "{ps}");
        }
        host.pipeline(&stub_vs(&shader).unwrap(), &shader).unwrap();
    }
    for (vs, ps) in LOADING {
        let shader = translate(ps);
        let asm = dump(&shader.dxil);
        assert!(
            !asm.contains("dx.op.isHelperLane") && !asm.contains("dx.op.discard"),
            "{ps}"
        );
        assert!(asm.contains("call i32 @dx.op.waveReadLaneAt.i32"), "{ps}");
        host.pipeline(&translate(vs), &shader).unwrap();
    }
    let plain = translate("012a82c089afd62f");
    assert_eq!(plain.dxil, control.dxil);
    let asm = dump(&plain.dxil);
    assert!(!asm.contains("dx.op.isHelperLane") && !asm.contains("dx.op.discard"));
    host.pipeline(&stub_vs(&plain).unwrap(), &plain).unwrap();
    for cs in COMPUTE {
        let shader = translate(cs);
        let asm = dump(&shader.dxil);
        assert!(
            !asm.contains("dx.op.isHelperLane") && !asm.contains("dx.op.discard"),
            "{cs}"
        );
        let mut dynamic = 0;
        for line in asm
            .lines()
            .filter(|l| l.contains("@dx.op.createHandleFromHeap(i32 218, i32 %"))
        {
            assert!(line.contains("i1 true)"), "{cs}: {line}");
            dynamic += 1;
        }
        assert!(dynamic > 0);
        host.compute_pipeline(&shader).unwrap();
    }
}
