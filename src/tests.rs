// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Rust Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Regression & subsystem unit test suite covering all 10 non-AI domains.

use crate::core::eve_data::eve_data;
use crate::core::input_safety::IncrementalLogDecoder;
use crate::subsystems::combat::{parse_combat_line, CombatEvent, DamageType};
use crate::subsystems::dscan::{diff_snapshots, parse_dscan};
use crate::subsystems::fitting::{calculate_fit_stats, export_eft, parse_eft, stacking_penalty_factor};
use crate::subsystems::fleet_comp::evaluate_matchup;
use crate::subsystems::intel::{extract_channel_name, parse_intel_line, parse_location_line, ThreatLevel};
use crate::subsystems::map::{eve_map, RouteMode};
use crate::subsystems::utilities::{appraise_cargo, calculate_pi, calculate_reprocessing, parse_killmail};
use crate::subsystems::wormhole::WormholeChain;
use crate::subsystems::xmpp_chat::{classify_ping_urgency, PingUrgency};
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
    let noise = parse_intel_line("[ 2026.11.28 12:00:00 ] EVE System > Channel changed to Local : Jita", "Local", "Jita");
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

    let out_ewar = "[ 2026.11.28 12:02:05 ] (combat) Warp scramble attempt from you to Hostile Pilot";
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
    assert!(data.lookup_module("   ").is_none(), "whitespace query must return None");

    let base = calculate_reprocessing("Veldspar", 10_000, 100.0, 0.0).unwrap();
    let enhanced = calculate_reprocessing("Compressed Concentrated Veldspar", 100, 100.0, 0.0).unwrap();
    assert!(enhanced.ore_matched.contains("Concentrated Veldspar"));
    assert!(enhanced.gross_isk > base.gross_isk, "Concentrated variant should yield more than base Veldspar");
}

#[test]
fn test_dscan_and_fleet_composition_and_map_router() {
    let scan1 = parse_dscan("11987\tPilot A\tSabre\t50 km\n22456\tPilot B\tSabre\t1.2 AU\n11985\tLogi\tBasilisk\t3.0 AU");
    assert_eq!(scan1.total_ships, 3);
    assert_eq!(scan1.on_grid_count, 1);

    let scan2 = parse_dscan("11987\tPilot A\tSabre\t50 km\n11985\tLogi\tBasilisk\t3.0 AU\n17932\tBoss\tDramiel\t100 km");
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
    let added = wh.ingest_probe_scanner(1, "ABC-123\tCosmic Signature\tWormhole\tUnstable Wormhole\t100.0%");
    assert_eq!(added, 1);

    let val = appraise_cargo("Tritanium\t10000");
    assert!(val.total_isk > 0.0);

    let pi = calculate_pi("Water", 1000, 10.0);
    assert!(pi.poco_export_tax_isk > 0.0);

    let km = parse_killmail("Victim: TestPilot\nDestroyed: Dramiel\nSystem: Jita\nDestroyed items:\nDamage Control II");
    assert!(km.eft_export.contains("[Dramiel, TestPilot's Killmail Fit]"));

    assert_eq!(classify_ping_urgency("MAX DUDES CTA RED PEN NOW"), PingUrgency::Cta);
    assert_eq!(classify_ping_urgency("Stratop armor timer in 30m"), PingUrgency::StratOp);
    assert_eq!(classify_ping_urgency("Formup in staging, x up"), PingUrgency::Formup);
}
