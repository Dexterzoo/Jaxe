//! Compare the actual DXIL emitted for real shader records, without a game launch.
#![cfg(windows)]

use jaxe_shader::emit::{self, validator::Validator};
use std::{collections::BTreeMap, fs, process::Command};

#[test]
fn shader_work_defaults_on_and_respects_explicit_rollback() {
    const CHILD: &str = "JAXE_TEST_SHADER_WORK_CHILD";
    if let Ok(expected) = std::env::var(CHILD) {
        let expected = expected == "enabled";
        assert_eq!(emit::shader_work(), expected);
        emit::with_original_translation(|| assert!(!emit::shader_work()));
        assert_eq!(emit::shader_work(), expected);
        return;
    }
    for (setting, expected) in [(None, "enabled"), (Some("1"), "enabled"), (Some("0"), "disabled")] {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "shader_work_defaults_on_and_respects_explicit_rollback"])
            .env(CHILD, expected)
            .env_remove("JAXE_SHADER_WORK");
        if let Some(value) = setting {
            command.env("JAXE_SHADER_WORK", value);
        }
        let result = command.output().unwrap();
        let log = String::from_utf8_lossy(&result.stdout);
        assert!(result.status.success() && log.contains("1 passed"), "{setting:?}: {log}");
    }
}

#[test]
#[ignore = "requires JAXE_TEST_SHADER_CACHE, dxc and the DXIL validator"]
fn shader_work_reduces_live_operations_without_changing_the_control() {
    // Translation switches are read once. Compare freshly started processes.
    if std::env::var_os("JAXE_TEST_SHADER_WORK_CHILD").is_some() {
        inspect();
        return;
    }
    let run = |value: Option<&str>| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.env_remove("JAXE_SHADER_WORK");
        if let Some(setting) = value {
            command.env("JAXE_SHADER_WORK", setting);
        }
        let result = command
            .args([
                "--ignored",
                "--nocapture",
                "--exact",
                "shader_work_reduces_live_operations_without_changing_the_control",
            ])
            .env("JAXE_TEST_SHADER_WORK_CHILD", "1")
            .env("JAXE_SHADER_OPT", "16716287")
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let mut results = BTreeMap::new();
        for line in String::from_utf8(result.stdout).unwrap().lines() {
            if let Some(record) = line.strip_prefix("shader-work ") {
                let mut fields = record.split_whitespace();
                let hash = fields.next().unwrap();
                let count = fields.next().unwrap().parse::<usize>().unwrap();
                let digest = fields.next().unwrap().to_owned();
                results.insert(hash.to_owned(), (count, digest));
            }
        }
        assert_eq!(results.len(), CASES.len());
        results
    };
    let (before, after) = (run(Some("0")), run(None));
    assert_eq!(after, run(Some("1")), "default codegen must match explicit enablement");
    for (hash, _) in CASES {
        println!("{hash}: {} -> {}", before[hash].0, after[hash].0);
        // Neither control justifies a declaration-only pipeline rebuild.
        if matches!(hash, "43e24028d4a1faef" | "89069e131eabee03") {
            assert_eq!(before[hash], after[hash]);
        } else {
            assert!(after[hash].0 < before[hash].0, "{hash}");
        }
    }
}

const CASES: [(&str, &str); 5] = [
    ("89069e131eabee03", "SV_Barycentrics"),
    ("7bdefdfde461f6e3", " select i1 "),
    ("4cde906781d9b043", "@dx.op.rawBufferLoad."),
    ("746fd4d8b0d88c3c", "@dx.op.rawBufferLoad."),
    ("43e24028d4a1faef", "@dx.op.loadInput."),
];

fn inspect() {
    let cache = fs::read(std::env::var_os("JAXE_TEST_SHADER_CACHE").unwrap()).unwrap();
    let mut records = cache.strip_prefix(b"VICPSHD1").unwrap();
    emit::set_host_amd(true);
    emit::set_host_rdna(true);
    emit::set_host_max_wave(64);
    emit::set_host_native_16bit(true);
    emit::set_view_heap_limit(999_999);
    emit::set_view_title_limit(606_782);
    let mut validator = Validator::load(Validator::default_path().as_deref()).unwrap();
    while let Some((size, rest)) = records.split_first_chunk::<4>() {
        let (input, next) = rest.split_at(u32::from_le_bytes(*size) as usize);
        records = next;
        let hash = blake3::hash(input).to_hex();
        let hash = &hash[..16];
        let Some(&(_, needle)) = CASES.iter().find(|&&(id, _)| id == hash) else {
            continue;
        };
        let mut shader = emit::translate(input).unwrap();
        validator.validate(&mut shader.dxil).unwrap();
        let path =
            std::env::temp_dir().join(format!("jaxe-work-{}-{hash}.dxil", std::process::id()));
        fs::write(&path, &shader.dxil).unwrap();
        let dump = Command::new("dxc").arg("-dumpbin").arg(&path).output();
        fs::remove_file(path).unwrap();
        let dump = dump.unwrap();
        assert!(dump.status.success(), "{dump:?}");
        let asm = String::from_utf8(dump.stdout).unwrap();
        if hash == "4cde906781d9b043" {
            // This program already changes due to common buffer reads.
            assert_eq!(asm.contains("SV_Barycentrics"), !emit::shader_work());
        }
        let n = asm
            .lines()
            .filter(|line| line.contains(needle) && !line.starts_with("declare "))
            .count();
        println!("shader-work {hash} {n} {}", blake3::hash(&shader.dxil));
    }
}
