// Bindings from jaxe-shader/src/emit/shader.rs. The loader checks the
// descriptor limits and the original shader's root parameters before use.
#include "../view_heap_layout.hlsli"
ByteAddressBuffer work_tables : register(t252, space1);
ByteAddressBuffer work_shifts : register(t253, space1);
ByteAddressBuffer work_strides : register(t255, space1);

uint table_entry(uint table, uint offset) {
    return work_tables.Load(min(((table + offset) >> 5u) * 4u, 0x7fffffc0u));
}

uint table_slot(uint table, uint offset) {
    return min(table_entry(table, offset), NULL_SLOT);
}

// The 16-byte alignment adjustment must not wrap an out-of-range access
// back into the beginning of the underlying allocation.
uint work_offset(uint address, uint bias) {
    uint shifted = address + bias;
    return min(shifted < bias ? address : shifted, 0x7fffffc0u);
}

struct WorkConstants {
    uint4 words[4096];
};

struct WorkRead {
    uint slot;
    uint bias;
    bool constant_view;
    bool valid;

    uint Load(uint address) {
        if (!valid) return 0u;
        if (constant_view) {
            ConstantBuffer<WorkConstants> cb = ResourceDescriptorHeap[slot];
            return address < 65536u ? cb.words[address >> 4u][(address >> 2u) & 3u] : 0u;
        }
        ByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load(work_offset(address, bias));
    }
    uint2 Load2(uint address) {
        if (!valid) return 0u;
        if (constant_view) return uint2(Load(address), Load(address + 4u));
        ByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load2(work_offset(address, bias));
    }
    uint3 Load3(uint address) {
        if (!valid) return 0u;
        if (constant_view) return uint3(Load2(address), Load(address + 8u));
        ByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load3(work_offset(address, bias));
    }
    uint4 Load4(uint address) {
        if (!valid) return 0u;
        if (constant_view) return uint4(Load2(address), Load2(address + 8u));
        ByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load4(work_offset(address, bias));
    }
};

WorkRead table_read(uint table, uint offset) {
    uint entry = table_entry(table, offset);
    bool in_heap = (entry & 0x80000000u) != 0u;
    WorkRead view;
    view.slot = in_heap ? HEAP_VIEW_SLOT : min(entry, NULL_SLOT);
    view.bias = in_heap ? entry << 4u : work_shifts.Load(view.slot * 4u);
    view.constant_view = false;
    view.valid = true;
    return view;
}

// The asset header is an index in the title heap, not a table offset.
// A zero stride denotes a null entry and 0x3fffffff selects a CBV.
WorkRead asset_read(uint index) {
    WorkRead view;
    view.slot = min(WaveReadLaneFirst(index), TITLE_LIMIT);
    uint stride = work_strides.Load(view.slot * 4u);
    view.bias = work_shifts.Load(view.slot * 4u);
    view.constant_view = stride == 0x3fffffffu;
    view.valid = stride != 0u;
    return view;
}

struct WorkWrite {
    uint slot;
    uint bias;
    uint Load(uint address) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load(work_offset(address, bias));
    }
    void Store(uint address, uint value) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        data.Store(work_offset(address, bias), value);
    }
    uint2 Load2(uint address) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load2(work_offset(address, bias));
    }
    void Store2(uint address, uint2 value) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        data.Store2(work_offset(address, bias), value);
    }
    uint3 Load3(uint address) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load3(work_offset(address, bias));
    }
    void Store3(uint address, uint3 value) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        data.Store3(work_offset(address, bias), value);
    }
    uint4 Load4(uint address) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        return data.Load4(work_offset(address, bias));
    }
    void Store4(uint address, uint4 value) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        data.Store4(work_offset(address, bias), value);
    }
    void InterlockedAdd(uint address, uint value, out uint original) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        data.InterlockedAdd(work_offset(address, bias), value, original);
    }
    void InterlockedMax(uint address, uint value, out uint original) {
        globallycoherent RWByteAddressBuffer data = ResourceDescriptorHeap[slot];
        data.InterlockedMax(work_offset(address, bias), value, original);
    }
};

WorkWrite table_write(uint table, uint offset) {
    WorkWrite view;
    view.slot = table_slot(table, offset);
    view.bias = work_shifts.Load(view.slot * 4u);
    return view;
}
