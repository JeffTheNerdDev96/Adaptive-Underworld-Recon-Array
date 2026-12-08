// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Unit and regression tests for core parsers and tactical subsystems.

#![allow(clippy::unwrap_used)]

use crate::core::eve_data::eve_data;
use crate::core::input_safety::{IncrementalLogDecoder, parse_float_safe, parse_int_eu_safe};
use crate::subsystems::combat::{CombatEvent, DamageType, parse_combat_line};
use crate::subsystems::dscan::{diff_snapshots, parse_dscan};
use crate::subsystems::fitting::{
    calculate_fit_stats, export_eft, parse_eft, stacking_penalty_factor,
};
use crate::subsystems::fleet_comp::evaluate_matchup;
use crate::subsystems::intel::{
    ThreatLevel, extract_channel_name, parse_intel_line, parse_location_line,
};
use crate::subsystems::map::{RouteMode, eve_map};
use crate::subsystems::utilities::{
    appraise_cargo, calculate_pi, calculate_reprocessing, parse_killmail,
};
use crate::subsystems::wormhole::WormholeChain;
use crate::subsystems::xmpp_chat::{
    PingUrgency, classify_ping_urgency, contains_forbidden_xml_decl, extract_next_message_stanza,
    is_authorized_roster_push,
};
use std::path::Path;

#[test]
fn test_utf16le_incremental_decoder_handles_odd_boundaries_and_torn_lines() {
    let text = "[ 2026.11.28 12:00:00 ] Scout > Jita +5 Sabre\r\n[ 2026.11.28 12:00:05 ] Scout > Old Man Star clear\r\n";
    let mut bytes = vec![0xFFu8, 0xFEu8]; // UTF-16LE BOM
    for u in text.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }

    let mut dec = IncrementalLogDecoder::new();
    let mut out = Vec::new();
    // Feed odd-sized 7-byte chunks to stress UTF-16 alignment & line buffering
    for chunk in bytes.chunks(7) {
        out.extend(dec.feed(chunk));
    }
    assert_eq!(out.len(), 2);
    assert!(out[0].contains("Jita +5 Sabre"));
    assert!(out[1].contains("Old Man Star clear"));
    assert!(!out[0].contains('\0'));
}

#[test]
fn test_intel_channel_name_preserves_underscores_and_negative_ids() {
    let p = Path::new("Alliance_Deep_Intel_20261128_120000_12345.txt");
    assert_eq!(extract_channel_name(p), "Alliance_Deep_Intel");

    let loc = parse_location_line("Channel ID: (('solarsystemid2', -30000142))");
    assert_eq!(loc.as_ref().map(|(n, _)| n.as_str()), Some("Jita"));
}

#[test]
fn test_intel_parser_multiword_and_eve_system_noise_filter() {
    // EVE System session notice must be ignored
    let noise = parse_intel_line(
        "[ 2026.11.28 12:00:00 ] EVE System > Channel changed to Local : Jita",
        "Local",
        "Jita",
    );
    assert!(noise.is_none());

    // Multi-word solar system with cyno -> CRITICAL
    let rep = parse_intel_line(
        "[ 2026.11.28 12:01:00 ] Scout > Old Man Star +8 Sabre cyno lit",
        "Intel",
        "Jita",
    )
    .expect("should parse multi-word system");
    assert_eq!(rep.system_name, "Old Man Star");
    assert_eq!(rep.threat_level, ThreatLevel::Critical);
    assert!(rep.has_cyno);
    assert_eq!(rep.pilot_count, 8);
}

#[test]
fn test_combat_parser_hyphenated_names_and_ewar_direction() {
    let dmg_line = "[ 2026.11.28 12:02:00 ] (combat) 342 from Jean-Luc [Dramiel] - 200mm AutoCannon II - Penetrates";
    match parse_combat_line(dmg_line) {
        Some(CombatEvent::Damage(v)) => {
            assert!(v.is_incoming);
            assert_eq!(v.amount, 342);
            assert_eq!(v.attacker, "Jean-Luc");
            assert_eq!(v.attacker_ship, "Dramiel");
            assert_eq!(v.damage_type, DamageType::Explosive);
        }
        other => panic!("expected DamageVolley, got {:?}", other),
    }

    let out_ewar =
        "[ 2026.11.28 12:02:05 ] (combat) Warp scramble attempt from you to Hostile Pilot";
    match parse_combat_line(out_ewar) {
        Some(CombatEvent::Ewar(e)) => {
            assert!(!e.is_incoming, "outgoing EWAR must not be marked incoming");
            assert_eq!(e.ewar_type, "SCRAMBLE");
        }
        other => panic!("expected EwarAction, got {:?}", other),
    }
}

#[test]
fn test_search_guards_and_compressed_enhanced_ore_reprocessing() {
    let data = eve_data();
    assert!(
        data.lookup_module("   ").is_none(),
        "whitespace query must return None"
    );

    let base = calculate_reprocessing("Veldspar", 10_000, 100.0, 0.0).unwrap();
    let enhanced =
        calculate_reprocessing("Compressed Concentrated Veldspar", 100, 100.0, 0.0).unwrap();
    assert!(enhanced.ore_matched.contains("Concentrated Veldspar"));
    assert!(
        enhanced.gross_isk > base.gross_isk,
        "Concentrated variant should yield more than base Veldspar"
    );
}

#[test]
fn test_dscan_and_fleet_composition_and_map_router() {
    let scan1 = parse_dscan(
        "11987\tPilot A\tSabre\t50 km\n22456\tPilot B\tSabre\t1.2 AU\n11985\tLogi\tBasilisk\t3.0 AU",
    );
    assert_eq!(scan1.total_ships, 3);
    assert_eq!(scan1.on_grid_count, 1);

    let scan2 = parse_dscan(
        "11987\tPilot A\tSabre\t50 km\n11985\tLogi\tBasilisk\t3.0 AU\n17932\tBoss\tDramiel\t100 km",
    );
    let diff = diff_snapshots(&scan1, &scan2);
    assert_eq!(diff.added, vec![("Dramiel".to_string(), 1)]);
    assert_eq!(diff.removed, vec![("Sabre".to_string(), 1)]);

    let matchup = evaluate_matchup("5x Dramiel\n2x Basilisk", "1x Sabre");
    assert!(matchup.verdict.contains("FAVORABLE"));

    let route = eve_map()
        .find_route("Jita", "Amarr", &[], RouteMode::Shortest)
        .expect("Jita to Amarr route should exist");
    assert!(route.total_jumps > 0);
    assert_eq!(route.hops.first().map(|s| s.as_str()), Some("Jita"));
    assert_eq!(route.hops.last().map(|s| s.as_str()), Some("Amarr"));
}

#[test]
fn test_fitting_dogma_and_wormhole_and_utilities_and_xmpp() {
    assert!((stacking_penalty_factor(1) - 1.0).abs() < 1e-6);
    assert!((stacking_penalty_factor(2) - 0.8691).abs() < 0.002);

    let eft = "[Dramiel, Test]\n\nDamage Control II\nGyrostabilizer II\n\n5MN Y-T8 Compact Microwarpdrive\n\n200mm AutoCannon II\n\nHobgoblin II x3";
    let fit = parse_eft(eft);
    let stats = calculate_fit_stats(&fit);
    assert!(stats.total_ehp > 1000.0);
    assert!(stats.drone_dps > 0.0);
    assert!(export_eft(&fit).contains("[Dramiel, Test]"));

    let mut wh = WormholeChain::default();
    let added = wh.ingest_probe_scanner(
        1,
        "ABC-123\tCosmic Signature\tWormhole\tUnstable Wormhole\t100.0%",
    );
    assert_eq!(added, 1);

    let val = appraise_cargo("Tritanium\t10000");
    assert!(val.total_isk > 0.0);

    let pi = calculate_pi("Water", 1000, 10.0);
    assert!(pi.poco_export_tax_isk > 0.0);

    let km = parse_killmail(
        "Victim: TestPilot\nDestroyed: Dramiel\nSystem: Jita\nDestroyed items:\nDamage Control II",
    );
    assert!(
        km.eft_export
            .contains("[Dramiel, TestPilot's Killmail Fit]")
    );

    assert_eq!(
        classify_ping_urgency("MAX DUDES CTA RED PEN NOW"),
        PingUrgency::Cta
    );
    assert_eq!(
        classify_ping_urgency("Stratop armor timer in 30m"),
        PingUrgency::StratOp
    );
    assert_eq!(
        classify_ping_urgency("Formup in staging, x up"),
        PingUrgency::Formup
    );
}

#[test]
fn test_v1_beta_hardening_utf8_numeric_intel_fitting_xmpp() {
    // 1. Split multi-byte UTF-8 across chunk boundary
    let utf8_line = "Pilot ★ reports Jita\n";
    let bytes = utf8_line.as_bytes();
    let mut dec = IncrementalLogDecoder::new();
    // Split right in the middle of the 3-byte star character
    let mid = bytes.iter().position(|&b| b >= 0x80).unwrap() + 1;
    assert!(dec.feed(&bytes[..mid]).is_empty());
    let lines = dec.feed(&bytes[mid..]);
    assert_eq!(lines, vec!["Pilot ★ reports Jita"]);

    // 2. Numeric parsing: 1.250 AU stays 1.25, while EU whole-integer 1.200 units -> 1200
    assert!((parse_float_safe("1.250").unwrap() - 1.25).abs() < 1e-6);
    assert_eq!(parse_int_eu_safe("1.200"), Some(1200));

    // 3. Intel clear negation & hostile override + location anti-spoofing
    let neg = parse_intel_line(
        "[ 2026.11.29 12:00:00 ] Scout > Jita not clear",
        "Intel",
        "Jita",
    )
    .unwrap();
    assert!(!neg.is_clear);
    let override_hostile = parse_intel_line(
        "[ 2026.11.29 12:00:05 ] Scout > Jita clear except Sabre on gate",
        "Intel",
        "Jita",
    )
    .unwrap();
    assert!(!override_hostile.is_clear);
    assert!(
        parse_location_line(
            "[ 2026.11.29 12:00:10 ] TrollPilot > Channel changed to Local : Amarr"
        )
        .is_none(),
        "Player chat must not spoof pilot location"
    );
    assert_eq!(
        parse_location_line(
            "[ 2026.11.29 12:00:10 ] EVE System > Channel changed to Local : Amarr"
        )
        .map(|(s, _)| s),
        Some("Amarr".to_string())
    );

    // 4. Fitting: Dread Guristas Co-Processor (+11.5% CPU) & Wolf-Rayet weather EHP
    let base_fit = parse_eft("[Dramiel, Base]\n\nDamage Control II");
    let base_stats = calculate_fit_stats(&base_fit);
    let coproc_fit =
        parse_eft("[Dramiel, CoProc]\n\nDamage Control II\nDread Guristas Co-Processor");
    let coproc_stats = calculate_fit_stats(&coproc_fit);
    assert!(coproc_stats.cpu_max > base_stats.cpu_max * 1.10);

    let mut wr_fit = base_fit.clone();
    wr_fit.weather_effect = "Wolf-Rayet".to_string();
    wr_fit.weather_class = "C6".to_string();
    let wr_stats = calculate_fit_stats(&wr_fit);
    assert!(wr_stats.armor_ehp > base_stats.armor_ehp);

    // 5. XMPP: DOCTYPE rejection, nested <message> (Carbons/MAM), RFC 6121 roster push validation
    assert!(contains_forbidden_xml_decl(
        "<!DOCTYPE foo [<!ENTITY xxe SYSTEM 'file:///etc/passwd'>]>"
    ));
    let mut buf = "<message from='a@b'><received xmlns='urn:xmpp:carbons:2'><forwarded><message from='c@d'><body>Inner</body></message></forwarded></received></message>".to_string();
    let extracted =
        extract_next_message_stanza(&mut buf).expect("should extract full nested message");
    assert!(extracted.ends_with("</received></message>"));
    assert!(buf.is_empty());
    assert!(is_authorized_roster_push(
        "<iq type='set' id='1'><query xmlns='jabber:iq:roster'/></iq>",
        "me@alliance.org"
    ));
    assert!(!is_authorized_roster_push(
        "<iq type='set' from='evil@attacker.org' id='2'><query xmlns='jabber:iq:roster'/></iq>",
        "me@alliance.org"
    ));
}

#[test]
fn test_real_sde_dogma_engine_accuracy() {
    // 1. Rifter All 0 vs All V exact CCP SDE attributes
    let mut r0_fit = parse_eft("[Rifter, Base]");
    r0_fit.skill_level = 0;
    let r0 = calculate_fit_stats(&r0_fit);
    assert!((r0.cpu_max - 130.0).abs() < 0.05);
    assert!((r0.pg_max - 41.0).abs() < 0.05);
    assert!((r0.shield_hp - 450.0).abs() < 0.05);
    assert!((r0.armor_hp - 450.0).abs() < 0.05);
    assert!((r0.hull_hp - 350.0).abs() < 0.05);
    assert!((r0.max_velocity - 365.0).abs() < 0.05);
    assert!((r0.warp_speed - 5.0).abs() < 0.05);

    let mut r5_fit = parse_eft("[Rifter, All V]");
    r5_fit.skill_level = 5;
    let r5 = calculate_fit_stats(&r5_fit);
    assert!((r5.cpu_max - 162.5).abs() < 0.05);
    assert!((r5.pg_max - 51.25).abs() < 0.05);
    assert!((r5.shield_hp - 562.5).abs() < 0.05);
    assert!((r5.max_velocity - 456.25).abs() < 0.05);
    assert!((r5.cap_capacity - 312.5).abs() < 0.05);
    assert!((r5.cap_recharge_s - 93.75).abs() < 0.05);
    assert!(r5.align_time_s < r0.align_time_s);

    // 2. Drake missiles + BCS II stacking penalty + Caldari Battlecruiser V shield resists
    let base_drake = calculate_fit_stats(&parse_eft(
        "[Drake, Base]\n\n[Empty Low slot]\n\n[Empty Med slot]\n\nHeavy Missile Launcher II, Scourge Fury Heavy Missile",
    ));
    let one_bcs = calculate_fit_stats(&parse_eft(
        "[Drake, 1 BCS]\n\nBallistic Control System II\n\n[Empty Med slot]\n\nHeavy Missile Launcher II, Scourge Fury Heavy Missile",
    ));
    let two_bcs = calculate_fit_stats(&parse_eft(
        "[Drake, 2 BCS]\n\nBallistic Control System II\nBallistic Control System II\n\n[Empty Med slot]\n\nHeavy Missile Launcher II, Scourge Fury Heavy Missile",
    ));
    let gain1 = one_bcs.missile_dps / base_drake.missile_dps;
    assert!(
        (gain1 - (1.10 / 0.895)).abs() < 0.005,
        "1st BCS II DPS gain mismatch: {}",
        gain1
    );
    let gain2 = two_bcs.missile_dps / one_bcs.missile_dps;
    let exp2 =
        (1.0 + 0.10 * stacking_penalty_factor(2)) / (1.0 - 0.105 * stacking_penalty_factor(2));
    assert!(
        (gain2 - exp2).abs() < 0.005,
        "2nd BCS II stacking penalty mismatch: {}",
        gain2
    );
    assert!((base_drake.shield_resists.em - 0.20).abs() < 0.002);
    assert!((base_drake.shield_resists.kinetic - 0.52).abs() < 0.002);

    // 3. Cynabal MWD + Turrets + Drones + 6.0 AU/s warp speed + DC II unpenalized resist
    let cyn = calculate_fit_stats(&parse_eft(
        "[Cynabal, CCP SDE]\n\nDamage Control II\nGyrostabilizer II\nGyrostabilizer II\n\n50MN Quad LiF Restrained Microwarpdrive\nLarge Shield Extender II\nMultispectrum Shield Hardener II\n\n425mm AutoCannon II, Hail M\n425mm AutoCannon II, Hail M\n425mm AutoCannon II, Hail M\n425mm AutoCannon II, Hail M\n\nValkyrie II x5",
    ));
    assert!(cyn.turret_dps > 500.0);
    assert!(cyn.drone_dps > 80.0);
    assert!(cyn.max_velocity > 2400.0);
    assert!(cyn.sig_radius > 600.0);
    assert!((cyn.warp_speed - 6.0).abs() < 0.05);
    let expected_em = 1.0 - (1.0 * 0.875 * 0.675);
    assert!((cyn.shield_resists.em - expected_em).abs() < 0.002);

    // 4. Tengu T3C dynamic subsystem slots & hardpoints
    let tengu = calculate_fit_stats(&parse_eft(
        "[Tengu, SubTest]\n\n[Empty Low slot]\n\n[Empty Med slot]\n\n[Empty High slot]\n\n[Empty Rig slot]\n\nTengu Core - Augmented Graviton Reactor\nTengu Defensive - Amplification Node\nTengu Offensive - Accelerated Ejection Bay\nTengu Propulsion - Fuel Catalyst",
    ));
    assert!(tengu.high_slots_max > 0);
    assert!(tengu.med_slots_max > 0);
    assert!(tengu.low_slots_max > 0);
    assert!(tengu.launchers_max > 0);
    assert!(tengu.cpu_max > 400.0);

    // 5. Rig size mismatch and maxGroupFitted validation
    let bad_rig = calculate_fit_stats(&parse_eft(
        "[Rifter, BadRig]\n\nDamage Control II\nDamage Control II\n\n[Empty Med slot]\n\n[Empty High slot]\n\nLarge Core Defense Field Extender II",
    ));
    assert!(
        bad_rig
            .warnings
            .iter()
            .any(|w| w.contains("Rig size mismatch"))
    );
    assert!(
        bad_rig
            .warnings
            .iter()
            .any(|w| w.contains("Damage Control"))
    );
}

#[test]
fn test_fitting_slot_and_hardpoint_limits() {
    use crate::subsystems::fitting::{
        FittedModule, calculate_fit_stats, parse_eft, validate_module_addition,
    };

    // Cynabal: 5 High, 5 Med, 5 Low, 3 Rig, 0 Sub, 4 Turrets, 0 Launchers
    let mut fit = parse_eft(
        "[Cynabal, Limit Test]\n\nDamage Control II\nGyrostabilizer II\nGyrostabilizer II\nNanofiber Internal Structure II\nNanofiber Internal Structure II\n\n50MN Quad LiF Restrained Microwarpdrive\nWarp Disruptor II\nLarge Shield Extender II\nMultispectrum Shield Hardener II\nStasis Webifier II\n\n425mm AutoCannon II\n425mm AutoCannon II\n425mm AutoCannon II\n425mm AutoCannon II\n\nMedium Core Defense Field Extender I\nMedium Core Defense Field Extender I\nMedium Core Defense Field Extender I",
    );
    let stats = calculate_fit_stats(&fit);
    assert_eq!(stats.high_slots_max, 5);
    assert_eq!(stats.med_slots_max, 5);
    assert_eq!(stats.low_slots_max, 5);
    assert_eq!(stats.rig_slots_max, 3);
    assert_eq!(stats.turrets_max, 4);
    assert_eq!(stats.launchers_max, 0);

    // 4/4 Turrets fitted, 4/5 High slots -> 5th turret must be blocked by Turret hardpoint limit
    let err_turret = validate_module_addition(&fit, &stats, "425mm AutoCannon II").unwrap_err();
    assert!(
        err_turret.contains("Turret hardpoints"),
        "Unexpected error: {}",
        err_turret
    );

    // 0/0 Launchers on Cynabal -> fitting a launcher must be blocked by Launcher hardpoints
    let err_no_launcher =
        validate_module_addition(&fit, &stats, "Heavy Assault Missile Launcher II").unwrap_err();
    assert!(
        err_no_launcher.contains("no Launcher hardpoints"),
        "Unexpected error: {}",
        err_no_launcher
    );

    // Utility high fits in the 5th high slot
    assert_eq!(
        validate_module_addition(&fit, &stats, "Medium Energy Neutralizer II").unwrap(),
        "High"
    );

    // Fit utility high to reach 5/5 High slots
    fit.high_slots.push(FittedModule {
        name: "Medium Energy Neutralizer II".to_string(),
        charge: None,
        online: true,
        overheated: false,
        inactive_online: false,
        slot_kind: "High".to_string(),
    });
    let stats_full = calculate_fit_stats(&fit);
    assert_eq!(fit.high_slots.len(), 5);

    // 5/5 High slots -> any additional High module must alert no more High slots
    let err_high =
        validate_module_addition(&fit, &stats_full, "Medium Energy Neutralizer II").unwrap_err();
    assert!(
        err_high.contains("No more High slots available"),
        "Unexpected error: {}",
        err_high
    );

    // 5/5 Med slots -> additional Med module blocked
    let err_med = validate_module_addition(&fit, &stats_full, "Warp Scrambler II").unwrap_err();
    assert!(
        err_med.contains("No more Med slots available"),
        "Unexpected error: {}",
        err_med
    );

    // 5/5 Low slots -> additional Low module blocked
    let err_low = validate_module_addition(&fit, &stats_full, "Tracking Enhancer II").unwrap_err();
    assert!(
        err_low.contains("No more Low slots available"),
        "Unexpected error: {}",
        err_low
    );

    // 3/3 Rig slots -> additional Rig blocked
    let err_rig =
        validate_module_addition(&fit, &stats_full, "Medium Core Defense Field Extender I")
            .unwrap_err();
    assert!(
        err_rig.contains("No more Rig slots available"),
        "Unexpected error: {}",
        err_rig
    );

    // 0/0 Subsystem slots on non-T3C hull -> Subsystem blocked
    let err_sub =
        validate_module_addition(&fit, &stats_full, "Tengu Core - Augmented Graviton Reactor")
            .unwrap_err();
    assert!(
        err_sub.contains("No Subsystem slots available"),
        "Unexpected error: {}",
        err_sub
    );

    // Drake: 7 High, 6 Launchers, 0 Turrets -> 7th launcher blocked by Launcher hardpoints, turret blocked by 0/0 Turrets
    let drake = parse_eft(
        "[Drake, Launcher Limit]\n\n[Empty Low slot]\n\n[Empty Med slot]\n\nHeavy Missile Launcher II\nHeavy Missile Launcher II\nHeavy Missile Launcher II\nHeavy Missile Launcher II\nHeavy Missile Launcher II\nHeavy Missile Launcher II",
    );
    let drake_stats = calculate_fit_stats(&drake);
    assert_eq!(drake_stats.high_slots_max, 7);
    assert_eq!(drake_stats.launchers_max, 6);
    assert_eq!(drake_stats.turrets_max, 0);
    let err_launcher =
        validate_module_addition(&drake, &drake_stats, "Heavy Missile Launcher II").unwrap_err();
    assert!(
        err_launcher.contains("Launcher hardpoints"),
        "Unexpected error: {}",
        err_launcher
    );
    let err_no_turret =
        validate_module_addition(&drake, &drake_stats, "425mm AutoCannon II").unwrap_err();
    assert!(
        err_no_turret.contains("no Turret hardpoints"),
        "Unexpected error: {}",
        err_no_turret
    );
}

#[test]
fn test_mumble_pure_rust_opus_audio_framing_and_resampler() {
    use crate::subsystems::voip_mumble::{
        LinearResampler, MumbleChannel, OPUS_FRAME_SAMPLES, OPUS_SAMPLE_RATE,
        decode_mumble_opus_packet, encode_mumble_opus_packet, mumble_varint_decode,
        mumble_varint_encode, resolve_channel_path, split_channel_path,
    };
    use rusty_opus::{Application, OpusDecoder, OpusEncoder};
    use std::collections::BTreeMap;

    // 1. Mumble varint roundtrip across 7/14/21/28/32/64-bit boundaries
    for &val in &[
        0u64,
        1,
        127,
        128,
        16_383,
        16_384,
        2_097_151,
        2_097_152,
        0x0FFF_FFFF,
        0x1000_0000,
        0x1_2345_6789,
    ] {
        let mut buf = Vec::new();
        mumble_varint_encode(&mut buf, val);
        let mut pos = 0;
        let decoded = mumble_varint_decode(&buf, &mut pos).expect("varint decode");
        assert_eq!(decoded, val, "Mumble varint mismatch for {}", val);
        assert_eq!(pos, buf.len());
    }

    // 2. Real 48 kHz mono Opus encode -> Mumble UDPTunnel wire packet -> decode -> Opus decode
    let mut enc = OpusEncoder::new(OPUS_SAMPLE_RATE as i32, 1, Application::Voip).expect("encoder");
    enc.bitrate_bps = 40_000;
    let mut dec = OpusDecoder::new(OPUS_SAMPLE_RATE as i32, 1).expect("decoder");

    // Generate a 440 Hz sine wave (20 ms = 960 samples at 48 kHz)
    let mut pcm_in = vec![0.0f32; OPUS_FRAME_SAMPLES];
    for (i, sample) in pcm_in.iter_mut().enumerate() {
        let t = i as f32 / OPUS_SAMPLE_RATE as f32;
        *sample = 0.5 * (2.0 * std::f32::consts::PI * 440.0 * t).sin();
    }

    let mut opus_out = [0u8; 1500];
    let encoded_len = enc
        .encode(&pcm_in, OPUS_FRAME_SAMPLES, &mut opus_out)
        .expect("opus encode");
    assert!(encoded_len > 0 && encoded_len < 400);

    // Outbound client packet (no session field); simulate server rebroadcasting with speaker session=42
    let client_pkt = encode_mumble_opus_packet(10, &opus_out[..encoded_len], false);
    assert_eq!(client_pkt[0], 0x80);

    let mut server_pkt = Vec::new();
    server_pkt.push(0x80); // Opus normal speech
    mumble_varint_encode(&mut server_pkt, 42); // speaker session
    mumble_varint_encode(&mut server_pkt, 10); // sequence
    mumble_varint_encode(&mut server_pkt, encoded_len as u64);
    server_pkt.extend_from_slice(&opus_out[..encoded_len]);

    let parsed = decode_mumble_opus_packet(&server_pkt).expect("parse server opus pkt");
    assert_eq!(parsed.session, 42);
    assert_eq!(parsed.sequence, 10);
    assert!(!parsed.is_terminator);
    assert_eq!(parsed.opus_payload.len(), encoded_len);

    let mut pcm_out = vec![0.0f32; 5760];
    let decoded_samples = dec
        .decode(&parsed.opus_payload, 5760, &mut pcm_out)
        .expect("opus decode");
    assert_eq!(decoded_samples, OPUS_FRAME_SAMPLES);
    let energy: f32 = pcm_out[..decoded_samples].iter().map(|s| s * s).sum();
    assert!(
        energy > 1.0,
        "Decoded 440 Hz tone should have non-trivial energy, got {}",
        energy
    );

    // Terminator packet flag
    let mut term_pkt = Vec::new();
    term_pkt.push(0x80);
    mumble_varint_encode(&mut term_pkt, 42);
    mumble_varint_encode(&mut term_pkt, 12);
    mumble_varint_encode(&mut term_pkt, 0x2000); // terminator, 0 bytes
    let parsed_term = decode_mumble_opus_packet(&term_pkt).expect("parse terminator");
    assert!(parsed_term.is_terminator);
    assert!(parsed_term.opus_payload.is_empty());

    // 3. Linear resampler (44.1 kHz -> 48 kHz)
    let mut rs = LinearResampler::new(44_100, 48_000);
    let in_44k = vec![0.25f32; 441]; // 10 ms at 44.1 kHz
    let mut out_48k = Vec::new();
    rs.process(&in_44k, &mut out_48k);
    assert!(
        (out_48k.len() as isize - 480).abs() <= 2,
        "Expected ~480 samples, got {}",
        out_48k.len()
    );

    // 4. Hierarchical channel path resolution
    assert_eq!(
        split_channel_path("Fleet 1 / Alpha > Logi"),
        vec!["Fleet 1", "Alpha", "Logi"]
    );
    let mut channels = BTreeMap::new();
    channels.insert(
        0,
        MumbleChannel {
            id: 0,
            parent_id: None,
            name: "Root".into(),
            description: String::new(),
        },
    );
    channels.insert(
        1,
        MumbleChannel {
            id: 1,
            parent_id: Some(0),
            name: "Fleet 1".into(),
            description: String::new(),
        },
    );
    channels.insert(
        2,
        MumbleChannel {
            id: 2,
            parent_id: Some(1),
            name: "Alpha".into(),
            description: String::new(),
        },
    );
    assert_eq!(resolve_channel_path(&channels, "Fleet 1 / Alpha"), Some(2));
    assert_eq!(resolve_channel_path(&channels, "alpha"), Some(2));
}

#[test]
fn test_xmpp_full_stanza_dispatcher_and_broadcast_ping_parser() {
    use crate::subsystems::xmpp_chat::{
        PingUrgency, classify_ping_urgency, extract_next_stanza, extract_xml_tag_body,
        parse_broadcast_ping,
    };

    // 1. General stanza extraction across <iq>, <presence/>, and <message> with xml:lang body
    let mut stream = concat!(
        "  <iq type='get' id='p1' from='xmpp.alliance.org'><ping xmlns='urn:xmpp:ping'/></iq>",
        "<presence from='fc@alliance.org/PC' type='unavailable'/>",
        "<message from='broadcasts@conference.alliance.org/Director' type='groupchat'><body xml:lang='en'>STRATOP &amp; Formup</body></message>"
    )
    .to_string();

    let (t1, s1) = extract_next_stanza(&mut stream).expect("iq stanza");
    assert_eq!(t1, "iq");
    assert!(s1.contains("urn:xmpp:ping"));

    let (t2, s2) = extract_next_stanza(&mut stream).expect("presence stanza");
    assert_eq!(t2, "presence");
    assert!(s2.contains("unavailable"));

    let (t3, s3) = extract_next_stanza(&mut stream).expect("message stanza");
    assert_eq!(t3, "message");
    assert_eq!(
        extract_xml_tag_body(&s3, "body").as_deref(),
        Some("STRATOP & Formup")
    );
    assert!(stream.is_empty());

    // 2. Structured broadcast ping extraction
    let raw_ping = "*** ALLIANCE BROADCAST ***\nSTRATOP: Fortizar Timer\nFC Name: Commander Vex\nStaging: 1DQ1-A\nDoctrine: Cynabal / Muninn\nComms: Fleet 1 / Alpha\nPAP: https://auth.alliance.net/pap/99";
    let parsed = parse_broadcast_ping(raw_ping).expect("should parse alliance broadcast");
    assert_eq!(parsed.urgency, Some(PingUrgency::StratOp));
    assert_eq!(parsed.fc_name, "Commander Vex");
    assert_eq!(parsed.staging_system, "1DQ1-A");
    assert_eq!(parsed.doctrine, "Cynabal / Muninn");
    assert_eq!(parsed.mumble_channel, "Fleet 1 / Alpha");
    assert_eq!(parsed.pap_link, "https://auth.alliance.net/pap/99");

    // 3. Stand down classification
    assert_eq!(
        classify_ping_urgency("STAND DOWN — hostile fleet went home"),
        PingUrgency::StandDown
    );
}

#[test]
fn test_full_feature_parity_alerts_wormhole_combat_map_dscan_comp() {
    use crate::core::alerts::AlertManager;
    use crate::subsystems::combat::{CombatEvent, CombatService, parse_combat_line};
    use crate::subsystems::dscan::parse_dscan;
    use crate::subsystems::fleet_comp::evaluate_matchup;
    use crate::subsystems::map::{RouteMode, eve_map};
    use crate::subsystems::wormhole::{MassState, WormholeChain};

    // 1. AlertManager cooldown deduplication
    let mut am = AlertManager::new();
    assert!(am.should_fire("intel:Jita", 20));
    assert!(!am.should_fire("intel:Jita", 20));
    assert!(am.should_fire("intel:Amarr", 20));

    // 2. Anokis Wormhole rolling mass & WORMHOLE_TYPES lookup
    let mut wh = WormholeChain::default();
    let child_id = wh.add_system("J105382", Some(1), "B274");
    let node = wh.nodes.iter().find(|n| n.id == child_id).unwrap();
    assert_eq!(node.max_mass_kg, 500_000_000);
    let half = (node.max_mass_kg / 2) + 10_000_000;
    wh.log_mass_jump(child_id, half);
    assert_eq!(
        wh.nodes
            .iter()
            .find(|n| n.id == child_id)
            .unwrap()
            .mass_state,
        MassState::Reduced
    );
    wh.log_mass_jump(child_id, half);
    assert_eq!(
        wh.nodes
            .iter()
            .find(|n| n.id == child_id)
            .unwrap()
            .mass_state,
        MassState::Critical
    );
    let tracked = wh.track_pilot_jump("Jita", child_id);
    assert_ne!(tracked, child_id);

    // 3. Combat Repairs, Cap Warfare, Mining Ledger & CSV export
    let rep_line = "[ 2026.11.30 12:00:03 ] (combat) 360 remote shield boosted to you by LogiWing - Large Remote Shield Booster II";
    assert!(matches!(
        parse_combat_line(rep_line),
        Some(CombatEvent::Repair(_))
    ));
    let cap_line = "[ 2026.11.30 12:00:04 ] (combat) 240 GJ energy neutralized from BhaalgornPilot - Heavy Energy Neutralizer II";
    assert!(matches!(
        parse_combat_line(cap_line),
        Some(CombatEvent::Cap(_))
    ));

    let mut cs = CombatService::new();
    cs.ingest_text_block("[ 2026.11.30 12:00:01 ] (mining) You mined 1000 units of Veldspar\n[ 2026.11.30 12:00:02 ] (combat) 500 from Hostile [Sabre] - 200mm AutoCannon II - Hits");
    let ledger = cs.mining_ledger_summary();
    assert_eq!(ledger.total_units, 1000);
    assert!(ledger.total_m3 > 0.0);
    let metrics = cs.metrics();
    assert_eq!(metrics.top_attackers.len(), 1);
    assert!(cs.export_session_csv().contains("Hostile"));

    // 4. Map Ansiblex Jump Bridge shortcut
    let normal = eve_map()
        .find_route("Jita", "Amarr", &[], RouteMode::Shortest)
        .unwrap();
    let bridged = eve_map()
        .find_route_with_bridges(
            "Jita",
            "Amarr",
            &[],
            &[("Jita".to_string(), "Amarr".to_string())],
            RouteMode::Shortest,
        )
        .unwrap();
    assert_eq!(bridged.total_jumps, 1);
    assert!(normal.total_jumps > 1);

    // 5. D-Scan closest distance & tactical non-ship objects
    let scan = parse_dscan(
        "11987\tPilot\tSabre\t50 km\n30488\tProbe\tCombat Scanner Probe I\t2.5 AU\n26888\tBubble\tMobile Warp Disruptor II\t15 km",
    );
    assert_eq!(scan.total_ships, 1);
    assert!(scan.closest_ship_au.is_some());
    assert!(scan.tactical_objects.contains_key("Combat Scanner Probes"));
    assert!(scan.tactical_objects.contains_key("Warp Disruption Bubble"));

    // 6. Fleet Comp columnar overview + primary priority + per-role hulls
    let comp = evaluate_matchup(
        "5x Muninn\n2x Scimitar",
        "100 km\tHostilePilot\tBasilisk\n120 km\tBadGuy\tHuginn\n150 km\tMainline\tMuninn",
    );
    assert_eq!(comp.hostile.logistics, 1);
    assert_eq!(comp.hostile.recons_ewar, 1);
    assert!(!comp.primary_order.is_empty());
}

#[test]
fn test_mumble_frame_reader_survives_split_segments_and_timeouts() {
    use crate::subsystems::voip_mumble::{MumbleFrameReader, SpscAudioRing};
    use std::io::{Error, ErrorKind, Read};

    struct FragmentedReader {
        chunks: std::collections::VecDeque<Result<Vec<u8>, ErrorKind>>,
    }

    impl Read for FragmentedReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            match self.chunks.pop_front() {
                Some(Ok(data)) => {
                    let n = data.len().min(buf.len());
                    buf[..n].copy_from_slice(&data[..n]);
                    if n < data.len() {
                        self.chunks.push_front(Ok(data[n..].to_vec()));
                    }
                    Ok(n)
                }
                Some(Err(k)) => Err(Error::new(k, "simulated timeout")),
                None => Ok(0),
            }
        }
    }

    // Build two frames: type=5 len=4 payload="SYNC", type=11 len=0 payload=""
    let mut frame1 = Vec::new();
    frame1.extend_from_slice(&5u16.to_be_bytes());
    frame1.extend_from_slice(&4u32.to_be_bytes());
    frame1.extend_from_slice(b"SYNC");

    let mut frame2 = Vec::new();
    frame2.extend_from_slice(&11u16.to_be_bytes());
    frame2.extend_from_slice(&0u32.to_be_bytes());

    let mut stream = FragmentedReader {
        chunks: std::collections::VecDeque::from(vec![
            Ok(frame1[0..2].to_vec()),  // partial header
            Err(ErrorKind::TimedOut),   // 10ms timeout mid-header
            Ok(frame1[2..6].to_vec()),  // rest of header
            Err(ErrorKind::WouldBlock), // timeout before payload
            Ok(frame1[6..8].to_vec()),  // partial payload
            Err(ErrorKind::TimedOut),   // timeout mid-payload
            Ok(frame1[8..10].to_vec()), // rest of payload
            Ok(frame2[0..3].to_vec()),  // next frame partial header
            Err(ErrorKind::TimedOut),
            Ok(frame2[3..6].to_vec()), // zero-length frame complete
        ]),
    };

    let mut fr = MumbleFrameReader::new();
    assert_eq!(fr.poll_frame(&mut stream).unwrap(), None);
    assert_eq!(fr.poll_frame(&mut stream).unwrap(), None);
    assert_eq!(fr.poll_frame(&mut stream).unwrap(), None);
    assert_eq!(
        fr.poll_frame(&mut stream).unwrap(),
        Some((5, b"SYNC".to_vec()))
    );
    assert_eq!(fr.poll_frame(&mut stream).unwrap(), None);
    assert_eq!(fr.poll_frame(&mut stream).unwrap(), Some((11, Vec::new())));

    // Lock-free SPSC audio ring buffer roundtrip & clear
    let ring = SpscAudioRing::new(64);
    assert_eq!(ring.push_slice(&[0.25, -0.5, 0.75]), 3);
    assert_eq!(ring.pop(), Some(0.25));
    assert_eq!(ring.pop(), Some(-0.5));
    ring.request_clear();
    assert_eq!(ring.pop(), None);
}

#[test]
fn test_xmpp_utf8_stream_decoder_and_xml_parser_edge_cases() {
    use crate::subsystems::xmpp_chat::{
        Utf8StreamDecoder, extract_next_stanza, extract_xml_tag_body,
    };

    // 4-byte emoji + 2-byte Cyrillic split across chunk boundaries
    let original = "<message from='fc@alliance.net/ops' type='groupchat'><body>🚀 Флот готов!</body></message>";
    let bytes = original.as_bytes();
    let mut dec = Utf8StreamDecoder::new();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        dec.decode_chunk(chunk, &mut out);
    }
    assert_eq!(
        out, original,
        "Split multi-byte UTF-8 must reassemble without U+FFFD"
    );

    // Quotes containing '>', XML comments, CDATA, and namespaces
    let mut xml_buf = String::from(
        "<!-- comment with </message> --><jc:message xmlns:jc='jabber:client' from='a>b@c.net' type='chat'><body><![CDATA[Fleet > 50 & ready]]></body></jc:message>",
    );
    let (tag, stanza) = extract_next_stanza(&mut xml_buf).expect("extract stanza");
    assert_eq!(tag, "message");
    assert_eq!(
        extract_xml_tag_body(&stanza, "body").as_deref(),
        Some("Fleet > 50 & ready")
    );
}

#[test]
fn test_map_hydrate_from_config_and_bridge_preservation() {
    use crate::core::config::AppConfig;
    use crate::ui::tabs::map_tab::MapTabState;

    let cfg = AppConfig {
        current_system: "Jita".to_string(),
        map_max_hops: 2,
        avoided_systems: vec!["Tama".to_string(), "Rancer".to_string()],
        ansiblex_bridges: vec![("Jita".to_string(), "Perimeter".to_string())],
        ..Default::default()
    };

    let mut map_ui = MapTabState::default();
    map_ui.hydrate_from_config(&cfg);
    assert_eq!(map_ui.avoid_csv, "Tama, Rancer");
    assert_eq!(map_ui.max_hops, 2);

    map_ui.focus_system_with_bridges("Jita", &cfg.ansiblex_bridges);
    let sg = map_ui.subgraph.as_ref().expect("subgraph built");
    assert!(
        !sg.bridge_edges.is_empty(),
        "focus_system_with_bridges must preserve configured Ansiblex bridges"
    );
}
