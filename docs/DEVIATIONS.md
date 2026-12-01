# Supported editions and known deviations

This document states which editions of the original the reconstruction targets
(roadmap item `I13`) and every place where the reconstruction intentionally or
necessarily differs from the original. These deviations are not defects to be
closed; they are declared differences. Behavior still being recovered is tracked
in [DECOMP_MAP.md](DECOMP_MAP.md), not here. How any of this is verified against
the original is in [COMPARISON.md](COMPARISON.md).

## Supported-edition matrix

The reconstruction is anchored to one canonical artifact; the others are tracked
only as comparison variants. Identities are recorded in full in
[EVIDENCE.md](EVIDENCE.md); hashes here are display-only abbreviations.

| Edition | Artifact | Role | Status |
| --- | --- | --- | --- |
| Official EU updater payload | `Rally.exe`, PE32 i386, base `0x400000`, SHA-256 `0eb6ea96…` | **Canonical reference** - all recovery claims anchor here | Supported |
| Installed EU-derived executable | the on-disk EU install | Comparison variant | Tracked |
| Official US updater payload | US `Rally.exe` | Comparison variant | Tracked, not the recovery baseline |
| Unofficial xdelta result | community-patched binary | Comparison variant | Tracked, not endorsed |

Edition policy: a developer supplies their own legally-owned media through an
explicit `--source` root (or the documented `CMR_ORIGINAL_DIR` example
variable). The project ships no executable, DLL, media, or data. Editions other
than the canonical EU payload may differ in offsets and are not guaranteed to
match recovered addresses.

## Known-deviation matrix

Each row is a difference the reconstruction makes on purpose, with the original
mechanism, the replacement, and the reason. "Item" cross-references the roadmap.

| Area | Original mechanism | Reconstruction | Reason | Item |
| --- | --- | --- | --- | --- |
| Media/path resolution | Windows registry `HKLM\…\Rally\1.00\{CDPath,HDPath,Hardware}` + absolute fallbacks + fixed `\new_fe`/`\game` subdirs | Explicit `--source` / `CMR_ORIGINAL_DIR` media root + a writable user-data root, paths built portably with `std::path` | No registry, no committed absolute dev paths; portable and OS-neutral | C05, C13 |
| Save/config location | config and `SAVE\SAVESLOT<n>.cms` under the install/registry base | Same record formats under the caller-supplied writable runtime-data root | Portable, user-writable, no install-dir assumption | C05, F03 |
| Presentation / 3D | **Direct3D 5 Immediate Mode** on `IDirect3DDevice2` over DirectDraw, hardware 16-bit Z-buffer, `DrawIndexedPrimitive`/`D3DLVERTEX`, per-object painter sort (no triangle sort); confirmed by E06 | SDL3 integer-scaled nearest streaming presentation now; the selected portable GPU backend is **wgpu** (I08 measured it 1.7-2.5x faster than SDL_GPU on the draw-heavy recovered stages and it needs no external shader compiler) and it renders the stage/world frames through the persistent raw-C3D contract, reading back the active-palette index plane so the recovered indexed presentation is unchanged, with the software compositor as oracle and fallback (`--renderer auto|software|gpu`) | Remove the DirectX requirement; keep the logical-resolution baseline and the recovered blend/depth semantics | E06, I07, I08, I09 |
| Audio mixing | QSound `QSWaveMix*` (QMixer), 22050 Hz / 30 channels | Deterministic reconstruction-owned software mixer + SDL3 audio device, same recovered init/slot/channel model | Remove the QMixer DLL requirement; make mixing testable and deterministic | H04, I07 |
| Music | Looping PCM `frontend.wav` / `replay.wav` via QSound; **no CD/Redbook/MCI path exists in the EU build** | Same PCM looping path driven as mixer commands; no CD subsystem added | Faithful: the absence of CD music is a recovered fact, not a removed feature | H05, H07 |
| Full-motion video | Windows MCI `avivideo` (`.avi` via `mciSendCommandA`) | Portable `VideoBackend` interface (`cmr-core::video_player`) + pure-Rust 8-bit `CRAM`/`msvc` Microsoft Video 1 decoder (`cmr-formats::avi` + `cmr-video::avi_player::SoftwareAviBackend`) covering all Rally School briefing & transition `.avi` clips | Remove the Video-for-Windows/MCI requirement; proprietary Indeo 5 (`IV50`) launcher movies belong to `Game.exe` and are rejected cleanly with `AviError::UnsupportedCodec` | H06, H07 |
| In-race input | WinMM `joyGetPosEx` + `GetAsyncKeyState` | Portable edge-triggered keyboard/gamepad mapper driving the recovered input contract behind SDL3 | Remove the WinMM input requirement; one mapper for all backends | F02, I07 |
| Analog calibration | Two fixed `.data` dead-zone constants (no screen, no persisted state) | Same fixed-dead-zone scaling as the baseline, with the dead-zone parameterized behind the input backend | Faithful: there is no calibration UI to reproduce | F02 |
| Key rebinding | No per-action rebind UI located; built-in code default key tables | Default control scheme modeled structurally; a rebind UI is not fabricated | Faithful to the recovered design | F02 |
| Force feedback | DirectInput effects (`DINPUT.dll`) | Recovered effect semantics (`cmr-core::force_feedback` + `FfbRumbleMixer`) wired into SDL3 dual-motor gamepad rumble (`Gamepad::set_rumble`) and `SDL_Haptic` USB wheel/joystick rumble (`SdlHapticBank`) | Remove the DirectInput requirement while driving portable controller and USB wheel/joystick haptics | H08 |
| Multiplayer | DirectPlay `DPLAYX.dll` host/join sessions, player enumeration, and `Send`/`Receive` messages | Not required by the single-player portable build; an optional direct-connect TCP transport (`cmr-core::net_tcp`) implements the recovered session lifecycle behind the shared `NetworkTransport` contract and its tests | Removes the DirectPlay requirement; recovered player records are implemented, but full multi-peer synchronization is not claimed | H09, H10 |
| Required DLLs | DirectX, QMixer, WinMM, DirectInput | None required by the portable build; SDL3/wgpu/software backends provide the equivalents, and `scripts/check-legacy-backends.sh` gates that no project code, dependency, or built artifact binds the legacy surface | A self-contained portable build | I10 |
| Packaging | Shipped with copyrighted payloads | Binaries packaged without any game payload; media supplied by the user | Legal and redistributable | I11 |
| Launcher / CLI | No in-binary command-line parsing; a separate setup/launcher binary (not in this artifact) | A native `cmr-app` with explicit `--source` / `--runtime-data` options | Recovered negative result (no `-skip`/`nointro` tokens exist); portable entry point | H06, I02 |
| Translucent blends on the software frame | DirectDraw 16-bit `RGB565` (`R5G6B5`) surface blends sprites, shadows, tyre marks, lamp flares, and fades in 5-6-5 colour | `cmr-video::software_stage_scene` composes both the deterministic 8-bit indexed plane (`dithered_blend`) AND a true 16-bit `RGB565` (`R5G6B5`) colour plane (`enable_rgb565_surface`, `pack_rgb565` / `unpack_rgb565`) preserving per-texture palettes and 5-6-5 intermediate blends | Preserves exact 1998 16-bit `RGB565` translucent blending fidelity in software mode while keeping the canonical 8-bit indexed digest plane intact | I07 |
| Rally school speech channels | Intro wav on its own channel (`DAT_005fc038`), advice and exit wavs on the advice channel (`DAT_005fbef8`), both at volume 32000 | All three play on one host speech channel at the same volume; the busy test still covers every speech channel | The two channels never overlap in practice (each speech waits for the other to finish); one host channel keeps the mixer allocation simple | H04 |
| Handling after a static-scenery impact | `FUN_00420740` re-derives the handling inside the collision pass | Re-derived right after the pass, before the trigger walk and ground pass of the same tick | The words it writes are read only by the force pass, which ran earlier in the tick, so the result is the same | G04 |
| Image base / relocation | Fixed base `0x400000`, no relocation | The compatibility baseline retains the fixed-base/no-relocation assumption | Faithful historical compatibility | B-series |

## Classification

- **Portability deviations** (registry/paths, DLLs, packaging, launcher): required
  to run off Windows-specific services; the recovered behavior is preserved, only
  the plumbing changes.
- **Backend deviations** (presentation, audio, video, input, FFB): a modern
  backend implements an already-defined project interface and is held to the same
  contract tests as the compatibility implementation, so behavior is not
  modernized while it is still being recovered.
- **Faithful non-deviations** (no CD music, no calibration UI, no rebind UI, no
  CLI parsing): recorded here to pre-empt "missing feature" reports - these were
  decisive negative results, not omissions.

## Explicit unsupported boundaries

The portable GPU backend (`wgpu`) and 16-bit `RGB565` software compositor are integrated. Force-feedback semantics (`cmr-core::force_feedback`) drive SDL3 gamepad rumble and `SDL_Haptic` rumble; multi-axis DirectInput constant-force steering-torque envelopes beyond rumble depend on SDL haptic driver support. Networking covers recovered player records and the session lifecycle, while DirectPlay (`DPLAYX.dll`) LAN session discovery is intentionally omitted; local 2-player split-screen (`DAT_00550c08 == 2`, `FUN_00442740`) is supported. Other editions/locales are unsupported until separately evidenced.

Complete 25 Hz Q16.16 four-wheel physics, terrain-contact mechanics, 3D cockpit interiors (`Interiors/*.C3D`), `.cat` checkpoints, pacenote speech & corner arrows, weather/sky/headlights, `.SSR` stage replay serialization & post-stage playback, and Time-Trial ghost recording/playback are wired end-to-end and verified against `Rally.exe` via the 25 Hz Unicorn x86 differential lockstep oracle (`scripts/unicorn_oracle.py`).

Verification boundaries are environmental, not silent passes: original-written save comparison and live Unicorn differential tests require user-owned game files (`CMR_ORIGINAL_DIR`); proprietary Intel Indeo 5 (`IV50`) launcher FMVs belong to `Game.exe` rather than `Rally.exe` (`CRAM`/`msvc` `.avi` clips decode natively). These limits are recorded in [DECOMP_MAP.md](DECOMP_MAP.md) and are not presented as compatibility claims.
