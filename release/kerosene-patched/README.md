# Managed Kerosene for Windows

The Windows package includes a rebuilt menu from [ACDevkit/Kerosene v0.15.0-alpha](https://github.com/ACDevkit/Kerosene/releases/tag/v0.15.0-alpha) (MIT). Jaxe downloads the matching host and data separately. The patch changes automatic bindings for Jaxe and keeps explicit user choices. The upstream channel uses the original menu from the downloaded archive.

## Build and stage

Start with a clean Kerosene checkout at `b811081d50ae3c2062f5ef79d50c26043cdca6e1`. Use the x64 Native Tools Command Prompt for Visual Studio 2022 with the Windows SDK. Set `JAXE_SRC` to the Jaxe checkout and `STAGE` to a disposable Windows package staging folder. Run these commands from the Kerosene checkout, stopping on any failure. The first build fetches the pinned SafetyHook source archive and checks its SHA-256.

```bat
git apply --check "%JAXE_SRC%\release\kerosene-patched\kerosene.patch"
git apply "%JAXE_SRC%\release\kerosene-patched\kerosene.patch"
call build.bat
cl /nologo /std:c++17 /O2 /EHsc /MT /utf-8 /Isrc /Isdk\vicehook\inc "%JAXE_SRC%\tools\test_kerosene_keys.cpp" build\*.obj build\safetyhook-0.7.0\Zydis.obj build\safetyhook-0.7.0\safetyhook.obj /Fe:jaxe-input-test.exe /link /LIBPATH:build ViceHook.lib user32.lib gdi32.lib delayimp.lib /DELAYLOAD:ViceHook.dll
jaxe-input-test.exe
copy /y jaxe-input-test.exe larp-test.exe
larp-test.exe control
if not exist "%STAGE%\kerosene-patched" mkdir "%STAGE%\kerosene-patched"
copy /y build\Kerosene.asi "%STAGE%\kerosene-patched\"
copy /y "%JAXE_SRC%\release\kerosene-patched\kerosene.patch" "%STAGE%\kerosene-patched\"
copy /y LICENSE "%STAGE%\kerosene-patched\"
copy /y release\THIRD-PARTY.txt "%STAGE%\kerosene-patched\"
```

The two test executables link the same objects as the menu and delay loading ViceHook. They exercise key resolution without starting the game. Keep them out of the package. Run `tools/check_release_zip.py` on the finished archive to catch missing notices or an old menu carried over from a previous package.

For a new pin, update the tag, asset ID and SHA-256 together in `release/jaxe.ps1`. Rebuild and test the patch with that exact tag. In game, check F12, controller navigation after opening, default controller shortcuts during play and explicit bindings after restart. Switch to upstream and restore managed, then check the saved settings again.
