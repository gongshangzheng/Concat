# Building Concat on Windows

What it takes to take a clean Windows machine to a running editor, in the
order it was done, with what went wrong on the way. Everything here was run
on the machine described below on 2026-12-06; the versions and the timings
are what that run produced, not what the build is expected to take.

The build itself is the one `.github/workflows/build-app.yml` runs on a
Windows runner, at the profile `src/README.md` calls the everyday one
(`quick`), not the shipping `app` profile.

```
cargo check --profile quick -p concat
cargo build --profile quick -p concat
src\target\quick\concat.exe
```

## The machine

| | |
|---|---|
| Windows | 11 Pro 25H2, build 26200.9711 |
| CPU | AMD Ryzen 5 9600X, 12 threads |
| Memory | 31.1 GB |
| GPU | NVIDIA GeForce RTX 5060 Ti, Direct3D 12 (driver 32.0.16.1088) |
| Visual Studio | Community 2026 18.4 (Insiders), MSVC 14.50.35717, Windows SDK 10.0.26100.0 |
| CMake | 4.2.1, which knows the `Visual Studio 18 2026` generator |
| rustup | 1.28.2, self-updated to 1.29.3 on the way; `CARGO_HOME` and `RUSTUP_HOME` are on `D:` |

## What the build needs, and where it came from

`src/README.md` names the requirements: the FFmpeg 7+ development libraries,
cmake and a C++ toolchain for whisper.cpp, and Skia, which Slint fetches
prebuilt at build time. `build-app.yml` adds the rest for Windows: LLVM for
bindgen (libclang) and ONNX Runtime, plus the Vulkan SDK for the `variants`
whisper build - which a `quick` build does not turn on, so the SDK was not
installed here.

The three that are downloaded come from `scripts/ci/deps.lock`, which pins
each file to one URL and the sha256 of its bytes. They were fetched with
that digest checked, and unpacked under `D:\concat-deps` - outside the
repository, which the build does not need to touch.

| What | Version | Unpacked to |
|---|---|---|
| LLVM (`llvm-win64`) | 21.1.0 | `D:\concat-deps\llvm` (silent install: `LLVM-21.1.0-win64.exe /S /D=D:\concat-deps\llvm`) |
| FFmpeg (`ffmpeg-win64`) | 8.1.3, BtbN LGPL shared | `D:\concat-deps\ffmpeg` (headers, import libraries, and the DLLs in its `bin\`) |
| ONNX Runtime (`onnxruntime-nuget`) | 1.28.0, `win-x64` | `D:\concat-deps\onnxruntime-win-x64-1.28.0` (`lib\` from the package's `runtimes/win-x64/native`, `include\` from `build/native/include`, as `scripts/ci/onnxruntime.sh` lays it out) |

Skia is not on that list: `skia-bindings` downloads its own prebuilt
archive (`skia-binaries-...-x86_64-pc-windows-msvc-d3d-ganesh-gl-jpegd-jpege-pdf.tar.gz`)
into the build script's cache. `SKIA_BINARIES_URL` is not needed on this
machine; it exists for a mirror.

The repository's own toolchain comes from `src/rust-toolchain.toml` (1.95.0,
with `rustfmt` and `clippy`). Nothing else has to be installed first: the
Windows SDK and MSVC are part of Visual Studio, and the rest is Cargo.

## The environment

Everything the build reads, in one place. Save it as a script and dot-source
it in the shell that runs cargo; the variables are the ones `build-app.yml`
sets, and the ordering matters only in that the FFmpeg and LLVM folders come
before anything else on the path.

```powershell
$root = 'D:\concat-deps'

# MSVC's own environment: cl, link, the Windows SDK's headers and libraries,
# and the include paths cmake's Visual Studio generator needs. Taken from
# vcvars64.bat, which is where a Visual Studio installation keeps them.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vcvars = & $vswhere -latest -products * -find 'VC\Auxiliary\Build\vcvars64.bat' | Select-Object -First 1
foreach ($line in (& cmd.exe /c "`"$vcvars`" >nul 2>&1 && set")) {
    if ($line -match '^([^=]+)=(.*)$') { Set-Item -Path "env:$($matches[1])" -Value $matches[2] }
}

$env:FFMPEG_DIR = "$root\ffmpeg"                      # headers and import libraries for concat-media
$env:LIBCLANG_PATH = "$root\llvm\bin"                # bindgen, for whisper-rs-sys
$ort = "$root\onnxruntime-win-x64-1.28.0"
$env:ORT_LIB_LOCATION = "$ort\lib"
$env:ORT_PREFER_DYNAMIC_LINK = '1'
$env:ORT_DIR = $ort

# Four folders ahead of everything vcvars set. `@(...) -join ';' + ';' +
# $env:PATH` is NOT the way to write this: `+` binds tighter than `-join`,
# so the inherited path becomes the separator and the result is one
# enormous entry no DLL answers to. Join once, at the end.
$env:PATH = (@(
    "$root\llvm\bin",
    "$root\ffmpeg\bin",
    "$ort\lib",
    'C:\Program Files\CMake\bin'
) + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'

$env:CARGO_BUILD_JOBS = '8'                          # twelve threads; ten rustc processes push this box into swap
```

Then, in `src\`:

```
cargo check --profile quick -p concat
cargo build --profile quick -p concat
```

## What it produced

| Step | Result |
|---|---|
| `cargo check --profile quick -p concat` | `Finished quick profile [optimized] target(s) in 4m 02s`, no errors, to a `target\` that already held the dependencies |
| `cargo build --profile quick -p concat` | `Finished quick profile [optimized] target(s) in 1m 12s` |
| `src\target\quick\concat.exe` | 226.5 MB, an unoptimised window crate (`quick` builds `concat` itself at `opt-level = 0`) |
| `src\target\` | 17.4 GB after both |

A fully cold build was not timed: the first `check` attempt died in a native
build script after three minutes (see "A cc-rs flake" below) and the second
run reused everything it had already compiled. The dependency downloads are
the slow part of a cold start, not the compilation.

## Checking that it runs

Three runs, all from the environment above - the FFmpeg DLLs are **not**
copied beside `concat.exe` in a development build, so `ffmpeg\bin` has to be
on the path or the program never reaches `main` (`STATUS_DLL_NOT_FOUND`,
exit code `-1073741515` / `0xC0000135`).

```
concat.exe --version      -> concat 0.2.13                                       exit 0
concat.exe --smoke        -> start done in 1.02 s, the window is up; smoke ok     exit 0
concat.exe                -> alive after 40 s, main window title "Concat"        (killed)
concat.exe --whisper-cpu  -> whisper runs on AMD Ryzen 5 9600X 6-Core Processor  exit 0
concat.exe --schema       -> the API contract as JSON                            exit 0
```

`--smoke` is the one that answers "does the window come up": it runs the
start-up through the first frame and then leaves, so it can be judged by an
exit code. The log it wrote (`%LOCALAPPDATA%\app.concat.editor\logs\concat-*.log`)
says what it did:

```
INFO  gpu     NVIDIA GeForce RTX 5060 Ti · discrete · Direct3D 12 · driver 32.0.16.1088
INFO  start   done in 1.02 s · the window is up
INFO  smoke   ok
INFO  log     run ended cleanly after 1.02 s
```

Started with no arguments, the window stayed up: after 40 s the process was
still there, answering (`Responding: True`), with the title `Concat`, 406 MB
and 75 threads; its log recorded `the window drew and ran 3.00 s more` and
`104 pipelines ready in 1.07 s`. Killing it is recorded by the next run as
`did not end cleanly` - that line is the kill, not a crash.

Expect one warning in every run: `fontdb: Failed to load a font face 0 from
'C:\WINDOWS\Fonts\mstmc.ttf' cause malformed font`. It comes from a font
Windows ships; nothing in the window is drawn with it and it does not fail
the run.

## What went wrong, and what fixed it

### rustup's component downloads truncate

`rustup toolchain install 1.95.0` failed with

```
error: component download failed for rust-std-x86_64-pc-windows-msvc:
  could not rename downloaded file from '...\downloads\<sha>.partial' to '...\downloads\<sha>':
  系统找不到指定的文件。 (os error 2)
```

leaving a 0-byte `.partial` and a truncated one behind, and it did this
repeatedly. curl, with `--retry`, fetches the same files from
`static.rust-lang.org` without trouble, so the fix is to fill rustup's cache
by hand. rustup keys each file in `<RUSTUP_HOME>\downloads` by the sha256 of
its bytes, which makes this exact:

1. Download `https://static.rust-lang.org/dist/channel-rust-1.95.0.toml`.
2. For `rustc`, `cargo`, `rust-std`, `clippy-preview` and `rustfmt-preview`
   (the names are the manifest's, not rustup's) take `xz_url` and `xz_hash`
   from `[pkg.<name>.target.x86_64-pc-windows-msvc]`.
3. `curl -fL --retry 8 -o <RUSTUP_HOME>\downloads\<xz_hash> <xz_url>`, and
   check the digest of what arrived.

The install then unzips from the cache and downloads nothing.

### Stale shims in `CARGO_HOME\bin` broke a component install

This machine had a `cargo-clippy.exe`, `clippy-driver.exe`, `rustfmt.exe`,
`cargo-fmt.exe`, `rust-analyzer.exe` and friends in `CARGO_HOME\bin` from
before: copies of an older rustup, not files rustup manages. With
`src/rust-toolchain.toml` asking for `rustfmt` and `clippy`, every cargo run
in `src\` made rustup try to install them, hit

```
error: failed to install component: 'clippy-preview-x86_64-pc-windows-msvc',
  detected conflict: 'bin\clippy-driver.exe'
```

and roll back - which left the toolchain file a manifest short, and the next
build died on

```
error[E0463]: can't find crate for `std`
note: the `x86_64-pc-windows-msvc` target may not be installed
```

The fix is to let rustup own those names: move the stale files out of
`CARGO_HOME\bin`, then `rustup component add --toolchain 1.95.0 rustc rust-std`
(or reinstall the toolchain) to repair what the rollback took away.
`rustup component list --installed --toolchain 1.95.0` should then name
`cargo`, `rustc`, `rust-std`, `clippy` and `rustfmt`, and `rustup run 1.95.0
rustc -V` should answer.

### A cc-rs flake in `concat-stretch`

The first `check` failed like this, once:

```
error: failed to run custom build command for `concat-stretch`
  error occurred in cc-rs: command did not execute successfully (status code exit code: 2):
    "...\cl.exe" ... "-c" "third_party\bungee\src\Window.cpp"
```

with no compiler diagnostic at all. The same command run by hand compiled
the file with an exit code of 0, and the next `cargo check` built the whole
crate without complaint. The toolset here is a preview (MSVC 14.50.35717
from VS 2026 Insiders), so treat this as the compiler having a bad moment
rather than a configuration problem: run it again before looking for a cause.
`cc` also emits `warning C4530` (use of `iostream` without `/EHsc`) for the
same file; it is a warning, and Bungee's own CMake does not pass `/EHsc`
either.

### Nothing at launch: `0xC0000135`

`concat.exe` exited at once with `-1073741515`, which is
`STATUS_DLL_NOT_FOUND`. `dumpbin /dependents` names the six FFmpeg DLLs
(`avcodec-62`, `avformat-62`, `avutil-60`, `avfilter-11`, `swscale-9`,
`swresample-6`), and in a development build they are where `FFMPEG_DIR`
points, not beside the exe. Put `D:\concat-deps\ffmpeg\bin` on the path - and
check that it really is on it, because a path assembled wrongly (see the
comment in the environment script above) looks right and matches nothing.
`onnxruntime.dll` and `onnxruntime_providers_shared.dll` are copied into
`target\quick\` by ort's `copy-dylibs`, so those two need nothing.

The packaged bundle is a different matter: `scripts/ci/smoke-windows.ps1`
fails a bundle that imports a DLL it does not ship, and it is the right check
for an installer, not for a development build.

### Windows PowerShell 5.1 has no `ArgumentList` and no `Kill(bool)`

Scripts that start the program: on this machine `powershell.exe` is 5.1
(.NET Framework), where `ProcessStartInfo.ArgumentList` and
`Process.Kill($true)` do not exist - they are .NET Core's, so PowerShell 7's.
Build the argument string and use `Start-Process -PassThru` (or `Kill()`),
and read the exit code from cmd's `%errorlevel%`: `Start-Process -PassThru`
leaves `ExitCode` empty unless the process object is refreshed after it has
exited.

## Reproducing this

1. Install Visual Studio with the C++ workload (MSVC + Windows SDK) and CMake.
2. `rustup toolchain install 1.95.0 --profile minimal --component rustfmt --component clippy`,
   seeding rustup's download cache first if the component downloads truncate.
3. Fetch LLVM, FFmpeg and ONNX Runtime from `scripts/ci/deps.lock`, checking
   each against its digest (`scripts/ci/fetch.sh NAME OUT` does both, under
   Git's bash), and unpack them as in the table above.
4. Dot-source the environment script above.
5. In `src\`: `cargo check --profile quick -p concat`, then
   `cargo build --profile quick -p concat`.
6. `src\target\quick\concat.exe --smoke` should exit 0 with `the window is
   up` in its log; `src\target\quick\concat.exe` should put the editor on
   screen.

## Not covered here

- `--profile app`, the shipping build: fat LTO, `panic = "abort"`, stripped.
  It is a different binary and a much longer build.
- The export path: `concat.exe --smoke-export <clip>`, which writes a file
  through the Export sheet's own messages. Only start-up was verified.
- `cargo test`, and the whisper transcription and Chatterbox/Kokoro models,
  which are downloaded at first use rather than built.
- The `variants` whisper build CI ships on x86_64 Windows (per-CPU-generation
  ggml backend DLLs, and the Vulkan backend), which needs `GGML_BACKEND_DL`,
  `GGML_CPU_ALL_VARIANTS`, `GGML_VULKAN` and the Vulkan SDK. The build here
  is the published static whisper.
- Packaging: the `.exe`/`.msi` bundles, their DLL staging and the smoke test
  over a bundle.
