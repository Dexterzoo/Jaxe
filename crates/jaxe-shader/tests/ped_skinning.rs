//! Offline regression with a private created-shaders.bin.
#![cfg(all(windows, feature = "host"))]

use jaxe_shader::emit::{self, host::Host, validator::Validator};
use std::{fs, process::Command};

const PROGRAM: &str = "dd24ff46af3ae6ee";
const CONTROL: &str = "3e28ebd6128bd351";

fn disassemble(dxil: &[u8]) -> String {
    let path = std::env::temp_dir().join(format!("jaxe-ped_skinning-{}.dxil", std::process::id()));
    fs::write(&path, dxil).unwrap();
    let dump = Command::new("dxc").arg("-dumpbin").arg(&path).output();
    fs::remove_file(path).unwrap();
    let dump = dump.unwrap();
    assert!(dump.status.success(), "{dump:?}");
    String::from_utf8(dump.stdout).unwrap()
}

#[test]
#[ignore = "requires JAXE_TEST_SHADER_CACHE, DXC, DXIL validator and a D3D12 device"]
fn ped_skinning_changes_only_the_selected_program_and_its_cache_key() {
    // Translation settings are cached for the lifetime of the process.
    if std::env::var_os("JAXE_TEST_PED_SKINNING_PROFILE").is_none() {
        for mask in ["33493247", "16716031"] {
            let run = |mode: &str, profile: &str| {
                let mut cmd = Command::new(std::env::current_exe().unwrap());
                cmd.args([
                    "--ignored",
                    "--nocapture",
                    "--exact",
                    "ped_skinning_changes_only_the_selected_program_and_its_cache_key",
                ])
                .env("JAXE_PED_SKINNING_FIX", mode)
                .env_remove("JAXE_REPEATED_TESTS")
                .env("JAXE_SHADER_OPT", mask)
                .env("JAXE_TEST_PED_SKINNING_PROFILE", profile);
                if profile == "old" {
                    cmd.env("JAXE_SHADER_OPT", "15");
                }
                if mode == "auto" {
                    cmd.env_remove("JAXE_PED_SKINNING_FIX");
                }
                let output = cmd.output().unwrap();
                assert!(output.status.success(), "{output:?}");
                let stdout = String::from_utf8(output.stdout).unwrap();
                let mut results: Vec<_> = stdout
                    .lines()
                    .filter_map(|s| s.strip_prefix("sample "))
                    .map(str::to_owned)
                    .collect();
                results.sort();
                assert_eq!(results.len(), 2, "{stdout}");
                for id in [PROGRAM, CONTROL] {
                    assert!(results.iter().any(|s| s.starts_with(id)));
                }
                results
            };
            let off = run("0", "amd");
            let on = run("1", "amd");
            let default = run("auto", "amd");
            assert_eq!(&default, if mask == "33493247" { &on } else { &off });
            // The selected device wins over a mismatched optimizer mask.
            assert_eq!(run("auto", "rdna35"), on);
            if mask == "33493247" {
                for profile in ["other", "rdna2", "old"] {
                    let disabled = run("0", profile);
                    assert_eq!(disabled, run("auto", profile), "{profile}");
                    assert_eq!(disabled, run("1", profile), "{profile}");
                }
            }
            for (a, b) in off.iter().zip(&on) {
                if a.starts_with(PROGRAM) {
                    let fields =
                        |s: &String| s.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
                    assert_ne!(fields(a)[1], fields(b)[1], "unchanged DXIL for {mask}");
                    let branches = |line: &String| fields(line)[3].parse::<usize>().unwrap();
                    assert_eq!(
                        branches(a),
                        branches(b) + 1,
                        "expected one fewer count test for {mask}"
                    );
                    assert_ne!(fields(a)[2], fields(b)[2], "stale key for {mask}");
                } else {
                    assert_eq!(a, b, "control changed for {mask}");
                }
            }
        }
        return;
    }
    let data = fs::read(std::env::var_os("JAXE_TEST_SHADER_CACHE").unwrap()).unwrap();
    let mut records = data.strip_prefix(b"VICPSHD1").unwrap();
    let profile = std::env::var("JAXE_TEST_PED_SKINNING_PROFILE").unwrap();
    emit::set_host_amd(profile != "other");
    emit::set_host_rdna(profile != "other");
    emit::set_host_rx6000(profile == "rdna2");
    // A runtime without byte-offset views can also run on an RX 9070 XT.
    let limited = std::env::var("JAXE_SHADER_OPT").unwrap() == "16716031";
    emit::set_host_rdna2(profile == "rdna2" || limited);
    match profile.as_str() {
        "rdna35" => emit::set_host_rdna3(0, "AMD Radeon 890M"),
        "rdna2" => emit::set_host_rdna3(0x73df, "AMD Radeon RX 6750 XT"),
        "other" => emit::set_host_rdna3(0x744c, "Other vendor"),
        _ if limited => emit::set_host_rdna3(0x7550, "AMD Radeon RX 9070 XT"),
        _ => emit::set_host_rdna3(0x744c, "AMD Radeon RX 7900 XTX"),
    }
    emit::set_host_max_wave(64);
    emit::set_host_native_16bit(true);
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    let host = Host::new().unwrap();
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    while let Some((size, rest)) = records.split_first_chunk::<4>() {
        let (input, tail) = rest.split_at(u32::from_le_bytes(*size) as usize);
        records = tail;
        let hash = blake3::hash(input).to_hex();
        let id = &hash[..16];
        if id == PROGRAM || id == CONTROL {
            let shader = emit::translate(input).unwrap();
            let key = blake3::Hash::from(emit::rules_for(input));
            let dxil = blake3::hash(&shader.dxil);
            let branches = disassemble(&shader.dxil).matches("br i1 ").count();
            println!("sample {id} {dxil} {key} {branches}");
            validator.validate(&mut shader.dxil.clone()).unwrap();
            host.compute_pipeline(&shader).unwrap();
        }
    }
}
