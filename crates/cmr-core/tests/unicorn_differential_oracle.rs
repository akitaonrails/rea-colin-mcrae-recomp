//! 25 Hz Differential Lockstep Oracle against `Rally.exe` (EU v1.5, SHA-256 `0eb6ea96…`).
//!
//! - Always runs redistributable golden numerical vectors produced by executing
//!   `Rally.exe`'s unmodified x86/x87 instructions in Unicorn (`scripts/unicorn_oracle.py`).
//! - When `.work/oracle_traces/*.jsonl` is present locally, additionally diffs
//!   all 600 ticks of closed-loop 25 Hz body-roll, weight-transfer wheel loads,
//!   Node-5 visual roll/heave/gearshift-kick, and wheel wobble tick-for-tick!

use std::path::Path;

use cmr_core::fixed_point::{Fixed16, Vec3, build_sine_table};
use cmr_core::replay::SnapshotKeyframe;
use cmr_core::vehicle_dynamics::{
    ContactBasisInput, build_contact_basis_vectors, scale_contact_response_words,
};
use cmr_core::wheel_animation::{
    BodyRollInput, SuspensionConstants, WheelAnimationState, step_body_roll_416760,
    step_visual_chassis_415df0, wobble_step,
};

#[test]
fn rally_exe_unicorn_math_luts_and_physics_primitives_match_bit_for_bit() {
    // 1. Exact first 16 entries + quarter-turn of `FUN_0048fba0` (`0x82d380`)
    let expected_sine_head_16: [i32; 16] = [
        0, 100, 201, 301, 402, 502, 603, 703, 804, 904, 1005, 1105, 1206, 1306, 1407, 1507,
    ];
    let sine = build_sine_table();
    assert_eq!(&sine[..16], &expected_sine_head_16);
    assert_eq!(sine[0x400], 65536);

    // 2. Exact `FUN_00415d20` response scaling at `DAT_004eac6c = 0x0cccd`
    let scaled = scale_contact_response_words(
        [
            Fixed16::from_raw(0x1_0000),
            Fixed16::from_raw(-0x2_0000),
            Fixed16::from_raw(0x0_5555),
            Fixed16::from_raw(-0x0_1234),
        ],
        Fixed16::from_raw(0x0_cccd),
    );
    assert_eq!(
        scaled.map(Fixed16::raw),
        [52429, -104858, 17476, -3729],
        "FUN_00415d20 must match Rally.exe imul+shrd 16 bit-for-bit"
    );

    // 3. Exact `FUN_00409f90` 24-dword contact basis vectors (`car + 0x4bc..+0x518`)
    let contact = build_contact_basis_vectors(ContactBasisInput {
        rows: [
            Vec3::new(
                Fixed16::from_raw(0x0_ddb3),
                Fixed16::ZERO,
                Fixed16::from_raw(0x0_8000),
            ),
            Vec3::new(Fixed16::ZERO, Fixed16::ONE, Fixed16::ZERO),
            Vec3::new(
                Fixed16::from_raw(-0x0_8000),
                Fixed16::ZERO,
                Fixed16::from_raw(0x0_ddb3),
            ),
        ],
        angular: [
            Fixed16::from_raw(0x0_1234),
            Fixed16::from_raw(-0x0_4567),
            Fixed16::from_raw(0x0_089a),
            Fixed16::from_raw(0x0_e147),
            Fixed16::from_raw(0x0_af5c),
            Fixed16::from_raw(0x2_0000),
        ],
        velocity: Vec3::new(
            Fixed16::from_raw(0x5_2000),
            Fixed16::from_raw(-0x0_3000),
            Fixed16::from_raw(0x11_0000),
        ),
    });
    let flat: Vec<i32> = contact
        .iter()
        .flat_map(|v| [v.x.raw(), v.y.raw(), v.z.raw()])
        .collect();
    let expected_contact_4bc: [i32; 24] = [
        300183, -19671, 1107876, 361729, -1031, 1143410, 315817, -23545, 1080794, 377363, -4905,
        1116328, 294381, -19671, 1111896, 355927, -1031, 1147430, 310015, -23545, 1084814, 371561,
        -4905, 1120348,
    ];
    assert_eq!(
        flat.as_slice(),
        &expected_contact_4bc,
        "FUN_00409f90 must match Rally.exe 24-dword contact basis bit-for-bit"
    );

    // 4. Exact `FUN_0046c910` packed 24-byte ghost/replay snapshot unpack
    let mut raw_snap = [0u8; 24];
    raw_snap[0..4].copy_from_slice(&0x0012_3456_i32.to_le_bytes());
    raw_snap[4..8].copy_from_slice(&(-0x0004_0000_i32).to_le_bytes());
    raw_snap[8..12].copy_from_slice(&0x0078_9abc_i32.to_le_bytes());
    raw_snap[12..14].copy_from_slice(&0x7fff_i16.to_le_bytes());
    raw_snap[20..22].copy_from_slice(&0x7fff_i16.to_le_bytes());
    let kf = SnapshotKeyframe::from_bytes(&raw_snap).expect("24-byte keyframe");
    let tf = kf.to_transform_46c910();
    // Compare 3x3 rotation + translation (row3[3] is left untouched by FUN_0046c910, 0x10000 in Rust)
    let expected_snap_15: [i32; 15] = [
        65534, 0, 0, 0, 0, 65534, 0, 0, 0, 0, 65532, 0, 1193046, -262144, 7903932,
    ];
    assert_eq!(&tf[..15], &expected_snap_15);

    // 5. Redistributable 51-tick closed-loop golden checkpoint from Unicorn `Rally.exe`
    //    (verifies CI even without `.work/oracle_traces/` on ticks 0 and 50).
    let constants = SuspensionConstants {
        limit_x_d8: 0x0_3333,
        heave_limit_dc: 0x0_1999,
        limit_z_e0: 0x0_3333,
        heave_scale_e4: 0x0_8000,
        up_e8: 0x2_0000,
        min_corner_y_ec: -0x0_4ccc,
        gravity_f0: -0x0_9999,
        max_step_f4: 0x0_28f5,
        damping_f8: 0x3_0000,
        up_deadzone_fc: 0x0_cccd,
        up_blend_slope_100: 0x50_0000,
        roll_limit_104: 0x0_3333,
        roll_gain_108: 0x1_0000,
        up_blend_base_10c: 0,
        up_blend_range_110: 0x1_0000,
        load_transfer_118: 0x1_0000,
        travel_gain_11c: 0,
        limit_120: 0,
        rate_124: 0,
        visual_damping_13c: 0x2_0000,
    };
    let ident_basis = [
        Vec3::new(Fixed16::ONE, Fixed16::ZERO, Fixed16::ZERO),
        Vec3::new(Fixed16::ZERO, Fixed16::ONE, Fixed16::ZERO),
        Vec3::new(Fixed16::ZERO, Fixed16::ZERO, Fixed16::ONE),
    ];
    let mut state = WheelAnimationState::REST;
    let mut vx = 0_i32;
    for tick in 0..=50 {
        let prior_vx = vx;
        vx += 0x0_1800;
        let kick = if tick == 50 { 6 } else { 0 };
        step_body_roll_416760(
            &mut state,
            &BodyRollInput {
                velocity_d4: Vec3::new(Fixed16::from_raw(vx), Fixed16::ZERO, Fixed16::ZERO),
                prior_velocity_e0: Vec3::new(
                    Fixed16::from_raw(prior_vx),
                    Fixed16::ZERO,
                    Fixed16::ZERO,
                ),
                start_basis_27c: ident_basis,
                half_x_2c: 0x0_e147,
                half_z_34: 0x2_0000,
                mass_48: 0x90_0000,
                count_674: 4,
                scale_52c: 0x1_0000,
                upright_404: true,
                resting_700: false,
                gear_kick_74c: kick,
                gear_active: true,
                time_step_4eac6c: 0x1_000b,
                trig: Some(&sine),
                constants,
            },
        );
        wobble_step(&mut state, [vx >> 2; 4], [0x4000; 4], &sine);
        if tick == 0 {
            assert_eq!(state.roll_state_88, [-7374, 0, 0]);
            assert_eq!(state.corner_roll_c8, [3238, 3238, -3239, -3239]);
            assert_eq!(
                state.wheel_load_654,
                [2_356_058, 2_356_058, 2_362_535, 2_362_535]
            );
            assert_eq!(state.wobble_phase_604, [65_521; 4]);
            assert_eq!(state.wobble_5e4, [[-16, -655]; 4]);
        }
    }
    assert_eq!(state.visual_roll_state_130, [-7533, 0, 0]);
    assert_eq!(
        state.visual_roll_rows,
        [[65344, 5063, 0], [-5066, 65341, 0], [0, 0, 65524]]
    );
    assert_eq!(state.wobble_phase_604, [45_901; 4]);
    assert_eq!(state.wobble_5e4, [[630, -178]; 4]);
}

#[test]
fn rally_exe_unicorn_600_tick_closed_loop_lockstep_traces() {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let trace_dir = repo_root.join(".work/oracle_traces");
    if !trace_dir.exists() {
        // CI runs without proprietary Rally.exe; local `.work/oracle_traces` runs full 600-tick diff.
        return;
    }

    let constants = SuspensionConstants {
        limit_x_d8: 0x0_3333,
        heave_limit_dc: 0x0_1999,
        limit_z_e0: 0x0_3333,
        heave_scale_e4: 0x0_8000,
        up_e8: 0x2_0000,
        min_corner_y_ec: -0x0_4ccc,
        gravity_f0: -0x0_9999,
        max_step_f4: 0x0_28f5,
        damping_f8: 0x3_0000,
        up_deadzone_fc: 0x0_cccd,
        up_blend_slope_100: 0x50_0000,
        roll_limit_104: 0x0_3333,
        roll_gain_108: 0x1_0000,
        up_blend_base_10c: 0,
        up_blend_range_110: 0x1_0000,
        load_transfer_118: 0x1_0000,
        travel_gain_11c: 0,
        limit_120: 0,
        rate_124: 0,
        visual_damping_13c: 0x2_0000,
    };
    let trig = build_sine_table();
    let ident_basis = [
        Vec3::new(Fixed16::ONE, Fixed16::ZERO, Fixed16::ZERO),
        Vec3::new(Fixed16::ZERO, Fixed16::ONE, Fixed16::ZERO),
        Vec3::new(Fixed16::ZERO, Fixed16::ZERO, Fixed16::ONE),
    ];

    for scenario in ["throttle_gearshifts_300t", "slalom_braking_jump_300t"] {
        let path = trace_dir.join(format!("{scenario}.jsonl"));
        let content = std::fs::read_to_string(&path).expect("oracle trace file");
        let mut state = WheelAnimationState::REST;
        for (line_idx, line) in content.lines().enumerate() {
            let row: serde_json::Value = serde_json::from_str(line).expect("json row");
            let i32_vec = |key: &str| -> Vec<i32> {
                row[key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_i64().unwrap() as i32)
                    .collect()
            };
            let vel = i32_vec("vel_d4");
            let prior_vel = i32_vec("prior_vel_e0");
            let count_674 = row["count_674"].as_i64().unwrap() as i32;
            let upright_404 = row["upright_404"].as_bool().unwrap();
            let gear_kick_74c = row["gear_kick_74c"].as_i64().unwrap() as i8;
            let ws = i32_vec("wheel_speeds_2b8");

            let input = BodyRollInput {
                velocity_d4: Vec3::new(
                    Fixed16::from_raw(vel[0]),
                    Fixed16::from_raw(vel[1]),
                    Fixed16::from_raw(vel[2]),
                ),
                prior_velocity_e0: Vec3::new(
                    Fixed16::from_raw(prior_vel[0]),
                    Fixed16::from_raw(prior_vel[1]),
                    Fixed16::from_raw(prior_vel[2]),
                ),
                start_basis_27c: ident_basis,
                half_x_2c: 0x0_e147,
                half_z_34: 0x2_0000,
                mass_48: 0x90_0000,
                count_674,
                scale_52c: 0x1_0000,
                upright_404,
                resting_700: false,
                gear_kick_74c,
                gear_active: true,
                time_step_4eac6c: 0x1_000b,
                trig: Some(&trig),
                constants,
            };
            step_body_roll_416760(&mut state, &input);
            step_visual_chassis_415df0(
                &mut state,
                ident_basis,
                [0x0_e147, 0x0_af5c, 0x2_0000],
                count_674,
                upright_404,
                constants,
            );
            wobble_step(&mut state, [ws[0], ws[1], ws[2], ws[3]], [0x4000; 4], &trig);

            let exp_roll_88 = i32_vec("roll_state_88");
            let exp_corner_c8 = i32_vec("corner_roll_c8");
            let exp_vis_130 = i32_vec("visual_roll_130");
            let exp_loads = i32_vec("wheel_loads_654");
            let exp_heave = row["node5_heave_y"].as_i64().unwrap() as i32;
            let exp_lift = row["chassis_lift_y"].as_i64().unwrap() as i32;
            let exp_wobble_phase: [u16; 4] =
                std::array::from_fn(|w| row["wobble_phase_604"][w].as_u64().unwrap() as u16);
            let exp_wobble_5e4 = i32_vec("wobble_5e4");
            let exp_n5_rows: [[i32; 3]; 3] = std::array::from_fn(|r| {
                std::array::from_fn(|c| row["node5_rows"][r][c].as_i64().unwrap() as i32)
            });

            assert_eq!(
                state.roll_state_88.as_slice(),
                exp_roll_88.as_slice(),
                "{scenario} tick {line_idx}: roll_state_88 mismatch"
            );
            assert_eq!(
                state.corner_roll_c8.as_slice(),
                exp_corner_c8.as_slice(),
                "{scenario} tick {line_idx}: corner_roll_c8 mismatch"
            );
            assert_eq!(
                state.visual_roll_state_130.as_slice(),
                exp_vis_130.as_slice(),
                "{scenario} tick {line_idx}: visual_roll_state_130 mismatch"
            );
            assert_eq!(
                state.wheel_load_654.as_slice(),
                exp_loads.as_slice(),
                "{scenario} tick {line_idx}: wheel_loads_654 mismatch"
            );
            assert_eq!(
                state.visual_heave_y, exp_heave,
                "{scenario} tick {line_idx}: visual_heave_y mismatch"
            );
            assert_eq!(
                state.visual_chassis_lift_y, exp_lift,
                "{scenario} tick {line_idx}: chassis_lift_y mismatch"
            );
            assert_eq!(
                state.wobble_phase_604, exp_wobble_phase,
                "{scenario} tick {line_idx}: wobble_phase_604 mismatch"
            );
            let flat_wobble: Vec<i32> = state.wobble_5e4.iter().flatten().copied().collect();
            assert_eq!(
                flat_wobble.as_slice(),
                exp_wobble_5e4.as_slice(),
                "{scenario} tick {line_idx}: wobble_5e4 mismatch"
            );
            assert_eq!(
                state.visual_roll_rows, exp_n5_rows,
                "{scenario} tick {line_idx}: node5_rows mismatch"
            );
        }
    }
}
