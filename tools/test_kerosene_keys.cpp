// Link the managed build's objects as described in release/kerosene-patched/README.md.
#include "kerosene.h"
#include <cassert>
#include <cstdio>

int main(int argc, char**) {
    using namespace ui;
    const bool managed = argc == 1;
    printf("menu=%s pad=%04x noclip=%d\n", keyName(hotkey(Hotkey::Menu)).c_str(),
           padCombo(Hotkey::Menu), hotkey(Hotkey::Noclip));
    assert(hotkey(Hotkey::Menu) == (managed ? VK_F12 : VK_F4));
    assert(padCombo(Hotkey::Menu) == (managed ? 0 : 0x204));
    for (auto h : { Hotkey::Noclip, Hotkey::CleanMode, Hotkey::FirstPerson, Hotkey::Ghost })
        assert((hotkey(h) == 0) == managed);
    settings.keys[int(Hotkey::Menu)] = VK_F11;
    settings.keys[int(Hotkey::Ghost)] = VK_F3;
    settings.pads[int(Hotkey::Menu)] = 0x204;
    assert(hotkey(Hotkey::Menu) == VK_F11);
    assert(hotkey(Hotkey::Ghost) == VK_F3);
    assert(padCombo(Hotkey::Menu) == 0x204);
    puts("PASS explicit bindings");
}
