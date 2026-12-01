//! 3D in-car driver cockpit interior, steering wheel, driver arms, and windscreen
//! wipers (`FUN_004447d0`, `FUN_00444bd0`, `FUN_00445390`, `FUN_00445c80`,
//! `FUN_00445f70`, `FUN_004469c0`, `FUN_00447cf0`).
//!
//! Verified against EU `Rally.exe` (`0eb6ea96…`) raw x86 disassembly and Unicorn
//! execution of `FUN_00445390(car_id, slot)` across all 14 cars (`0..=13`):
//! - Camera mode `3` (`FUN_00436347 -> FUN_00444770`, evaluated per frame by
//!   `FUN_0043664c -> FUN_004447d0`) is the 3D driver-seat cockpit camera.
//! - `FUN_00444bd0` + `FUN_00445390` load up to 6 `.C3D` scene-graph models from
//!   `Game/Objects/Cars/Interiors/` parented to Node 5 (`[car + 0x04]`):
//!   1. Dashboard/interior shell (`SUBARUDO.C3D`, `SEAT.C3D`, …, `CELICA.C3D`) at `[0, 0, 0]`.
//!   2. Steering wheel (`WHEEL5.C3D`, `WHEEL.C3D`, `WHEEL3.C3D`, `WHEEL7.C3D`, `M4RWHL.C3D`)
//!      at `wheel_pos` (`0x559db0`).
//!   3. Driver left & right arms (`LARM*.C3D`, `RARM*.C3D`, `M4RLARM.C3D`, `M4RRARM.C3D`)
//!      attached to the steering wheel rim (`radius = 0x2312` at `0x4ef10c`, hand spread
//!      `+-0x226` BAM) with gear-change / handbrake reach interpolation (`FUN_00445f70`).
//!   4. Left & right windscreen wipers (`WIPER37.C3D`, omitted on `car_id == 12` Metro 6R4)
//!      at `0x4eeed8[car]` and `0x4eee30[car]`, sweeping along the 30-entry curve in
//!      `FUN_004469c0` during rain (`weather == 3`) or snow (`weather == 4`).
//! - `FUN_00444ba0` (`0x444bb2`) sets the cockpit near clip plane to `0x1999` (`0.1 m`) so
//!   the steering wheel (`0.334 m` ahead of the eye) and arms never near-clip.

use crate::c3d_camera::matmul_q16;
use crate::fixed_point::{TRIG_TABLE_LEN, Vec3};
use crate::tumble::{length, q, raw, vec};
use crate::vehicle_dynamics::{axis_angle_matrix, transform_by_matrix};
use crate::wheel_animation::{IDENTITY_ROWS, rotate_node_rows};

const ONE: i32 = 0x1_0000;

/// Cockpit near clip plane (`0x444bb2`: `cam +0x4c = 0x1999` Q16.16 = `0.09999 m`).
pub const COCKPIT_Z_NEAR: f32 = 0x1999 as f32 / 65_536.0;

/// Steering wheel rim hand-attachment radius (`0x4ef10c`: `0x2312` Q16.16 = `0.137 m`).
pub const WHEEL_RIM_RADIUS_Q16: i32 = 0x2312;

/// Toyota Corolla (`car_id == 9`) sequential gearstick target (`0x4eed68..0x4eed70`).
pub const COROLLA_STICK_TARGET_Q16: [i32; 3] = [26_062, 17_694, -1_310];

/// 30-entry wiper sweep curve on stack `[esp+0x00..0x3c]` in `FUN_004469c0` (`0x4469c8..0x446a9d`).
pub const WIPER_CURVE_30: [i16; 30] = [
    0x002f, 0x0032, 0x0040, 0x0070, 0x00b1, 0x00ee, 0x0164, 0x01dd, 0x020d, 0x0335, 0x046d, 0x050b,
    0x0596, 0x05e6, 0x0630, 0x05fa, 0x0543, 0x04c7, 0x03d9, 0x031b, 0x0282, 0x01e8, 0x0162, 0x0112,
    0x00ce, 0x0096, 0x007d, 0x0055, 0x003f, 0x0035,
];

/// Static per-car 3D cockpit specification extracted verbatim from `FUN_00445390` + `.rdata`
/// (`0x4eecc0..0x4ef0d8`) via Unicorn execution on canonical EU `Rally.exe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CockpitCarSpec {
    pub dash_c3d: &'static str,
    pub wheel_c3d: &'static str,
    /// Loaded into `0x5594c8` (`0x5592b4` path buffer in `FUN_00445390`).
    pub arm_slot_a_c3d: &'static str,
    /// Loaded into `0x559248` (`0x559508` path buffer in `FUN_00445390`).
    pub arm_slot_b_c3d: &'static str,
    pub wiper_c3d: &'static str,
    /// `0x55937c != 0`: right-hand drive (`false` only on car `5`, Ford Escort Mk2).
    pub right_hand_drive: bool,
    /// `car_id != 12` (`0x444e3a` / `0x445e40`): Metro 6R4 hides windscreen wipers.
    pub has_wipers: bool,
    /// `0x559db0`: steering wheel hub position in Node-5 car coordinates.
    pub wheel_pos_q16: [i32; 3],
    /// `0x55a1b0`: driver eye camera position in Node-5 car coordinates (`wheel_pos + (-21895, 16359, 0)`).
    pub camera_pos_q16: [i32; 3],
    /// `0x4eeed8`: primary wiper pivot in Node-5 car coordinates.
    pub wiper1_pos_q16: [i32; 3],
    /// `0x4eee30`: secondary wiper pivot in Node-5 car coordinates.
    pub wiper2_pos_q16: [i32; 3],
    /// `0x4eeff0`: primary wiper base BAM angles `[a0, a1, a2]`.
    pub wiper1_rest_angles: [i16; 3],
    /// `0x4eef80`: secondary wiper base BAM angles `[a0, a1, a2]`.
    pub wiper2_rest_angles: [i16; 3],
    /// `0x4ef098`: primary wiper sweep gain (`/ 100`).
    pub wiper1_gain: i32,
    /// `0x4ef060`: secondary wiper sweep gain (`/ 100`).
    pub wiper2_gain: i32,
}

/// All 14 playable/bonus cars (`0..=13`) from `FUN_00445390`.
pub const COCKPIT_SPECS: [CockpitCarSpec; 14] = [
    // 0: Subaru Impreza WRC
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/Subarudo.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL5.C3D",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMRED.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMRED.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [12_064, 16_408, 24_051],
        camera_pos_q16: [-9_831, 32_767, 24_051],
        wiper1_pos_q16: [60_904, 16_013, 4_500],
        wiper2_pos_q16: [60_904, 16_013, 42_031],
        wiper1_rest_angles: [983, 4, 597],
        wiper2_rest_angles: [983, 4, 547],
        wiper1_gain: 80,
        wiper2_gain: 60,
    },
    // 1: Seat Ibiza Kit Car
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/SEAT.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMYEL.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMYEL.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [24_752, 14_442, 20_507],
        camera_pos_q16: [2_857, 30_801, 20_507],
        wiper1_pos_q16: [60_904, 16_013, 4_500],
        wiper2_pos_q16: [55_904, 14_013, 42_031],
        wiper1_rest_angles: [983, 4, 597],
        wiper2_rest_angles: [1_083, 4, 507],
        wiper1_gain: 80,
        wiper2_gain: 54,
    },
    // 2: Skoda Felicia Kit Car
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/SKODA.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMGRE.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMGRE.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [29_994, 8_544, 22_145],
        camera_pos_q16: [8_099, 24_903, 22_145],
        wiper1_pos_q16: [60_904, 14_013, 4_000],
        wiper2_pos_q16: [60_904, 13_013, 40_031],
        wiper1_rest_angles: [983, 4, 597],
        wiper2_rest_angles: [983, 4, 547],
        wiper1_gain: 80,
        wiper2_gain: 60,
    },
    // 3: Audi Quattro S1
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/AUDI.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLK.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLK.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [15_577, 15_753, 20_835],
        camera_pos_q16: [-6_318, 32_112, 20_835],
        wiper1_pos_q16: [55_904, 13_013, 4_500],
        wiper2_pos_q16: [54_904, 13_013, 40_031],
        wiper1_rest_angles: [983, 4, 397],
        wiper2_rest_angles: [983, 4, 347],
        wiper1_gain: 80,
        wiper2_gain: 66,
    },
    // 4: Ford RS200
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/RS200.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLU.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLU.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [12_300, 8_544, 21_490],
        camera_pos_q16: [-9_595, 24_903, 21_490],
        wiper1_pos_q16: [54_904, 12_013, 4_000],
        wiper2_pos_q16: [52_904, 11_013, 40_031],
        wiper1_rest_angles: [983, 4, 447],
        wiper2_rest_angles: [983, 4, 447],
        wiper1_gain: 80,
        wiper2_gain: 63,
    },
    // 5: Ford Escort Mk2 (Left-Hand Drive!)
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/MK2.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLU.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLU.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: false,
        has_wipers: true,
        wheel_pos_q16: [12_300, 14_442, -21_818],
        camera_pos_q16: [-9_595, 30_801, -21_818],
        wiper1_pos_q16: [52_904, 16_013, -40_031],
        wiper2_pos_q16: [52_904, 16_013, 4_000],
        wiper1_rest_angles: [3_011, 4, 447],
        wiper2_rest_angles: [3_011, 4, 397],
        wiper1_gain: -60,
        wiper2_gain: -80,
    },
    // 6: Mitsubishi Lancer Evolution IV
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/MITSUB.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL5.C3D",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMRED.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMRED.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [22_130, 13_131, 20_835],
        camera_pos_q16: [235, 29_490, 20_835],
        wiper1_pos_q16: [62_904, 16_013, 4_500],
        wiper2_pos_q16: [60_904, 16_013, 42_031],
        wiper1_rest_angles: [983, -146, 597],
        wiper2_rest_angles: [983, -146, 547],
        wiper1_gain: 85,
        wiper2_gain: 69,
    },
    // 7: VW Golf GTI Kit Car
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/golf.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL7.C3D",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMRED.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMRED.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [24_752, 12_476, 22_473],
        camera_pos_q16: [2_857, 28_835, 22_473],
        wiper1_pos_q16: [60_904, 16_013, 4_500],
        wiper2_pos_q16: [60_904, 14_013, 42_031],
        wiper1_rest_angles: [983, -46, 597],
        wiper2_rest_angles: [1_083, -46, 547],
        wiper1_gain: 80,
        wiper2_gain: 53,
    },
    // 8: Lancia Delta Integrale
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/Lancia.c3d",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLK.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLK.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [24_752, 14_442, 22_473],
        camera_pos_q16: [2_857, 30_801, 22_473],
        wiper1_pos_q16: [60_904, 14_013, 4_500],
        wiper2_pos_q16: [58_904, 12_013, 40_031],
        wiper1_rest_angles: [983, 4, 447],
        wiper2_rest_angles: [1_083, 4, 397],
        wiper1_gain: 80,
        wiper2_gain: 60,
    },
    // 9: Toyota Corolla WRC
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/TOYOTA.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLK.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLK.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [12_300, 14_442, 17_230],
        camera_pos_q16: [-9_595, 30_801, 17_230],
        wiper1_pos_q16: [54_904, 13_013, 4_500],
        wiper2_pos_q16: [54_904, 13_013, 42_031],
        wiper1_rest_angles: [983, 4, 597],
        wiper2_rest_angles: [983, 4, 547],
        wiper1_gain: 80,
        wiper2_gain: 65,
    },
    // 10: Ford Escort WRC
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/CSWRTH.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLU.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLU.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [16_232, 13_131, 21_818],
        camera_pos_q16: [-5_663, 29_490, 21_818],
        wiper1_pos_q16: [54_904, 11_013, 4_500],
        wiper2_pos_q16: [54_904, 11_013, 42_031],
        wiper1_rest_angles: [983, 4, 447],
        wiper2_rest_angles: [983, 4, 397],
        wiper1_gain: 80,
        wiper2_gain: 65,
    },
    // 11: Renault Maxi Megane
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/MEGNE.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL5.C3D",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMYEL.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMYEL.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [9_678, 17_719, 21_162],
        camera_pos_q16: [-12_217, 34_078, 21_162],
        wiper1_pos_q16: [54_904, 15_013, 4_500],
        wiper2_pos_q16: [54_904, 15_013, 42_031],
        wiper1_rest_angles: [983, 4, 487],
        wiper2_rest_angles: [983, 4, 437],
        wiper1_gain: 80,
        wiper2_gain: 65,
    },
    // 12: MG Metro 6R4
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/M4RInt.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/M4RWhl.C3D",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/M4RRArm.c3d",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/M4RLArm.c3d",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: false,
        wheel_pos_q16: [49_000, 12_476, 0],
        camera_pos_q16: [27_105, 28_835, 0],
        wiper1_pos_q16: [54_904, 15_013, 4_500],
        wiper2_pos_q16: [54_904, 15_013, 42_031],
        wiper1_rest_angles: [983, 4, 487],
        wiper2_rest_angles: [983, 4, 437],
        wiper1_gain: 80,
        wiper2_gain: 65,
    },
    // 13: Toyota Celica GT-Four
    CockpitCarSpec {
        dash_c3d: "Game/Objects/Cars/Interiors/CELICA.C3D",
        wheel_c3d: "Game/Objects/Cars/Interiors/WHEEL3.c3d",
        arm_slot_a_c3d: "Game/Objects/Cars/Interiors/RARMBLK.C3D",
        arm_slot_b_c3d: "Game/Objects/Cars/Interiors/LARMBLK.C3D",
        wiper_c3d: "Game/Objects/Cars/Interiors/WIPER37.C3D",
        right_hand_drive: true,
        has_wipers: true,
        wheel_pos_q16: [29_339, 9_199, 23_128],
        camera_pos_q16: [7_444, 25_558, 23_128],
        wiper1_pos_q16: [54_904, 15_013, 4_500],
        wiper2_pos_q16: [54_904, 15_013, 42_031],
        wiper1_rest_angles: [983, 4, 487],
        wiper2_rest_angles: [983, 4, 437],
        wiper1_gain: 80,
        wiper2_gain: 65,
    },
];

/// Look up the 3D cockpit spec for `car_id` (`0..=13`, clamping out-of-range IDs to `0`).
#[must_use]
pub fn cockpit_spec_for_car(car_id: u8) -> &'static CockpitCarSpec {
    COCKPIT_SPECS
        .get(usize::from(car_id))
        .unwrap_or(&COCKPIT_SPECS[0])
}

/// Map a 3-character car code (e.g. `"sub"`, `"sea"`, `"sko"`, `"aud"`, `"rs2"`,
/// `"mk2"`, `"mit"`, `"gol"`, `"lan"`, `"toy"`, `"csw"`, `"meg"`, `"m4r"`, `"cel"`)
/// to its canonical `car_id` (`0..=13`).
#[must_use]
pub fn car_id_from_code(car_code: &str) -> u8 {
    let lower = car_code.trim().to_ascii_lowercase();
    match lower.as_str() {
        "sub" | "subaru" => 0,
        "sea" | "seat" => 1,
        "sko" | "skoda" => 2,
        "aud" | "audi" => 3,
        "rs2" | "rs200" => 4,
        "mk2" => 5,
        "mit" | "mitsub" => 6,
        "gol" | "golf" => 7,
        "lan" | "lancia" => 8,
        "toy" | "toyota" => 9,
        "csw" | "esc" | "cswrth" => 10,
        "meg" | "megne" => 11,
        "m4r" | "6r4" => 12,
        "cel" | "celica" => 13,
        _ => 0,
    }
}

/// Posed local transforms (relative to Node 5 `body_world`) for all cockpit `.C3D` parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CockpitPosedLocals {
    pub dash_local: [i32; 16],
    pub wheel_local: [i32; 16],
    pub arm_a_local: [i32; 16],
    pub arm_b_local: [i32; 16],
    pub wiper1_local: Option<[i32; 16]>,
    pub wiper2_local: Option<[i32; 16]>,
}

/// Per-frame inputs to `CockpitInteriorState::step_4447d0`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CockpitStepInput {
    /// `ctl +0x3e0` or `+0x3e2` steering angle in BAM (`-0x400..0x400`).
    pub steer_angle_bam: i16,
    /// `ctl +0x40c == 1`: gear shift currently in flight.
    pub shifting_gear: bool,
    /// `ctl +0x462`: shift direction (`2` = upshift, else downshift).
    pub shift_direction: u8,
    /// `ctl +0x30c != 0`: handbrake engaged.
    pub handbrake_active: bool,
    /// Wet precipitation active (`DAT_0082a374 == 3 || == 4`: rain or snow).
    pub wet_weather: bool,
    /// Heavy precipitation (`DAT_0082a38c == 1`).
    pub heavy_rain: bool,
    /// Car is exposed to sky (`DAT_0082a384 != 0`, i.e. not under cover).
    pub sky_exposed: bool,
    /// `cfg[0x24] & 0x80`: alternate arm posture flag.
    pub alt_arm_posture: bool,
}

/// Stateful per-car 3D cockpit animation (`0x559158..0x55a3c8` in `Rally.exe`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CockpitInteriorState {
    pub car_id: u8,
    /// `0x55a338`: current steering wheel BAM angle.
    pub steer_bam: i16,
    /// `0x559f0c`: wiper phase counter (`0..30` normal, `0..60` heavy).
    pub wiper_phase: i32,
    /// `0x5594e8`: shifting arm state (`0` = on wheel, `1` = reaching to stick,
    /// `2` = holding stick, `3` = returning to wheel).
    pub shift_state: u8,
    /// `0x559d70`: stick hold countdown ticks.
    pub hold_ticks: i32,
    /// `0x55a270`: latched shift direction (`2` = upshift).
    pub latched_shift_dir: u8,
    /// `0x55a348`: current shifting-arm hand translation.
    pub shift_arm_pos_q16: [i32; 3],
    /// `0x55a210`: target stick/handbrake translation.
    pub shift_target_pos_q16: [i32; 3],
}

impl CockpitInteriorState {
    #[must_use]
    pub fn new(car_id: u8) -> Self {
        let target = if car_id == 9 {
            COROLLA_STICK_TARGET_Q16
        } else {
            [0, 0, 0]
        };
        Self {
            car_id,
            steer_bam: 0,
            wiper_phase: 0,
            shift_state: 0,
            hold_ticks: 0,
            latched_shift_dir: 0,
            shift_arm_pos_q16: [0, 0, 0],
            shift_target_pos_q16: target,
        }
    }

    /// Step steering wheel, wipers (`FUN_004469c0`), and driver arms (`FUN_00445f70`),
    /// returning the local Node-5 child matrices for each cockpit `.C3D` part.
    #[must_use]
    pub fn step_4447d0(
        &mut self,
        input: CockpitStepInput,
        trig: &[i32; TRIG_TABLE_LEN],
    ) -> CockpitPosedLocals {
        let spec = cockpit_spec_for_car(self.car_id);
        self.steer_bam = input.steer_angle_bam;

        // 1. Dashboard at identity (`0x444cb3..0x444cd5`).
        let dash_local = pose_from_angles_and_pos([0, 0, 0], [0, 0, 0], trig);

        // 2. Steering wheel (`0x44480b..0x444835` & `0x444947..0x444953`):
        // angles = `[steer_bam + 0x400, 0x800, 0]` at `spec.wheel_pos_q16`.
        let wheel_angles = [self.steer_bam.wrapping_add(0x400), 0x800, 0];
        let wheel_local = pose_from_angles_and_pos(wheel_angles, spec.wheel_pos_q16, trig);

        // 3. Windscreen wipers (`FUN_004469c0`, `0x4469c0..0x446c08`).
        let (wiper1_local, wiper2_local) = if spec.has_wipers {
            let curve = self.step_wiper_curve_4469c0(
                input.wet_weather,
                input.heavy_rain,
                input.sky_exposed,
            );
            let delta1 = ((spec.wiper1_gain * i32::from(curve)) / 100) as i16;
            let delta2 = ((spec.wiper2_gain * i32::from(curve)) / 100) as i16;
            let w1_ang = [
                spec.wiper1_rest_angles[0].wrapping_add(delta1),
                spec.wiper1_rest_angles[1],
                spec.wiper1_rest_angles[2],
            ];
            let w2_ang = [
                spec.wiper2_rest_angles[0].wrapping_add(delta2),
                spec.wiper2_rest_angles[1],
                spec.wiper2_rest_angles[2],
            ];
            (
                Some(pose_from_angles_and_pos(w1_ang, spec.wiper1_pos_q16, trig)),
                Some(pose_from_angles_and_pos(w2_ang, spec.wiper2_pos_q16, trig)),
            )
        } else {
            (None, None)
        };

        // 4. Driver arms (`FUN_00445f70`, `0x445f70..0x4469bc`).
        // `arm_slot_a` (`0x5594c8`) is RARM*, `arm_slot_b` (`0x559248`) is LARM*.
        // In `0x445f85..0x445fc0`:
        // - If RHD (`right_hand_drive == true`): `steady_arm` = slot B (`LARM*`? No: `[ebp-0x10] = 0x559248` = slot B,
        //   `[ebp-0x4] = 0x5594c8` = slot A!), `hand_spread = +0x226`.
        // - If LHD (`right_hand_drive == false`): `steady_arm` = slot A (`0x5594c8`),
        //   `shift_arm` = slot B (`0x559248`), `hand_spread = -0x226`.
        let hand_spread: i16 = if spec.right_hand_drive { 0x226 } else { -0x226 };
        let steady_rim_angle = if input.alt_arm_posture {
            self.steer_bam.wrapping_sub(hand_spread).wrapping_add(0x738)
        } else {
            self.steer_bam.wrapping_sub(hand_spread)
        };
        let steady_pos = wheel_rim_hand_pos(spec.wheel_pos_q16, steady_rim_angle, trig);
        let steady_angles = if input.alt_arm_posture {
            [0x3b1, 0x526, -0xcf]
        } else {
            [self.steer_bam.wrapping_add(0x400), 0x800, -0x100]
        };
        let steady_local = pose_from_angles_and_pos(steady_angles, steady_pos, trig);

        if input.shifting_gear || input.handbrake_active {
            self.shift_state = 1;
            self.latched_shift_dir = input.shift_direction;
            if self.car_id == 9 {
                self.shift_target_pos_q16 = if input.shifting_gear {
                    COROLLA_STICK_TARGET_Q16
                } else {
                    [0, 0, 0]
                };
            }
        }

        let shift_rim_pos = wheel_rim_hand_pos(
            spec.wheel_pos_q16,
            self.steer_bam.wrapping_add(hand_spread),
            trig,
        );
        let shift_wheel_angles = if input.alt_arm_posture {
            [(self.steer_bam >> 1).wrapping_add(0x47d), 0x5d9, 0x00bd]
        } else {
            [self.steer_bam.wrapping_add(0x400), 0x800, -0x100]
        };

        let shift_local = match self.shift_state {
            0 => {
                self.shift_arm_pos_q16 = shift_rim_pos;
                pose_from_angles_and_pos(shift_wheel_angles, shift_rim_pos, trig)
            }
            1 => {
                let arrived =
                    step_point_toward(&mut self.shift_arm_pos_q16, self.shift_target_pos_q16);
                if arrived {
                    self.shift_state = 2;
                    self.hold_ticks = if self.car_id == 9 { 9 } else { 0 };
                }
                pose_from_angles_and_pos(shift_wheel_angles, self.shift_arm_pos_q16, trig)
            }
            2 => {
                self.hold_ticks -= 1;
                if self.car_id == 9 && self.hold_ticks > 7 {
                    let dx = if self.latched_shift_dir == 2 {
                        0x7ae
                    } else {
                        -0x7ae
                    };
                    self.shift_arm_pos_q16[0] = self.shift_arm_pos_q16[0].wrapping_add(dx);
                    self.shift_arm_pos_q16[1] = self.shift_arm_pos_q16[1].wrapping_sub(0x28f);
                }
                if self.hold_ticks <= 0 {
                    self.shift_state = 3;
                }
                pose_from_angles_and_pos(shift_wheel_angles, self.shift_arm_pos_q16, trig)
            }
            _ => {
                let arrived = step_point_toward(&mut self.shift_arm_pos_q16, shift_rim_pos);
                if arrived {
                    self.shift_state = 0;
                }
                pose_from_angles_and_pos(shift_wheel_angles, self.shift_arm_pos_q16, trig)
            }
        };

        let (arm_a_local, arm_b_local) = if spec.right_hand_drive {
            (shift_local, steady_local)
        } else {
            (steady_local, shift_local)
        };

        CockpitPosedLocals {
            dash_local,
            wheel_local,
            arm_a_local,
            arm_b_local,
            wiper1_local,
            wiper2_local,
        }
    }

    fn step_wiper_curve_4469c0(
        &mut self,
        wet_weather: bool,
        heavy_rain: bool,
        sky_exposed: bool,
    ) -> i16 {
        if !wet_weather {
            return WIPER_CURVE_30[0];
        }
        if heavy_rain {
            if sky_exposed {
                self.wiper_phase = (self.wiper_phase + 3) % 60;
            } else if self.wiper_phase != 0 {
                self.wiper_phase += 3;
                if self.wiper_phase >= 60 {
                    self.wiper_phase = 0;
                }
            }
            let idx = ((self.wiper_phase / 2).clamp(0, 29)) as usize;
            WIPER_CURVE_30[idx]
        } else {
            if sky_exposed {
                self.wiper_phase = (self.wiper_phase + 1) % 30;
            } else if self.wiper_phase != 0 {
                self.wiper_phase += 1;
                if self.wiper_phase >= 30 {
                    self.wiper_phase = 0;
                }
            }
            let idx = (self.wiper_phase.clamp(0, 29)) as usize;
            WIPER_CURVE_30[idx]
        }
    }
}

/// Build the 3D driver-seat cockpit camera world matrix (`FUN_00447cf0`, `0x447d7b..0x447daf`)
/// from Node 5's world transform (`body_world = car_model_world * body_local`) and `car_id`:
/// - Local camera eye is `spec.camera_pos_q16` (`0x55a1b0`).
/// - Local camera basis maps camera right -> `-Z`, camera up -> `+Y`, camera forward -> `+X`
///   (`[0, 0, -1; 0, 1, 0; 1, 0, 0]` in `0x447d87..0x447da8`).
#[must_use]
pub fn cockpit_camera_world_447cf0(body_world: &[i32; 16], car_id: u8) -> [i32; 16] {
    let spec = cockpit_spec_for_car(car_id);
    let cam_local = [
        0,
        0,
        -ONE,
        0,
        0,
        ONE,
        0,
        0,
        ONE,
        0,
        0,
        0,
        spec.camera_pos_q16[0],
        spec.camera_pos_q16[1],
        spec.camera_pos_q16[2],
        ONE,
    ];
    matmul_q16(&cam_local, body_world)
}

fn wheel_rim_hand_pos(
    wheel_pos: [i32; 3],
    angle_bam: i16,
    trig: &[i32; TRIG_TABLE_LEN],
) -> [i32; 3] {
    let axis = vec([-ONE, 0, 0]);
    let up_vec = vec([0, ONE, 0]);
    let rotated: Vec3 = axis_angle_matrix(axis, angle_bam, trig)
        .map_or(up_vec, |mat| transform_by_matrix(up_vec, &mat));
    let r = raw(rotated);
    [
        wheel_pos[0].wrapping_add(q(r[0], WHEEL_RIM_RADIUS_Q16)),
        wheel_pos[1].wrapping_add(q(r[1], WHEEL_RIM_RADIUS_Q16)),
        wheel_pos[2].wrapping_add(q(r[2], WHEEL_RIM_RADIUS_Q16)),
    ]
}

fn step_point_toward(pos: &mut [i32; 3], target: [i32; 3]) -> bool {
    let delta = [
        target[0].wrapping_sub(pos[0]),
        target[1].wrapping_sub(pos[1]),
        target[2].wrapping_sub(pos[2]),
    ];
    let dist = length(vec(delta));
    if dist <= 0xa3d {
        *pos = target;
        return true;
    }
    let inv_dist = ((1_i64 << 32) / i64::from(dist)) as i32;
    let step = [
        q(q(delta[0], inv_dist), 0xa3d),
        q(q(delta[1], inv_dist), 0xa3d),
        q(q(delta[2], inv_dist), 0xa3d),
    ];
    pos[0] = pos[0].wrapping_add(step[0]);
    pos[1] = pos[1].wrapping_add(step[1]);
    pos[2] = pos[2].wrapping_add(step[2]);
    dist <= 0x83
}

fn pose_from_angles_and_pos(
    angles: [i16; 3],
    pos: [i32; 3],
    trig: &[i32; TRIG_TABLE_LEN],
) -> [i32; 16] {
    let rest = IDENTITY_ROWS.map(vec);
    let rows = rotate_node_rows(rest, angles, trig).unwrap_or(rest);
    let [r0, r1, r2] = rows.map(raw);
    [
        r0[0], r0[1], r0[2], 0, r1[0], r1[1], r1[2], 0, r2[0], r2[1], r2[2], 0, pos[0], pos[1],
        pos[2], ONE,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed_point::build_sine_table;

    #[test]
    fn all_14_cockpit_specs_preserve_camera_offset_and_lhd_mk2() {
        assert_eq!(COCKPIT_SPECS.len(), 14);
        for (idx, spec) in COCKPIT_SPECS.iter().enumerate() {
            // `0x44539b..0x4453ed`: camera_pos = wheel_pos + (-21895, +16359, 0).
            assert_eq!(spec.camera_pos_q16[0], spec.wheel_pos_q16[0] - 21_895);
            assert_eq!(spec.camera_pos_q16[1], spec.wheel_pos_q16[1] + 16_359);
            assert_eq!(spec.camera_pos_q16[2], spec.wheel_pos_q16[2]);
            assert_eq!(spec.right_hand_drive, idx != 5);
            assert_eq!(spec.has_wipers, idx != 12);
        }
    }

    #[test]
    fn steering_wipers_and_gearshift_arm_follow_binary_state_machine() {
        let trig = build_sine_table();
        let mut state = CockpitInteriorState::new(0);
        let rest = state.step_4447d0(CockpitStepInput::default(), &trig);
        assert_eq!(&rest.wheel_local[12..15], &[12_064, 16_408, 24_051]);
        assert!(rest.wiper1_local.is_some());

        // Turning steering wheel rotates both wheel_local and hand rim attachments.
        let steered = state.step_4447d0(
            CockpitStepInput {
                steer_angle_bam: 0x180,
                wet_weather: true,
                sky_exposed: true,
                ..CockpitStepInput::default()
            },
            &trig,
        );
        assert_ne!(steered.wheel_local[5], rest.wheel_local[5]);
        assert_ne!(steered.arm_b_local[13], rest.arm_b_local[13]);
        assert_ne!(steered.wiper1_local, rest.wiper1_local);

        // Gear shift pulls the RHD left arm (`arm_a_local`) off the rim and returns it.
        let shifting = state.step_4447d0(
            CockpitStepInput {
                steer_angle_bam: 0x180,
                shifting_gear: true,
                shift_direction: 2,
                ..CockpitStepInput::default()
            },
            &trig,
        );
        assert_eq!(state.shift_state, 1);
        assert_ne!(&shifting.arm_a_local[12..15], &steered.arm_a_local[12..15]);
        for _ in 0..40 {
            let _ = state.step_4447d0(
                CockpitStepInput {
                    steer_angle_bam: 0x180,
                    ..CockpitStepInput::default()
                },
                &trig,
            );
        }
        assert_eq!(state.shift_state, 0);
    }

    #[test]
    fn cockpit_camera_world_faces_model_forward_and_places_eye_in_seat() {
        let identity = [
            ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE, 0, 0x10_0000, 0x2_0000, -0x5_0000, ONE,
        ];
        let cam = cockpit_camera_world_447cf0(&identity, 0);
        // Col 0 = [0, 0, -1], Col 1 = [0, 1, 0], Col 2 (forward) = [1, 0, 0].
        assert_eq!(&cam[0..3], &[0, 0, -ONE]);
        assert_eq!(&cam[4..7], &[0, ONE, 0]);
        assert_eq!(&cam[8..11], &[ONE, 0, 0]);
        assert_eq!(
            &cam[12..15],
            &[0x10_0000 - 9_831, 0x2_0000 + 32_767, -0x5_0000 + 24_051,]
        );
    }
}
