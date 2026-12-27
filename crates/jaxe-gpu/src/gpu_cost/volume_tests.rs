//! Compare the actual HLSL decision blocks before and after the switch.
//! Supply synthetic tile data and read every lane back on a real device.
use crate::{host, hostmem::Pool};
use std::path::Path;
use windows::Win32::Graphics::Direct3D12::*;

const GROUPS: u32 = 4096;
const BYTES: u64 = GROUPS as u64 * 64 * 8;

fn probe(text: &str) -> String {
    if let Some((_, body)) = text.split_once("bool slice_lit(") {
        let body = body.split_once("bool any_slice_lit(").unwrap().0;
        // Every low 13-bit mask, with each of the 13 data words absent
        // in turn, all present, and a high bit outside the tested mask.
        let code = body.replace("Buffer<float4> cells", "uint cells");
        return format!(
            r"
RWByteAddressBuffer results : register(u0);
uint cell_word(uint id, uint i) {{
    return i == 0 ? (id & 8191) | ((id >> 17) << 31) : uint(i != ((id >> 13) & 15));
}}
bool slice_lit({code}
[numthreads(64, 1, 1)]
void main(uint id : SV_DispatchThreadID) {{
    results.Store2(id * 8, uint2(slice_lit(id, 0), id));
}}"
        );
    }
    let submerged = text.contains("groupshared uint g_lds0;");
    let stop = if submerged {
        "    bool chosen = inc"
    } else {
        "    bool go = inc"
    };
    let before = text.split_once(stop).unwrap().0;
    let save = if submerged {
        "uint2(best, 1)"
    } else {
        "uint2(kmin, kmax)"
    };
    let near = if submerged {
        ""
    } else {
        "K.z21 = float((v >> 16) & 65535u);"
    };
    let clear = if submerged { "g_lds0 = 0;" } else { "" };
    // Two waves, empty masks, single lanes in either wave, ties, holes,
    // and four successive calls to exercise the running submerged maximum.
    format!(
        r"
{before}
    answer = {save};
}}
RWByteAddressBuffer results : register(u0);
[WaveSize(32)]
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint id : SV_GroupIndex) {{
    if (id == 0) {{ g_count = 0; {clear} }}
    GroupMemoryBarrierWithGroupSync();
    uint rank = 0;
    if (WaveIsFirstLane()) InterlockedAdd(g_count, 1, rank);
    wave_id = WaveReadLaneFirst(rank);
    wave_n = 2;
    meet_set = 0;
    uint2 sum = 0;
    for (uint i = 0; i < 4; ++i) {{
        uint seed = group.x * 1664525u + i * 1013904223u;
        uint v = seed ^ (id * 2654435761u);
        K.dist = group.x < 130 ? 1.0 : float(v & 65535u);
        {near}
        bool active = group.x == 0 ? false : group.x <= 64 ? id == group.x - 1 :
                      group.x < 130 ? true : ((v >> (i + 5)) & 3) == 1;
        answer = uint2(0xdeadbeef, 0xabcdef01);
        run_copy(active, id & 7, id >> 3);
        sum = sum * 33u + answer;
    }}
    results.Store2((group.x * 64 + id) * 8, sum);
}}"
    )
    .replace("void run_copy(", "static uint2 answer;\nvoid run_copy(")
}

fn dispatch(source: &Path, enabled: bool) -> Vec<u32> {
    let output = source.with_extension("dxil");
    let flag = if enabled {
        "JAXE_VOLUME_WORK=1"
    } else {
        "JAXE_VOLUME_WORK=0"
    };
    let compiled = std::process::Command::new("dxc")
        .args(["-T", "cs_6_6", "-E", "main", "-D", flag, "-Fo"])
        .arg(&output)
        .arg(source)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let bytes = std::fs::read(&output).unwrap();
    std::fs::remove_file(output).unwrap();
    let h = host::host().unwrap();
    let root = host::root_signature_from_params(
        &h.device,
        &[host::root_param_descriptor(
            D3D12_ROOT_PARAMETER_TYPE_UAV,
            0,
        )],
    )
    .unwrap();
    let target = h.uav_buffer(Pool::Copies, BYTES).unwrap();
    let read = h.read_back_buffer(Pool::ReadBack, BYTES).unwrap();
    let list = h.new_list().unwrap();
    list.note_gpu_work();
    // SAFETY: private buffers of BYTES, all objects live through execute,
    // which waits for completion before mapping the readback.
    unsafe {
        let pso: ID3D12PipelineState = h
            .device
            .CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: bytes.as_ptr().cast(),
                    BytecodeLength: bytes.len(),
                },
                ..Default::default()
            })
            .unwrap();
        list.list.SetComputeRootSignature(&root);
        list.list.SetPipelineState(&pso);
        list.list
            .SetComputeRootUnorderedAccessView(0, target.GetGPUVirtualAddress());
        list.list.Dispatch(GROUPS, 1, 1);
        list.list.ResourceBarrier(&[host::transition(
            &target,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_COPY_SOURCE,
        )]);
        list.list.CopyBufferRegion(&read, 0, &target, 0, BYTES);
        list.close();
        h.execute(&[&list]);
        h.device.GetDeviceRemovedReason().unwrap();
        let mut ptr = std::ptr::null_mut();
        read.Map(0, None, Some(&mut ptr)).unwrap();
        let data = std::slice::from_raw_parts(ptr.cast::<u32>(), BYTES as usize / 4).to_vec();
        read.Unmap(0, Some(&D3D12_RANGE::default()));
        data
    }
}

#[test]
#[ignore = "isolated D3D12 device with wave32, SM6.6 and dxc"]
fn volume_shader_decisions_match_across_both_waves() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    let path = std::env::temp_dir().join(format!("jaxe-volume-{}.hlsl", std::process::id()));
    for id in crate::shader_replace::VOLUME_PROGRAMS.lines() {
        let text = std::fs::read_to_string(src.join(format!("{id}.compute.hlsl"))).unwrap();
        std::fs::write(&path, probe(&text)).unwrap();
        let original = dispatch(&path, false);
        let reduced = dispatch(&path, true);
        std::fs::remove_file(&path).unwrap();
        assert!(original.chunks_exact(2).any(|pair| pair != &original[..2]));
        let mismatch = original.iter().zip(&reduced).position(|(a, b)| a != b);
        assert_eq!(mismatch, None, "first mismatching dword for {id}");
        eprintln!("{id} matched {} lane results", original.len() / 2);
    }
}
