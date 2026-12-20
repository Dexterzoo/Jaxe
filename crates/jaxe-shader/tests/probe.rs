//! Offline matrix for the screen-probe shader and an unrelated light gather.
//! The masks simulate translator inputs. Pipeline acceptance is only evidence
//! for the adapter actually running this test.
#![cfg(all(windows, feature = "host"))]

use jaxe_shader::emit::{self, host::Host, validator::Validator};
use std::collections::BTreeMap;
use std::{fs, process::Command};

const PROBE: &str = "39f0e9aeb156a61c";
const CONTROL: &str = "9c15f00bc28065f6";

#[test]
#[ignore = "requires JAXE_TEST_CONTAINERS, DXIL validator and D3D12"]
fn probe_variants_preserve_bindings_and_control() {
    // Translation switches are read once per process.
    if std::env::var_os("JAXE_TEST_PROBE_CHILD").is_some() {
        translate_pair();
        return;
    }
    for mask in ["196863", "33493247", "16716031", "200959"] {
        let mut variants = BTreeMap::new();
        for (case, mode, manual) in [
            ("base", Some("base"), None),
            ("split", Some("split"), None),
            ("place", Some("place"), None),
            ("both", Some("both"), None),
            ("unset", None, None),
            ("auto", Some("auto"), None),
            ("force-split", Some("place"), Some("1")),
            ("disable-split", Some("both"), Some("0")),
        ] {
            let mut child = Command::new(std::env::current_exe().unwrap());
            child
                .args([
                    "--ignored",
                    "--exact",
                    "probe_variants_preserve_bindings_and_control",
                    "--nocapture",
                ])
                .env("JAXE_TEST_PROBE_CHILD", "1")
                .env("JAXE_SHADER_OPT", mask)
                .env_remove("JAXE_PROBE_OPT")
                .env_remove("JAXE_SPLIT_JOINS")
                .env_remove("JAXE_HOIST_LOOPS")
                .env_remove("JAXE_LOOP_FOLD");
            if let Some(value) = mode {
                child.env("JAXE_PROBE_OPT", value);
            }
            if let Some(value) = manual {
                child.env("JAXE_SPLIT_JOINS", value);
            }
            let result = child.output().unwrap();
            assert!(result.status.success(), "{mask} {case}: {result:?}");
            let output = String::from_utf8(result.stdout).unwrap();
            let mut rows = BTreeMap::new();
            for line in output.lines().filter(|l| l.starts_with("shader ")) {
                println!("{mask} {case} {line}");
                let fields: Vec<_> = line.split_whitespace().map(str::to_owned).collect();
                rows.insert(fields[1].clone(), fields);
            }
            assert_eq!(rows.len(), 2, "{output}");
            variants.insert(case, rows);
        }
        let base = &variants["base"];
        let expected = if mask == "196863" { "place" } else { "base" };
        assert_eq!(variants["unset"], variants[expected], "{mask} default");
        assert_eq!(variants["auto"], variants["unset"], "{mask} explicit Auto");
        assert_eq!(variants["force-split"], variants["both"]);
        assert_eq!(variants["disable-split"], variants["place"]);
        for (mode, rows) in &variants {
            assert_eq!(rows[CONTROL], base[CONTROL], "{mask} {mode} control");
            assert_eq!(rows[PROBE][2], base[PROBE][2], "{mask} {mode} bindings");
        }
        for (a, b) in [
            ("base", "split"),
            ("base", "place"),
            ("base", "both"),
            ("place", "split"),
            ("split", "both"),
            ("place", "both"),
        ] {
            for field in [3, 4] {
                assert_ne!(
                    variants[a][PROBE][field], variants[b][PROBE][field],
                    "{mask} {a} versus {b}"
                );
            }
        }
    }
}

fn translate_pair() {
    let mask = std::env::var("JAXE_SHADER_OPT").unwrap();
    let rdna = mask != "200959";
    emit::set_host_amd(rdna);
    emit::set_host_rdna(rdna);
    emit::set_host_rdna2(mask == "196863");
    emit::set_host_max_wave(if rdna { 64 } else { 32 });
    emit::set_host_native_16bit(true);
    let adapter = if mask == "196863" {
        "AMD Radeon RX 6600"
    } else {
        "Unlisted adapter"
    };
    emit::set_probe_adapter(adapter, rdna, mask == "196863");
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    assert_eq!(emit::shader_opt() & emit::OPT_PLAIN_LEGACY_MUL, 0);
    let host = Host::new().unwrap();
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    let mut wanted = vec![PROBE, CONTROL];
    let dir = std::env::var_os("JAXE_TEST_CONTAINERS").unwrap();
    for file in fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        if !path.to_string_lossy().ends_with(".compute.cdxil") {
            continue;
        }
        let input = fs::read(path).unwrap();
        let hash = blake3::hash(&input).to_hex();
        let id = &hash.as_str()[..16];
        if !wanted.contains(&id) {
            continue;
        }
        let mut shader = emit::translate(&input).unwrap();
        let rules = blake3::Hash::from(emit::rules_for(&input));
        validator.validate(&mut shader.dxil.clone()).unwrap();
        host.compute_pipeline(&shader).unwrap();
        let bytes = std::mem::take(&mut shader.dxil);
        let bindings = blake3::hash(format!("{shader:?}").as_bytes());
        println!(
            "shader {id} {bindings} {rules} {} {}",
            blake3::hash(&bytes),
            bytes.len()
        );
        wanted.retain(|&h| h != id);
        if wanted.is_empty() {
            return;
        }
    }
    panic!("missing local fixtures {wanted:?}");
}
