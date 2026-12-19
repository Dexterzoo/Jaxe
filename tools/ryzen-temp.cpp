// Optional Windows x64 sensor for Jaxe. Only this process needs administrator
// access. Use AMD's installed Monitoring SDK headers and read-only interface.
// https://www.amd.com/en/developer/ryzen-master-monitoring-sdk.html
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shlobj.h>
#include <charconv>
#include <string>
#include <string_view>
#include <vector>

#include <IPlatform.h>
#include <IDeviceManager.h>
#include <ICPUEx.h>

// Keep the headers and both C++ DLLs on the same supported SDK revision.
static bool supported(const std::wstring& file) {
    DWORD size = GetFileVersionInfoSizeW(file.c_str(), nullptr);
    if (!size || size > 1 << 20) return false;
    std::vector<BYTE> data(size);
    void* info = nullptr;
    UINT bytes = 0;
    if (!GetFileVersionInfoW(file.c_str(), 0, size, data.data()) ||
        !VerQueryValueW(data.data(), L"\\", &info, &bytes) || bytes < sizeof(VS_FIXEDFILEINFO))
        return false;
    const auto* v = static_cast<VS_FIXEDFILEINFO*>(info);
    return v->dwFileVersionMS == MAKELONG(1, 3) && v->dwFileVersionLS == MAKELONG(5478, 1);
}

static int sample(HANDLE game, volatile LONG64* reading) {
    PWSTR folder = nullptr;
    if (FAILED(SHGetKnownFolderPath(FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, nullptr, &folder)))
        return 2;
    std::wstring dir = std::wstring(folder) + L"\\AMD\\RyzenMasterMonitoringSDK\\bin\\";
    CoTaskMemFree(folder);
    const auto path = dir + L"Platform.dll";
    if (!supported(path) || !supported(dir + L"Device.dll")) return 2;
    HMODULE module = LoadLibraryExW(path.c_str(), nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!module) return 2;
    auto get = reinterpret_cast<decltype(&GetPlatform)>(GetProcAddress(module, "GetPlatform"));
    if (!get) return 2;
    IPlatform& platform = get();
    if (!platform.Init(nullptr, true)) return 3;
    IDevice* device = platform.GetIDeviceManager().GetDevice(dtCPU, 0);
    if (!device || device->GetType() != dtCPU) {
        platform.UnInit();
        return 3;
    }
    auto* cpu = static_cast<ICPUEx*>(device);
    // One atomic word shared with overlay/temperature.rs. Upper 48 bits are
    // milliseconds since boot, lower 16 are hundredths of a degree Celsius.
    // AMD limits GetCPUParameters to one call per second, including failures.
    while (WaitForSingleObject(game, 0) == WAIT_TIMEOUT) {
        CPUParameters p{};
        LONG64 value = 0;
        if (cpu->GetCPUParameters(p) == 0 && p.dTemperature > 0 && p.dTemperature <= 125) {
            value = (GetTickCount64() << 16) | static_cast<unsigned>(p.dTemperature * 100 + 0.5);
        }
        InterlockedExchange64(reading, value);
        if (WaitForSingleObject(game, 1000) != WAIT_TIMEOUT) break;
    }
    InterlockedExchange64(reading, 0);
    platform.UnInit();
    FreeLibrary(module);
    return 0;
}

int main(int argc, char** argv) {
    if (argc != 2) return 1;
    const std::string_view arg(argv[1]);
    DWORD pid = 0;
    auto result = std::from_chars(arg.data(), arg.data() + arg.size(), pid);
    if (result.ec != std::errc{} || result.ptr != arg.data() + arg.size() || !pid) return 1;
    // Synchronize only. No process memory access, commands, or output paths.
    HANDLE game = OpenProcess(SYNCHRONIZE, FALSE, pid);
    if (!game) return 1;
    const std::wstring name = L"Local\\JaxeRyzenTemp1-" + std::to_wstring(pid);
    HANDLE map = CreateFileMappingW(INVALID_HANDLE_VALUE, nullptr, PAGE_READWRITE, 0,
                                    sizeof(LONG64), name.c_str());
    if (!map || GetLastError() == ERROR_ALREADY_EXISTS) return 1;
    auto* reading = static_cast<LONG64*>(MapViewOfFile(map, FILE_MAP_WRITE, 0, 0, sizeof(LONG64)));
    if (!reading) return 1;
    int status = sample(game, reading);
    UnmapViewOfFile(reading);
    CloseHandle(map);
    CloseHandle(game);
    return status;
}
