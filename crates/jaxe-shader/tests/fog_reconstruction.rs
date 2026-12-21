//! Private DXBC samples, never committed. Run with --features host on a D3D12 device.
#![cfg(all(windows, feature = "host"))]

use jaxe_shader::emit::{self, host::Host, validator::Validator};
use jaxe_shader::{Container, FourCC};
use std::{fs, path::PathBuf, process::Command};

#[test]
#[ignore = "requires JAXE_TEST_CONTAINERS, DXC, DXIL validator and a D3D12 device"]
fn fog_changes_only_history_and_the_packed_coordinate_view() {
    let dir = PathBuf::from(std::env::var_os("JAXE_TEST_CONTAINERS").unwrap());
    let mode = std::env::var("JAXE_FOG_FIX");
    let mode = mode.as_deref().unwrap_or("1").trim();
    let amd = std::env::var("JAXE_TEST_VENDOR").as_deref() == Ok("amd");
    let history = matches!(mode, "history" | "1");
    let coords = amd && matches!(mode, "coords" | "1");
    emit::set_host_amd(amd);
    emit::set_host_rdna(amd);
    emit::set_host_max_wave(if amd { 64 } else { 32 });
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    let host = Host::new().unwrap();
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    for (id, dword, weight) in [
        ("982f3cccd5c04294", 8, 0x26f0),
        ("d9978c76c746d809", 8, 0x2b44),
        ("022eb4531da1421b", 24, 0),
        ("e1a4af1d3785a7ab", 0, 0x2b54), // Unclassified High.
        ("db967f7b25eba39a", 0, 0x2b54), // Unclassified Low.
        ("690e2883f9dd25d8", 0, 0),      // Ray classification.
        ("6697dff15287e544", 0, 0),      // Local light gather.
    ] {
        let input = fs::read(dir.join(format!("{id}.dxbc"))).unwrap();
        assert_eq!(&blake3::hash(&input).to_hex()[..16], id);
        let c = Container::parse(&input).unwrap();
        let native = jaxe_shader::native_programs(c.part(FourCC::DXIL).unwrap().data).unwrap();
        let p = &native[0];
        if weight != 0 {
            let patched = p.patched_code();
            let mut deltas = [0; 3];
            for (i, (a, b)) in p
                .code
                .chunks_exact(4)
                .zip(patched.chunks_exact(4))
                .enumerate()
            {
                if a == b {
                    continue;
                }
                let old = u32::from_le_bytes(a.try_into().unwrap());
                let new = u32::from_le_bytes(b.try_into().unwrap());
                assert_eq!(old & !511, new & !511, "{id} {i}");
                match (i * 4 == weight, old & 511, new & 511) {
                    (true, 242, 240) => deltas[0] += 1,
                    (false, src, 128) if old >> 25 == 3 && src == 256 + ((old >> 9) & 255) => {
                        deltas[1] += 1
                    }
                    (false, 244, 242) if old >> 25 == 43 => deltas[2] += 1,
                    _ => panic!("{id} {i}: {old:x} -> {new:x}"),
                }
            }
            assert_eq!(deltas, if history { [1, 6, 6] } else { [0; 3] }, "{id}");
        }
        let shader = emit::translate(&input).unwrap();
        validator.validate(&mut shader.dxil.clone()).unwrap();
        host.compute_pipeline(&shader).unwrap();
        if dword != 0 {
            let path = std::env::temp_dir().join(format!("fog-{}-{id}.dxil", std::process::id()));
            fs::write(&path, &shader.dxil).unwrap();
            let dump = Command::new("dxc").arg("-dumpbin").arg(&path).output();
            fs::remove_file(path).unwrap();
            let dump = dump.unwrap();
            assert!(dump.status.success());
            let asm = String::from_utf8(dump.stdout).unwrap();
            let op = if dword == 24 {
                "bufferStore"
            } else {
                "bufferLoad"
            };
            let calls = asm
                .lines()
                .filter(|l| l.contains(" call ") && l.contains(&format!("@dx.op.{op}.i32")))
                .count();
            assert_eq!(calls, usize::from(coords), "{id} integer accesses");
        }
        println!(
            "{id} rules={} dxil={}",
            blake3::Hash::from_bytes(emit::rules_for(&input)),
            blake3::hash(&shader.dxil)
        );
    }
}
