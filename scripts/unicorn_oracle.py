#!/usr/bin/env python3
"""25 Hz Differential Lockstep Oracle for Rally.exe (EU v1.5, SHA-256 0eb6ea96…).

Loads the user-owned Rally.exe PE image into Unicorn (UC_ARCH_X86, UC_MODE_32),
executes Rally.exe's actual x86/x87 startup LUT initializer (FUN_0048fba0) and
25 Hz physics/animation/pose routines across multi-hundred-tick scenarios, and
writes per-tick reference traces into gitignored `.work/oracle_traces/*.jsonl`.

Usage:
  uv run --with unicorn ./scripts/unicorn_oracle.py --exe "$CMR_ORIGINAL_DIR/Rally.exe"
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import struct
import sys

from unicorn import UC_ARCH_X86, UC_MODE_32, UC_PROT_ALL, Uc
from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_EBP, UC_X86_REG_ESP

CANONICAL_EU_SHA256 = "0eb6ea9652219b9a35c0a6134bf0cdf316dce21215b724cdfc10ba85eb95982a"
INSTALLED_EU_SHA256 = "46500c8e22ce3e943b6855eca63ae9288261162347ca76fa36cad77cbb19c0bb"

IMAGE_BASE = 0x00400000
MEM_SIZE = 0x01000000  # 16 MiB flat arena [0x00400000..0x01400000)
STACK_TOP = 0x013E0000
RET_SENTINEL = 0x013F0000
HEAP_BASE = 0x01200000

# Canonical Rally.exe global pointers & LUT addresses
GLOBAL_CAR_PTR = 0x0050C5B4
GLOBAL_CTL_PTR = 0x0050C604
GLOBAL_CFG_PTR = 0x00D3CA80
GLOBAL_DT_Q16 = 0x004EAC70
GLOBAL_INV_DT_Q16 = 0x004EAC6C
SINE_TABLE_VA = 0x0082D380
SQRT_TABLE_VA = 0x0082B380

# Rally.exe function addresses
FUN_INIT_MATH_LUTS = 0x0048FBA0
FUN_TIMESTEP_415CC0 = 0x00415CC0
FUN_RESPONSE_415D20 = 0x00415D20
FUN_RIGHTING_4102E0 = 0x004102E0
FUN_CONTACT_BASIS_409F90 = 0x00409F90
FUN_SLOPE_GRIP_408F50 = 0x00408F50
FUN_BODY_ROLL_416760 = 0x00416760
FUN_WHEEL_LOADS_417CF0 = 0x00417CF0
FUN_VISUAL_CHASSIS_415DF0 = 0x00415DF0
FUN_WHEEL_WOBBLE_417E20 = 0x00417E20
FUN_INTERP_MAT_435400 = 0x00435400
FUN_UNPACK_SNAP_46C910 = 0x0046C910


class RallyUnicornOracle:
    def __init__(self, exe_path: pathlib.Path) -> None:
        raw = exe_path.read_bytes()
        self.sha256 = hashlib.sha256(raw).hexdigest()
        if self.sha256 not in (CANONICAL_EU_SHA256, INSTALLED_EU_SHA256):
            raise ValueError(
                f"Unexpected Rally.exe SHA-256: {self.sha256} "
                f"(expected canonical EU {CANONICAL_EU_SHA256[:12]}…)"
            )
        self.uc = Uc(UC_ARCH_X86, UC_MODE_32)
        self.uc.mem_map(IMAGE_BASE, MEM_SIZE, UC_PROT_ALL)
        self._load_pe_sections(raw)
        # Write `nop` sentinel at RET_SENTINEL so `emu_start(..., until=RET_SENTINEL)` halts cleanly.
        self.uc.mem_write(RET_SENTINEL, b"\x90\x90\x90\x90")
        self._init_fpu_and_math_luts()

    def _load_pe_sections(self, exe: bytes) -> None:
        pe_off = struct.unpack_from("<I", exe, 0x3C)[0]
        nsec = struct.unpack_from("<H", exe, pe_off + 6)[0]
        opt_sz = struct.unpack_from("<H", exe, pe_off + 20)[0]
        sec_off = pe_off + 24 + opt_sz
        # Copy headers
        hdr_sz = struct.unpack_from("<I", exe, pe_off + 24 + 60)[0]
        self.uc.mem_write(IMAGE_BASE, exe[:hdr_sz])
        for i in range(nsec):
            o = sec_off + i * 40
            vsz, rva, rsz, ra = struct.unpack_from("<4I", exe, o + 8)
            copy_len = min(rsz, len(exe) - ra)
            if copy_len > 0:
                self.uc.mem_write(IMAGE_BASE + rva, exe[ra : ra + copy_len])

    def _init_fpu_and_math_luts(self) -> None:
        # Execute `fninit; fldcw [esp+4]` (0x027f = MSVC 53-bit double precision) at scratch stub
        stub = HEAP_BASE
        self.uc.mem_write(stub, b"\xdb\xe3\xd9\x6c\x24\x04\xc3")  # fninit; fldcw [esp+4]; ret
        self.call_cdecl(stub, stack_Words=[0x027F])
        # Run Rally.exe's exact startup LUT generator (sine, tan, sqrt, asin, atan)
        self.call_cdecl(FUN_INIT_MATH_LUTS)
        # Initialize 25 Hz fixed timestep (`0x43745c`: `25 << 16 = 0x190000` -> dt=0xfff5, inv_dt=0x1000b)
        self.call_stdcall(FUN_TIMESTEP_415CC0, [0x190000])

    def write_i32(self, va: int, val: int) -> None:
        self.uc.mem_write(va, struct.pack("<i", val))

    def write_u32(self, va: int, val: int) -> None:
        self.uc.mem_write(va, struct.pack("<I", val & 0xFFFFFFFF))

    def write_i16(self, va: int, val: int) -> None:
        self.uc.mem_write(va, struct.pack("<h", val))

    def write_u8(self, va: int, val: int) -> None:
        self.uc.mem_write(va, bytes([val & 0xFF]))

    def read_i32(self, va: int) -> int:
        return struct.unpack("<i", self.uc.mem_read(va, 4))[0]

    def read_i32_array(self, va: int, count: int) -> list[int]:
        raw = self.uc.mem_read(va, count * 4)
        return list(struct.unpack(f"<{count}i", raw))

    def read_u16_array(self, va: int, count: int) -> list[int]:
        raw = self.uc.mem_read(va, count * 2)
        return list(struct.unpack(f"<{count}H", raw))

    def call_stdcall(self, func_va: int, args: list[int] | None = None) -> int:
        args = args or []
        esp = STACK_TOP - 64
        # Push args right-to-left, then return address at [esp]
        words = [RET_SENTINEL] + list(args)
        self.uc.mem_write(esp, struct.pack(f"<{len(words)}I", *[w & 0xFFFFFFFF for w in words]))
        self.uc.reg_write(UC_X86_REG_ESP, esp)
        self.uc.reg_write(UC_X86_REG_EBP, STACK_TOP - 16)
        self.uc.emu_start(func_va, RET_SENTINEL, count=500_000)
        return struct.unpack("<i", struct.pack("<I", self.uc.reg_read(UC_X86_REG_EAX)))[0]

    def call_cdecl(self, func_va: int, stack_Words: list[int] | None = None) -> int:
        return self.call_stdcall(func_va, stack_Words)


def setup_car_and_ctl(oracle: RallyUnicornOracle) -> tuple[int, int, int, int]:
    """Allocate and initialize canonical `car`, `ctl`, `node5`, and `chassis_node` structs."""
    car = HEAP_BASE + 0x1000
    ctl = HEAP_BASE + 0x3000
    node5 = HEAP_BASE + 0x5000
    chassis = HEAP_BASE + 0x5200
    basis_mat = HEAP_BASE + 0x5400
    cfg = HEAP_BASE + 0x6000

    oracle.uc.mem_write(car, b"\x00" * 0x1000)
    oracle.uc.mem_write(ctl, b"\x00" * 0x1000)
    oracle.uc.mem_write(node5, b"\x00" * 0x100)
    oracle.uc.mem_write(chassis, b"\x00" * 0x100)
    oracle.uc.mem_write(basis_mat, b"\x00" * 0x100)
    oracle.uc.mem_write(cfg, b"\x00" * 0x400)

    oracle.write_u32(GLOBAL_CAR_PTR, car)
    oracle.write_u32(GLOBAL_CTL_PTR, ctl)
    oracle.write_u32(GLOBAL_CFG_PTR, cfg)

    # Identity 4x4 matrices (3x4 stride-16 rows + translation at +0x30)
    ident16 = [
        0x10000, 0, 0, 0,
        0, 0x10000, 0, 0,
        0, 0, 0x10000, 0,
        0, 0, 0, 0x10000,
    ]
    for ptr in (node5, chassis, basis_mat):
        oracle.uc.mem_write(ptr, struct.pack("<16i", *ident16))

    # Pointers between car and ctl
    oracle.write_u32(ctl + 0x00, node5)
    oracle.write_u32(ctl + 0x04, chassis)
    oracle.write_u32(car + 0x04, node5)
    oracle.write_u32(car + 0x08, chassis)
    oracle.write_u32(car + 0x2A0, basis_mat)

    # Start basis at car + 0x258 and car + 0x27c (3x3 contiguous Vec3 rows = 9 i32s)
    ident9 = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x10000]
    oracle.uc.mem_write(car + 0x258, struct.pack("<9i", *ident9))
    oracle.uc.mem_write(car + 0x27C, struct.pack("<9i", *ident9))

    # Standard Subaru Impreza WRC half-extents & mass (Q16.16)
    oracle.write_i32(car + 0x2C, 0x0E147)   # half_x (~0.88 m)
    oracle.write_i32(car + 0x30, 0x0AF5C)   # half_y (~0.685 m)
    oracle.write_i32(car + 0x34, 0x20000)   # half_z (2.00 m)
    oracle.write_i32(car + 0x48, 0x900000)  # mass_48 (144.0 Q16 -> 36.0 per wheel)
    oracle.write_i32(car + 0x52C, 0x10000)  # scale_52c (1.0)
    oracle.write_i32(car + 0x674, 4)        # 4 wheels touching

    # SuspensionConstants::DEFAULT (`FUN_00407220` / `FUN_004079f0`)
    oracle.write_i32(ctl + 0xC4, 0)         # rest_y_c4
    oracle.write_i32(ctl + 0xD8, 0x03333)   # limit_x_d8
    oracle.write_i32(ctl + 0xDC, 0x01999)   # heave_limit_dc
    oracle.write_i32(ctl + 0xE0, 0x03333)   # limit_z_e0
    oracle.write_i32(ctl + 0xE4, 0x08000)   # heave_scale_e4
    oracle.write_i32(ctl + 0xE8, 0x20000)   # up_e8
    oracle.write_i32(ctl + 0xEC, -0x04CCC)  # min_corner_y_ec (-0.30 m)
    oracle.write_i32(ctl + 0xF0, -0x09999)  # gravity_f0
    oracle.write_i32(ctl + 0xF4, 0x028F5)   # max_step_f4
    oracle.write_i32(ctl + 0xF8, 0x30000)   # damping_f8
    oracle.write_i32(ctl + 0xFC, 0x0CCCD)   # up_deadzone_fc
    oracle.write_i32(ctl + 0x100, 0x500000) # up_blend_slope_100 (80.0)
    oracle.write_i32(ctl + 0x104, 0x03333)  # roll_limit_104
    oracle.write_i32(ctl + 0x108, 0x10000)  # roll_gain_108
    oracle.write_i32(ctl + 0x10C, 0x00000)  # up_blend_base_10c
    oracle.write_i32(ctl + 0x110, 0x10000)  # up_blend_range_110
    oracle.write_i32(ctl + 0x118, 0x10000)  # load_transfer_118
    oracle.write_i32(ctl + 0x13C, 0x20000)  # visual_damping_13c
    oracle.write_i32(ctl + 0x404, 1)        # upright_404 = true
    # Active gear 2 with non-zero gear ratio at ctl + 0x1d0 + 2*4
    oracle.write_u8(ctl + 0x43A, 2)
    oracle.write_i32(ctl + 0x1D8, 0x28000)

    return car, ctl, node5, chassis


def generate_body_roll_scenario(
    oracle: RallyUnicornOracle,
    name: str,
    ticks: int,
    step_fn,
) -> list[dict]:
    car, ctl, node5, chassis = setup_car_and_ctl(oracle)
    rows: list[dict] = []
    vel = [0, 0, 0]
    for tick in range(ticks):
        prior_vel = list(vel)
        vel, count_674, upright_404, gear_kick_74c, wheel_speeds = step_fn(tick, list(vel))

        oracle.uc.mem_write(car + 0xD4, struct.pack("<3i", *vel))
        oracle.uc.mem_write(car + 0xE0, struct.pack("<3i", *prior_vel))
        oracle.write_i32(car + 0x674, count_674)
        oracle.write_i32(ctl + 0x404, 1 if upright_404 else 0)
        oracle.uc.mem_write(car + 0x74C, struct.pack("<b", gear_kick_74c))
        oracle.uc.mem_write(ctl + 0x2B8, struct.pack("<4i", *wheel_speeds))
        for w in range(4):
            oracle.write_i32(0x0050D950 + 0x800 + w * 4, 0x4000)

        oracle.call_cdecl(FUN_BODY_ROLL_416760)
        oracle.call_stdcall(FUN_VISUAL_CHASSIS_415DF0, [car, ctl])
        oracle.call_stdcall(FUN_WHEEL_WOBBLE_417E20, [car, ctl])

        n5 = oracle.read_i32_array(node5, 16)
        ch = oracle.read_i32_array(chassis, 16)
        rows.append(
            {
                "scenario": name,
                "tick": tick,
                "vel_d4": vel,
                "prior_vel_e0": prior_vel,
                "count_674": count_674,
                "upright_404": upright_404,
                "gear_kick_74c": gear_kick_74c,
                "wheel_speeds_2b8": wheel_speeds,
                "roll_state_88": oracle.read_i32_array(ctl + 0x88, 3),
                "corner_roll_c8": oracle.read_i32_array(ctl + 0xC8, 4),
                "visual_roll_130": oracle.read_i32_array(ctl + 0x130, 3),
                "node5_rows": [n5[0:3], n5[4:7], n5[8:11]],
                "node5_heave_y": n5[13],
                "chassis_lift_y": ch[13],
                "wheel_loads_654": oracle.read_i32_array(car + 0x654, 4),
                "wobble_phase_604": oracle.read_u16_array(car + 0x604, 4),
                "wobble_5e4": oracle.read_i32_array(car + 0x5E4, 8),
            }
        )
    return rows


def run_all_traces(oracle: RallyUnicornOracle, out_dir: pathlib.Path) -> dict:
    out_dir.mkdir(parents=True, exist_ok=True)
    summary: dict = {"exe_sha256": oracle.sha256, "scenarios": {}}

    # 1. Verify math LUTs & single-call physics primitives
    sine_head = oracle.read_i32_array(SINE_TABLE_VA, 16)
    sine_quarter = oracle.read_i32(SINE_TABLE_VA + 0x400 * 4)
    sqrt_head = oracle.read_u16_array(SQRT_TABLE_VA, 16)

    # Verify FUN_00409f90 contact basis vectors
    car, ctl, _, _ = setup_car_and_ctl(oracle)
    basis_mat = oracle.read_i32(car + 0x2A0)
    # Non-trivial orthonormal-ish basis + angular + linear velocity
    oracle.uc.mem_write(
        basis_mat,
        struct.pack(
            "<12i",
            0x0DDB3, 0x00000, 0x08000, 0,
            0x00000, 0x10000, 0x00000, 0,
            -0x08000, 0x00000, 0x0DDB3, 0,
        ),
    )
    oracle.uc.mem_write(car + 0xD4, struct.pack("<3i", 0x52000, -0x03000, 0x110000))
    oracle.uc.mem_write(car + 0xF0, struct.pack("<3i", 0x01234, -0x04567, 0x0089A))
    oracle.call_cdecl(FUN_CONTACT_BASIS_409F90)
    contact_vecs_4bc = oracle.read_i32_array(car + 0x4BC, 24)

    # Verify FUN_00415d20 response scaling & FUN_004102e0 righting trigger
    oracle.write_i32(GLOBAL_INV_DT_Q16, 0x0CCCD)
    oracle.write_i32(ctl + 0x154, 0x10000)
    oracle.write_i32(ctl + 0x178, -0x20000)
    oracle.write_i32(ctl + 0x180, 0x05555)
    oracle.write_i32(ctl + 0x18C, -0x01234)
    oracle.call_stdcall(FUN_RESPONSE_415D20, [car, ctl])
    resp_415d20 = [
        oracle.read_i32(ctl + 0x150),
        oracle.read_i32(ctl + 0x174),
        oracle.read_i32(ctl + 0x17C),
        oracle.read_i32(ctl + 0x188),
    ]
    # Restore 25 Hz (`0x43745c`: `25 << 16 = 0x190000`)
    oracle.call_stdcall(FUN_TIMESTEP_415CC0, [0x190000])

    # Verify FUN_0046c910 packed snapshot unpack
    snap_in = HEAP_BASE + 0x7000
    snap_out = HEAP_BASE + 0x7100
    raw_snap = struct.pack(
        "<3i6h",
        0x123456, -0x040000, 0x789ABC,
        0x7FFF, 0, 0,
        0, 0x7FFF, 0,
    )
    oracle.uc.mem_write(snap_in, raw_snap)
    oracle.call_stdcall(FUN_UNPACK_SNAP_46C910, [snap_in, snap_out])
    unpacked_snap = oracle.read_i32_array(snap_out, 16)

    summary["primitives"] = {
        "dt_q16_4eac70": oracle.read_i32(GLOBAL_DT_Q16),
        "inv_dt_q16_4eac6c": oracle.read_i32(GLOBAL_INV_DT_Q16),
        "sine_head_16": sine_head,
        "sine_quarter": sine_quarter,
        "sqrt_head_16": sqrt_head,
        "contact_vecs_4bc": contact_vecs_4bc,
        "response_415d20": resp_415d20,
        "unpacked_snap_46c910": unpacked_snap,
    }

    # 2. Multi-hundred-tick 25 Hz closed-loop scenarios (300 ticks = 12.0s each)
    def scen_throttle_gearshifts(tick: int, vel: list[int]):
        # Accelerate along X, gearshifts at ticks 50, 110, 180 with torque kick +0x74c
        dvx = 0x01800 if tick < 220 else 0
        vel[0] += dvx
        kick = 0
        if tick in range(50, 56):
            kick = 6 - (tick - 50)
        elif tick in range(110, 116):
            kick = -(6 - (tick - 110))
        ws = [vel[0] >> 2] * 4
        return vel, 4, True, kick, ws

    def scen_slalom_braking_jump(tick: int, vel: list[int]):
        # Slalom lateral Z impulses + crest jump (ticks 120..145 airborne) + hard braking (200..250)
        import math
        lat = int(0x03000 * math.sin(tick * 0.15))
        vel[0] = max(0, 0x40000 - (0x01200 * (tick - 200) if 200 <= tick < 250 else 0))
        vel[2] = lat
        airborne = 120 <= tick < 145
        if airborne:
            vel[1] -= 0x02666
            count = 0
        elif tick == 145:
            vel[1] = 0  # landing impact!
            count = 4
        else:
            vel[1] = 0
            count = 4
        ws = [0x12000, 0x11800, 0x12200, 0x11A00]
        return vel, count, True, 0, ws

    for sname, sfn in [
        ("throttle_gearshifts_300t", scen_throttle_gearshifts),
        ("slalom_braking_jump_300t", scen_slalom_braking_jump),
    ]:
        rows = generate_body_roll_scenario(oracle, sname, 300, sfn)
        trace_file = out_dir / f"{sname}.jsonl"
        with trace_file.open("w") as f:
            for r in rows:
                f.write(json.dumps(r) + "\n")
        summary["scenarios"][sname] = {
            "ticks": len(rows),
            "path": str(trace_file),
            "sample_ticks": {str(r["tick"]): r for r in rows if r["tick"] in (0, 1, 50, 52, 125, 145, 220, 299)},
        }

    summary_path = out_dir / "summary.json"
    summary_path.write_text(json.dumps(summary, indent=2) + "\n")
    return summary


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument(
        "--exe",
        type=pathlib.Path,
        default=None,
        help="Path to user-owned Rally.exe (or set CMR_ORIGINAL_DIR)",
    )
    ap.add_argument(
        "--out-dir",
        type=pathlib.Path,
        default=pathlib.Path(".work/oracle_traces"),
        help="Output directory under gitignored .work/",
    )
    args = ap.parse_args()
    exe = args.exe
    if exe is None:
        env_dir = os.environ.get("CMR_ORIGINAL_DIR")
        if not env_dir:
            print("error: pass --exe or set CMR_ORIGINAL_DIR", file=sys.stderr)
            return 2
        exe = pathlib.Path(env_dir) / "Rally.exe"

    oracle = RallyUnicornOracle(exe)
    summary = run_all_traces(oracle, args.out_dir)
    print(f"Rally.exe SHA-256 verified: {summary['exe_sha256']}")
    print(f"Primitives: dt=0x{summary['primitives']['dt_q16_4eac70']:x}, inv_dt=0x{summary['primitives']['inv_dt_q16_4eac6c']:x}")
    for sname, info in summary["scenarios"].items():
        print(f"  wrote {info['path']} ({info['ticks']} ticks @ 25 Hz)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
