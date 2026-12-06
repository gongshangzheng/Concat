# Building and launching Concat on Windows

Windows is one of Concat's shipping targets (`design.org`, D7), so every change
this fork carries has to build, load and start there. This document records what
was measured on one real Windows 11 machine, how to repeat it, and what is still
unverified. It is a development-build record, not the release pipeline: the
installers are built by `.github/workflows/build-app.yml`, described in the last
section.

Two boundaries up front:

- Everything below was measured on a *development* build (`--profile quick`),
  which does not copy FFmpeg's DLLs beside the program. A packaged bundle does;
  see "FFmpeg's DLLs come from PATH".
- The machine has no ONNX model and no Chinese speech material, so the smoke
  test here proves that the program loads and puts its window up. It does not
  prove transcription, editing or export on real material; that is listed under
  "Not verified".

## 1. The machine and the toolchain

| | |
| --- | --- |
| OS | Windows 11 Pro, 10.0.26200 (25H2, build 26200.9711) |
| CPU | AMD Ryzen 5 9600X, 6 cores / 12 threads, SSE4.2 · AVX · AVX2 · FMA · BMI2 · F16C · AVX-512F |
| Memory | 31.10 GB |
| GPU | NVIDIA GeForce RTX 5060 Ti, Direct3D 12, driver 32.0.16.1088 |
| Visual Studio | 2026, 18.3.11505.172, at `D:\Programs\VisualStudio` |
| MSVC toolsets | 14.50.35717 (used) and 14.44.35207 (also installed) |
| Windows SDK | 10.0.26100.0 |
| CMake | 4.2.1, `C:\Program Files\CMake\bin\cmake.exe` |
| rustup | 1.29.3 (edbc831ce 2026-11-02) |
| `RUSTUP_HOME` | `D:\DevCache\rust\rustup` |
| `CARGO_HOME` | `D:\DevCache\rust\cargo` |
| Toolchain | 1.95.0, pinned by `src/rust-toolchain.toml`: `rustc 1.95.0 (59807616e 2026-04-14)`, `cargo 1.95.0 (f2d3ce0bd 2026-03-21)` |
| Components | `rustc`, `rust-std`, `cargo`, `rustfmt`, `clippy` (x86_64-pc-windows-msvc) |
| Profile | `quick` (`src/Cargo.toml`: opt-level 1, LTO off, 16 codegen units, incremental) |
| Build tree | `D:\code\concat`, dependencies in `D:\concat-deps` (both outside the repo) |

The pinned toolchain is selected by the directory, not by the shell: `rustc
--version` at the repository root answers with whatever the default toolchain
is (1.90.0 here), while the same command under `src/` answers 1.95.0. Check it
the way the build sees it:

```powershell
cd D:\code\concat\src
rustc --version                      # rustc 1.95.0 (59807616e 2026-04-14)
rustup show active-toolchain         # 1.95.0-x86_64-pc-windows-msvc (overridden by ...\src\rust-toolchain.toml)
rustup component list --installed --toolchain 1.95.0
```

## 2. The prebuilt dependencies

`scripts/ci/deps.lock` is the single source of truth: CI and this machine read
the same file, and every download is checked against the sha256 written there.
The digests below were re-checked against the files on disk and match.

| Name | Version | Source | sha256 | Lands at | Variables |
| --- | --- | --- | --- | --- | --- |
| `ffmpeg-win64` | FFmpeg n8.1.3-9-g29e619e767 (BtbN, LGPL shared, autobuild 2026-09-30) | `https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-09-30-13-08/ffmpeg-n8.1.3-9-g29e619e767-win64-lgpl-shared-8.1.zip` | `3e47bda1607740550141e37c0e49d1e5182b34699f15adfd137ee266d346811a` | `D:\concat-deps\ffmpeg` (`include`, `lib`, `bin`) | `FFMPEG_DIR=D:\concat-deps\ffmpeg`; `D:\concat-deps\ffmpeg\bin` on `PATH` |
| `llvm-win64` | LLVM 21.1.0 | `https://github.com/llvm/llvm-project/releases/download/llvmorg-21.1.0/LLVM-21.1.0-win64.exe` | `e751be8019b7500b100456c915b4b3c339d8d88b81b3aad49796d39f700e7ef3` | `D:\concat-deps\llvm` (installed with `/S /D=...`) | `LIBCLANG_PATH=D:\concat-deps\llvm\bin`; same folder on `PATH` |
| `onnxruntime-nuget` | ONNX Runtime 1.28.0 (`microsoft.ml.onnxruntime`) | `https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.28.0/microsoft.ml.onnxruntime.1.28.0.nupkg` | `769d1d3ea8ab6cd69f737c9dd4d4462aa4ad0ccfa106eaf506efc40d7bead5db` | `D:\concat-deps\onnxruntime-win-x64-1.28.0` (`lib`, `include`) | `ORT_LIB_LOCATION=...\lib`, `ORT_PREFER_DYNAMIC_LINK=1`, `ORT_DIR=D:\concat-deps\onnxruntime-win-x64-1.28.0` |

Notes on the table:

- ONNX Runtime is unpacked as `scripts/ci/onnxruntime.sh` does it: only
  `runtimes/win-x64/native/*` and `build/native/include/*` out of the NuGet
  package, into `lib` and `include`. That `onnxruntime.lib` + `include` +
  `onnxruntime.dll` layout is what `ort-sys` reads when `ORT_LIB_LOCATION` is
  set.
- `vulkan-sdk-win64` (LunarG 1.4.309.0) is in `deps.lock` for CI only: CI builds
  whisper's Vulkan backend (`matrix.ggml: variants`, `GGML_VULKAN=ON`). No Vulkan
  SDK is installed on this machine, so this development build has no Vulkan
  backend and nothing here exercised `ggml-vulkan.dll`.
- Nothing in `D:\concat-deps` is in the repository, and no script there is
  committed. `fetch-deps.ps1` reads `scripts/ci/deps.lock` from the checkout, so
  the versions and digests cannot drift from CI's.

## 3. Reproducing it

The five scripts live in `D:\concat-deps`, outside the repository, and are the
PowerShell counterparts of `scripts/ci/fetch.sh` + the Windows steps of
`build-app.yml`:

| Script | What it does |
| --- | --- |
| `fetch-deps.ps1` | Parses `D:\code\concat\scripts\ci\deps.lock`, downloads `llvm-win64`, `ffmpeg-win64` and `onnxruntime-nuget` with `curl.exe`, verifies each sha256, and refuses a mismatch. Re-running is a no-op for files already correct. |
| `setup-deps.ps1` | Installs LLVM silently into `D:\concat-deps\llvm`, unpacks the FFmpeg zip to `D:\concat-deps\ffmpeg`, and lays ONNX Runtime out as `...\onnxruntime-win-x64-1.28.0\{lib,include}` from the `.nupkg`. Idempotent. |
| `build-env.ps1` | Dot-sourced, not run. Loads MSVC's environment by running `vcvars64.bat` (found through `vswhere`) and importing every variable it sets, then sets `FFMPEG_DIR`, `LIBCLANG_PATH`, the three `ORT_*` variables, prepends LLVM/FFmpeg/ORT/CMake to `PATH`, and sets `CARGO_BUILD_JOBS=8`. Prints what it found. |
| `cargo-run.ps1` | `cargo-run.ps1 check [-Package concat]` or `build`. Dot-sources `build-env.ps1`, runs the cargo command through a generated `.cmd` with `cd /d D:\code\concat\src` and redirects both streams to `D:\concat-deps\<step>-<package>.log`, follows that log to the console, and exits with cargo's own code. `check` adds `--jobs 8`. |
| `smoke.ps1` | Starts `target\quick\concat.exe`, waits for the "window is up" line in the newest log, reports the loaded modules and their paths, the window title, lifetime and how it closed, then confirms no `concat` process is left. `-Mode asleft` reproduces the broken-PATH failure, `-Mode fixed` repairs `PATH` first, `-Mode ffmpeg-only` puts only FFmpeg's `bin` on `PATH`. |

Order:

```powershell
# 1. once per machine
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\fetch-deps.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\setup-deps.ps1

# 2. every shell: MSVC's environment first, then cargo
. D:\concat-deps\build-env.ps1
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\cargo-run.ps1 check -Package concat
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\cargo-run.ps1 build -Package concat

# 3. the window
powershell -NoProfile -ExecutionPolicy Bypass -File D:\concat-deps\smoke.ps1 -Mode ffmpeg-only
```

`cargo-run.ps1` is the recommended path for a long build because it keeps the
log and returns cargo's exit code. If you run `cargo` directly instead, run it
*after* dot-sourcing `build-env.ps1` and only one at a time (see "Pits").

## 4. What it measured

| Run | Command | Result |
| --- | --- | --- |
| Check | `cargo check --profile quick --jobs 8 -p concat` | `Finished \`quick\` profile [optimized] target(s) in 4m 02s`, 0 errors (`D:\concat-deps\check-concat.log`) |
| Build | `cargo build --profile quick --jobs 8 -p concat` | `Finished \`quick\` profile [optimized] target(s) in 1m 12s` (`D:\concat-deps\build-concat.log`) |

Product: `D:\code\concat\src\target\quick\concat.exe`, 237 464 064 bytes
(226.46 MB), 2026-12-06 20:28:03. The build covered the whole dependency
chain this fork adds — `vedit-templates`, `vedit-audio`, `vedit-speech` among
`concat-host`, `concat-speech`, `concat-infer`, `concat-media`, `concat-render`,
`concat-server`, `concat-mcp`, `concat-api` — with warnings only (Slint's
deprecated `viewport-height` and one unused component; see "Pits").

Launch, `-Mode ffmpeg-only`:

- a `Concat` window with pid 37280, title `Concat`, alive 16.9 s, closed with
  `CloseMainWindow`, no leftover process, empty stdout and stderr;
- 110 modules loaded; `onnxruntime.dll` from
  `D:\code\concat\src\target\quick\onnxruntime.dll`, `avcodec-62.dll` from
  `D:\concat-deps\ffmpeg\bin\avcodec-62.dll`;
- the log ended `run ended cleanly after 17.0 s`.

The **criterion is a log line, not process liveness** — a GUI process can stay
alive with a dead window, and it can exit instantly with no output at all:

```
12:30:30.388 INFO  start      done in 1.49 s · the window is up  [concat, main]
```

Log file: `C:\Users\xinyu\AppData\Local\app.concat.editor\logs\concat-20261206-123028.log`.
Its first lines name the build and the machine, which is why the version can be
quoted rather than assumed:

```
12:30:28.899 INFO  build      Concat 0.2.13 · windows-x86_64 · commit local · optimised build  [concat_host::logs, main]
12:30:28.899 INFO  system     Windows 11 Pro 25H2 (build 26200.9711)  [concat_host::logs, main]
12:30:28.899 INFO  cpu        AMD Ryzen 5 9600X 6-Core Processor · 12 threads · has sse4.2 avx avx2 fma bmi2 f16c avx512f  [concat_host::logs, main]
```

The log also shows the GPU path (`Direct3D 12`, 15.67 GB local budget), the job
pool (11 of 12 cores), the effect pipelines (104 ready in 1.75 s) and the export
capability probe (`can write H.264, HEVC, AV1, ProRes 4444, VP9 alpha`), so a
start-up on Windows exercises the renderer, the media stack and the effect
registry, not just Slint.

Two more runs framed it: with `PATH` exactly as the broken `build-env.ps1` left
it the process died before any log line (see "FFmpeg's DLLs come from PATH"),
and with both FFmpeg and ORT on `PATH` the window came up in 2.24 s. Once the
development-build `PATH` is correct, the extra ORT entry changes nothing (see
the next section).

## 5. How ONNX Runtime resolves

`dumpbin /nologo /dependents concat.exe` lists `onnxruntime.dll` among the
**load-time imports**, beside the seven FFmpeg DLLs and the MSVC runtime. It is
not `dlopen`ed at first inference: the loader needs it before `main` runs.

Measured facts:

- The DLL that loads is the one **beside the executable**:
  `D:\code\concat\src\target\quick\onnxruntime.dll`. `ort-sys`'s `copy-dylibs`
  put it there as a **symbolic link** (size 0 by nature in PowerShell, not a
  truncated file) to
  `D:\concat-deps\onnxruntime-win-x64-1.28.0\lib\onnxruntime.dll` (15 809 848
  bytes). `onnxruntime_providers_shared.dll` is the same story, in
  `target\quick\` and in `target\quick\deps\`.
- Putting `ORT_LIB_LOCATION\lib` on `PATH` changes nothing: the exe-adjacent
  copy wins.
- Version: **1.28.0**. Provenance: the local `ORT_LIB_LOCATION` layout, **not**
  an `ort-sys` self-download. `%LOCALAPPDATA%\ort.pyke.io\dfbin` was never
  created on this machine, and attempts to build with the `ORT_*` variables
  removed never got past `Compiling ort-sys v2.0.0-rc.13` (see "Pits"). The
  version is the same either way: `ort-sys`'s own `dist.tsv` names 1.28.0, which
  is what `deps.lock` pins and what `build-app.yml`'s `ORT_VERSION` says.
- `concat-infer`'s own tests reach it: `cargo test --profile quick -p
  concat-infer` → `2 passed` (`a_missing_model_is_an_error_not_a_panic` goes
  through `Session::builder()`).
- A throwaway crate outside the repository (`D:\concat-deps\ort-probe`, `ort =
  "=2.0.0-rc.13"`, same features, `ORT_LIB_LOCATION` +
  `ORT_PREFER_DYNAMIC_LINK=1`) made real calls: `ort::init()...commit()` → true,
  `Session::builder()` → ok, `commit_from_memory` of non-model bytes →
  `Failed to load model because protobuf parsing failed.` That sentence is ONNX
  Runtime 1.28.0's own parser, so `OrtCreateEnv`,
  `OrtCreateSessionOptions` and `OrtCreateSession` all executed against this
  DLL. A stub or a wrong runtime cannot produce it.

This answers the question the ONNX export work needs: **a missing model does not
stop the program, but the runtime the program needs at load time is not
downloaded — it must be present where the linker and the loader expect it**
(`ORT_LIB_LOCATION` at build time; beside `concat.exe` at run time, either the
`copy-dylibs` link in a development build or the copy `Stage (Windows)` makes in
a bundle).

The limit of what a start-up proves: a window up in 1.49 s shows the window, the
graphics stack and the load-time imports are healthy. On its own it does **not**
establish ABI compatibility between `ort-sys` 2.0.0-rc.13 and ONNX Runtime
1.28.0 — the probe above raises that from "the DLL loaded" to "three real calls
succeeded", but no session was ever created from a valid model and `Run()` was
never called, because there is no `.onnx` model on this machine. The inference
path itself is only proven once the ONNX weights export task (the model mirror
work in 3.3) delivers a model.

## 6. FFmpeg's DLLs come from PATH

The seven FFmpeg DLLs — `avutil-60`, `avcodec-62`, `avformat-62`, `avfilter-11`,
`swscale-9`, `swresample-6` and their siblings — are **not** copied beside
`concat.exe` by a development build; the loader finds them only through `PATH`.
A packaged bundle is different: `Stage (Windows)` in `build-app.yml` copies
`$env:FFMPEG_DIR\bin\*.dll` and `$env:ORT_DIR\lib\*.dll` into the stage folder,
and the smoke test then runs it with `PATH` cut down to Windows' own folders.

The failure mode when `PATH` is wrong is abrupt and quiet:

- the process exits immediately, stdout 0 bytes, stderr 0 bytes, **no log file
  at all** (the log is opened after the DLLs load);
- exit code `-1073741515` = `0xC0000135` `STATUS_DLL_NOT_FOUND`.

That is what `build-env.ps1` produced with its original `PATH` line. The bug is
a PowerShell operator-precedence one, worth recognising anywhere:

```powershell
# wrong: -join binds looser than +, so this joins the four entries onto the
# inherited PATH, using ';' as the SEPARATOR, and yields one glued entry like
# [...\vcpkgD:\concat-deps\ffmpeg\bin]
$env:PATH = @("$root\llvm\bin", "$root\ffmpeg\bin", "$ort\lib", 'C:\Program Files\CMake\bin') -join ';' + ';' + $env:PATH

# right, and what build-env.ps1 carries now:
$env:PATH = (@("$root\llvm\bin", "$root\ffmpeg\bin", "$ort\lib", 'C:\Program Files\CMake\bin') + ($env:PATH -split ';' | Where-Object { $_ })) -join ';'
```

Verify instead of trusting: `$env:PATH -split ';' | Select-Object -First 8`
must show four separate entries. `smoke.ps1` prints the count of matching
entries ("ffmpeg on PATH : 1", "ort on PATH : 1") for exactly this reason.

Note the asymmetry that made this look like an ONNX problem: `onnxruntime.dll`
keeps working with ORT's folder off `PATH` (it is beside the exe), so
`-Mode ffmpeg-only` still starts. Only FFmpeg's absence is fatal.

## 7. Pits met on the way

1. **A truncated toolchain.** `toolchains\1.95.0-x86_64-pc-windows-msvc`
   contained only `bin\`; `rustup component list --installed` said "missing
   manifest in toolchain … this may happen if the toolchain installation was
   interrupted", and every build died with `error[E0463]: can't find crate for
   \`std\``. What worked, in order: `rustup toolchain install 1.95.0 --force
   --profile minimal` (restores rustc/std; `--profile default` on top of that
   claimed "unchanged - (error reading rustc version)"), then `rustup component
   add rustc rust-std cargo` failed with `detected conflict: 'bin\cargo.exe'`
   and rolled back, and finally `rustup toolchain uninstall 1.95.0`, delete the
   leftover directory, `rustup toolchain install 1.95.0 --profile default` →
   the full profile in 519.6 s. Check `rustc --version` **and** `rustup component
   list --installed --toolchain 1.95.0` before blaming the code.
2. **Two rustup process syncing one toolchain** at once:
   `could not rename downloaded file … (os error 2)`. One at a time.
3. **Two cargo builds on one target directory** wait on each other:
   `Blocking waiting for file lock on artifact directory` — a **file lock wait**
   between processes, not a jobserver token deadlock. Two sessions on one
   checkout is enough. One `cargo` at a time per `CARGO_TARGET_DIR`.
4. **No `cl.exe` / `link.exe` by default.** A stock PowerShell has neither; dot
   `build-env.ps1` (or run `vcvars64.bat`) first, and note that `cmake`'s Visual
   Studio generator reads the same environment.
5. **`2>&1 | Tee-Object` turns cargo's first stderr line into
   `NativeCommandError`** and stops the script, because cargo writes its
   progress to stderr. `cargo-run.ps1` avoids it by letting `cmd.exe` redirect
   to a log and following the file; a direct run wants `cmd /c "cargo … > log
   2>&1"`.
6. **Slint warnings are normal noise** on Windows as everywhere else: the
   deprecated `viewport-height` property and "Component is neither used nor
   exported" both appear in a green build.
7. **One unreproduced flake**: `concat-stretch`'s first `cl.exe` invocation
   exited 2; a rerun compiled the same crate with no change. Nothing points at
   the toolchain, so treat it as a one-off but do not "fix" it blind.
8. **`build.rs` embeds absolute source paths.** `vedit-templates/build.rs`
   writes `include_bytes!("D:\\code\\concat\\…")` into
   `$OUT_DIR/bundled_templates.rs`. That compiles fine (and normalises the
   bundle's relative paths with `.replace('\\', "/")`, so a bundle's own layout
   is portable), but a `target/` directory restored somewhere else can only be
   reused if the source path matches — relevant to CI's `rust-cache` and to
   copying a target tree between machines.
9. **The template library is seeded once, by a marker.** The smoke run logged
   `templates: seeded []` because `%APPDATA%\app.concat.editor\templates` already
   held `dashi-explainer-zh` and `.bundled-templates-v1`; the marker means a
   later launch seeds nothing. The binary tested here was produced while two of
   the tree's three bundles (`dashi-chapter-zh`, `dashi-points-zh`) were still
   being written, and its generated table names only `dashi-explainer-zh`, so
   the two newer bundles were not in that binary. A rebuild embeds everything
   under `assets/templates/`, and a fresh profile seeds it; neither was done
   after the last change, so Windows seeding of the new bundles is unverified
   (see "Not verified").

## 8. Orchestration tools on Windows

A note for anyone driving the OpenSpec/orch workflow from Windows, because both
tools resolve differently there:

- **openspec** must be reached through Node, with the paths it was measured
  with on this machine:

  ```
  OPENSPEC_BIN=node
  OPENSPEC_CLI_ARGS=[C:\Users\xinyu\AppData\Roaming\npm\node_modules\@fission-ai\openspec\bin\openspec.js]
  ```

  Left to itself, orch spawns `openspec`, which is a `.cmd` shim, and gets
  `spawn ENOENT`. A global npm install exposes openspec as
  `openspec.cmd` / `openspec.ps1` under the npm prefix; nothing under
  `D:\DevCache` (the Rust toolchain's `CARGO_HOME` / `RUSTUP_HOME`) has
  anything to do with it.
- **pi** ships only `.CMD`/`.ps1` shims, and `hc`/`orch` refuse to hand a batch
  file an argument containing a line break (`is a batch file: it can't take an
  argument with a line break`). A native `pi.exe` shim breaks the tie:
  `C:\Users\xinyu\.pi\agent\bin\pi.exe` (138 240 bytes, behaviour identical to
  `pi.CMD`). Since `PATHEXT` puts `.EXE` before `.CMD`, `pi` then resolves to
  the executable, and a multi-line brief survives:
  `hc run --bg --cwd D:\code\concat pi -p "<two lines>"`.

## 9. CI: the Windows matrix in `build-app.yml`

The workflow's Windows row is complete and needs no change for this fork:

```yaml
- platform: windows
  arch: x86_64
  os: windows-2022
  target: x86_64-pc-windows-msvc
  ffmpeg: win64
  ort: win-x64
  llvm: win64
  vc: x64
  inno: x64compatible
  wix: x64
  ggml: variants
```

What the Windows steps do, in order (all present):

| Step | What it guarantees |
| --- | --- |
| `FFmpeg development libraries and LLVM (Windows)` | Fetches `llvm-win64` and `ffmpeg-win64` through `scripts/ci/fetch.sh` (deps.lock digests), installs LLVM to `C:\llvm`, sets `FFMPEG_DIR`, `LIBCLANG_PATH`, and puts both `bin` folders on `GITHUB_PATH`. |
| `Vulkan SDK (Windows)` | LunarG 1.4.309.0 into `C:\VulkanSDK`, `VULKAN_SDK` set — whisper's Vulkan backend, x86_64 only. |
| `ONNX Runtime (Windows)` | `scripts/ci/onnxruntime.sh win-x64` at `ORT_VERSION` 1.28.0; asserts `lib\onnxruntime.lib` and `lib\onnxruntime.dll`; sets `ORT_LIB_LOCATION`, `ORT_PREFER_DYNAMIC_LINK=1`, `ORT_DIR` and puts `lib` on `GITHUB_PATH`. |
| `A short path to target (Windows)` | `subst T: src\target`, `CARGO_TARGET_DIR=T:\` — MSBuild's paths for ggml's Vulkan shader generator otherwise pass 260 characters. |
| `Build` | `cargo build --profile app -p concat --target x86_64-pc-windows-msvc`; every `vedit-*` crate is a dependency of `concat`, so they are compiled and linked into the bundle. |
| `Stage (Windows)` | Copies `concat.exe`, FFmpeg's `bin\*.dll`, ORT's `lib\*.dll`, whisper's `bin\` (whisper, `ggml*.dll`, the per-generation CPU modules, `ggml-vulkan.dll`), LICENSE/NOTICES, and every Visual C++ runtime DLL the folder's PEs import (found with `dumpbin`, two passes). |
| `Sign (Windows)` | Authenticode for everything unsigned when the signing secrets exist; a fork's build is unsigned and says so. |
| `Smoke test (Windows)` | `scripts/ci/smoke-windows.ps1`: every import must be in the folder or Windows' own; `--version`, `--smoke` and `--smoke-export` exit 0 with `PATH` cut to Windows' folders. |
| `Smoke test on an emulated Ivy Bridge` | `--version` under Intel SDE posing as an Ivy Bridge (AVX, no AVX2), then `--whisper-cpu` as a Sandy Bridge — the AVX-baseline promise (#313). |
| `Instruction-set scan (Windows x86_64)` | `scripts/ci/isa-scan.sh` over the binaries. |
| `Installers (Windows)` | Inno Setup (`Concat-*-setup.exe`) and WiX 6.0.2 (`Concat-*.msi`). |
| `Forget the certificate` | Removes the imported certificate from the user store, whatever happened before. |

The tests, separately, are in `ci.yml`'s `desktop` job, whose matrix pairs
`macos-15` (`Compiles`) with `windows-2022` (`Tests`: `cargo nextest run
--workspace` in two build steps) and adds `windows-2025` (`Sound`, the media
tests on Windows 11's codecs). `--workspace` includes the `vedit-*` crates, so
their unit tests run on Windows there.

Two targets are what D7 asks for: macOS is checked, Windows is built, run and
packaged. **None of it ran from this machine** — GitHub Actions was not
reachable — so the "both targets green" half of this task's acceptance is a
plan, not a measurement. Run it on the fork with `Build app` (workflow_dispatch,
`ref: <branch>`) and read the `windows-x86_64`, `macos-arm64` and
`macos-x86_64` jobs.

## 10. How this was produced

Two different dispatch paths produced this page, and they are worth keeping
apart when this is re-run:

- **The measurements** (the 4m 02s `check`, the 1m 12s `build`, the two launch
  smokes, the ONNX Runtime probe) were taken by an executor working in the main
  checkout `D:\code\concat`, at commit `96370c57`. At that time neither of
  orch's two drivers worked on Windows, so it was started by hand with
  `hc run` rather than by `orch run`; its raw record is `D:\concat-deps`
  (`exec-3.7-results.md`, the build logs, the app log), outside the repository.
- **This document** was written by an executor that `orch` dispatched:
  `orch run migrate-vedit-features-to-concat --task
  id:7feb814f-b136-49d5-8b8b-925d0e5bd415 --driver herdr --headless`, in the
  worktree `C:\Users\xinyu\.worktrees\concat\orch-migrate-vedit-features-to-concat-3.7`,
  on branch `orch/migrate-vedit-features-to-concat/3.7`, as commit `6f6411e4`
  (this section's revision is a later commit on the same branch). It re-read
  the measurements rather than repeating them; no build was run for it.

The distinction matters because only the second path is reproducible from the
repository: the first one's scripts and logs live in `D:\concat-deps`, which is
not committed.

## 11. Not verified

Stated plainly, so nobody reads more into the results above than they say:

- **CI itself.** No GitHub Actions run was started or observed here
  (`ci.yml`'s `desktop` job, or `build-app.yml`'s `app` job). "Both targets
  green" is unproven until the fork runs them.
- **The four real operations** — open a project, transcribe Chinese speech, cut,
  export — were not performed. No Chinese material and no ONNX/whisper model
  exist on this machine, and nothing inside the window was clicked. What was
  exercised is start-up plus the `--smoke` path; the first-frame log line is the
  evidence, not a transcript or an export.
- **A usable ONNX session.** ORT's API was called (`OrtCreateEnv`,
  `OrtCreateSessionOptions`, `OrtCreateSession`) and answered with its own
  protobuf error, but no session was created from a valid model and `Run()` was
  never called.
- **The `ort-sys` self-download path** (`ORT_*` unset): both attempts stopped at
  `Compiling ort-sys v2.0.0-rc.13`, one exit 1 after 4m 00s, one exit 1 after
  11m 18s with the build-script child at 0 % CPU and no output, and no
  `%LOCALAPPDATA%\ort.pyke.io\dfbin` was ever created. Unexplained; CI never
  takes that path.
- **The `app` profile and packaging here.** Only `quick` was built; the
  Inno/WiX installers, signing and the staged-bundle smoke ran nowhere.
- **Windows 11 25H2 only.** Nothing was run on Windows 10 or 11 23H2, nor on
  x86_64 hardware older than this CPU (the AVX baseline is CI's SDE job).
- **Template seeding of the current bundles**, as described in pit 9: the marker
  was already present, and two bundles postdate the binary that was launched.
- **The Vulkan backend**: no Vulkan SDK on this machine, so the development
  build has no `ggml-vulkan.dll`; only CI builds and checks it.

The cheapest gap to close next: `concat.exe --smoke-export <clip>` with
`src/crates/concat-media/fixtures/picture-starts-late.mov`, which is what
`scripts/ci/smoke-windows.ps1` runs in step 3b. It needs no model and no
material of its own, so it would put a real export behind the Windows build
before any Chinese speech model is on the machine.
- **Anything requiring the network** from this machine: model mirrors, the
  Chinese speech models, and the `models-v1` release assets were not fetched.
