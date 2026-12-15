// ==============================================================================
// Adaptive Underworld Recon Array (A.U.R.A.) — Standard Edition
// Copyright (C) 2026 JeffTheNerdDev96
//
// SPDX-License-Identifier: AGPL-3.0-or-later
// ==============================================================================
//
// Compile-time asset and binary SDE compiler:
//   - OUT_DIR/app_icon_64.rgba
//   - OUT_DIR/footer_logo_64.rgba
//   - OUT_DIR/eve_map.bin
//   - OUT_DIR/eve_dogma.bin
//   - OUT_DIR/ships.bin
//   - OUT_DIR/modules.bin
//   - OUT_DIR/module_descriptions.bin

use image::imageops::FilterType;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

#[path = "src/ui/sky_asset.rs"]
mod sky_asset;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/brand/app_icon.png");
    println!("cargo:rerun-if-changed=assets/brand/aura_mark.png");
    println!("cargo:rerun-if-changed=data/eve_map.json");
    println!("cargo:rerun-if-changed=data/eve_dogma.json");
    println!("cargo:rerun-if-changed=data/ships.json");
    println!("cargo:rerun-if-changed=data/modules.json");

    let out_dir = PathBuf::from(env::var("OUT_DIR")?);

    println!("cargo:rerun-if-changed=src/ui/sky_asset.rs");
    sky_asset::bake(&out_dir)?;
    compile_app_icon(&out_dir)?;
    compile_footer_logo(&out_dir)?;
    compile_eve_map(&out_dir)?;
    compile_eve_dogma(&out_dir)?;
    compile_ships(&out_dir)?;
    compile_modules(&out_dir)?;

    Ok(())
}

fn write_str_u16(w: &mut impl Write, s: &str) -> Result<(), Box<dyn Error>> {
    let bytes = s.as_bytes();
    let len = u16::try_from(bytes.len())?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(bytes)?;
    Ok(())
}

fn write_str_u32(w: &mut impl Write, s: &str) -> Result<(), Box<dyn Error>> {
    let bytes = s.as_bytes();
    let len = u32::try_from(bytes.len())?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(bytes)?;
    Ok(())
}

fn compile_app_icon(out_dir: &Path) -> Result<(), Box<dyn Error>> {
    let png_bytes = fs::read("assets/brand/app_icon.png")?;
    let img = image::load_from_memory(&png_bytes)?;
    let resized = img.resize_exact(64, 64, FilterType::Lanczos3).to_rgba8();
    let raw = resized.into_raw();
    if raw.len() != 64 * 64 * 4 {
        return Err("resized app icon RGBA byte length mismatch".into());
    }
    fs::write(out_dir.join("app_icon_64.rgba"), &raw)?;
    Ok(())
}

fn compile_footer_logo(out_dir: &Path) -> Result<(), Box<dyn Error>> {
    let png_bytes = fs::read("assets/brand/aura_mark.png")?;
    let img = image::load_from_memory(&png_bytes)?;
    let resized = img.resize_exact(64, 64, FilterType::Lanczos3).to_rgba8();
    let raw = resized.into_raw();
    if raw.len() != 64 * 64 * 4 {
        return Err("resized footer logo RGBA byte length mismatch".into());
    }
    fs::write(out_dir.join("footer_logo_64.rgba"), &raw)?;
    Ok(())
}

#[derive(Deserialize)]
struct RawSystem {
    name: String,
    region: String,
    security: f64,
}

#[derive(Deserialize)]
struct RawEveMap {
    systems: HashMap<String, RawSystem>,
    jumps: Vec<[i64; 2]>,
}

struct BuildSystem {
    id: i64,
    region_idx: u16,
    security: f64,
    name: String,
    name_lower: String,
}

fn compile_eve_map(out_dir: &Path) -> Result<(), Box<dyn Error>> {
    let raw_str = fs::read_to_string("data/eve_map.json")?;
    let raw: RawEveMap = serde_json::from_str(&raw_str)?;

    let mut regions: Vec<String> = raw.systems.values().map(|s| s.region.clone()).collect();
    regions.sort();
    regions.dedup();

    let mut region_map: HashMap<String, u16> = HashMap::with_capacity(regions.len());
    for (idx, r) in regions.iter().enumerate() {
        region_map.insert(r.clone(), u16::try_from(idx)?);
    }

    let mut parsed_systems: Vec<(i64, RawSystem)> = Vec::with_capacity(raw.systems.len());
    for (id_str, sys) in raw.systems {
        if let Ok(id) = id_str.parse::<i64>() {
            parsed_systems.push((id, sys));
        }
    }
    parsed_systems.sort_by_key(|(id, _)| *id);

    let mut systems: Vec<BuildSystem> = Vec::with_capacity(parsed_systems.len());
    let mut id_to_idx: HashMap<i64, u32> = HashMap::with_capacity(parsed_systems.len());
    for (idx, (id, sys)) in parsed_systems.into_iter().enumerate() {
        let region_idx = *region_map
            .get(&sys.region)
            .ok_or("missing region index during map build")?;
        let name_lower = sys.name.to_lowercase();
        id_to_idx.insert(id, u32::try_from(idx)?);
        systems.push(BuildSystem {
            id,
            region_idx,
            security: sys.security,
            name: sys.name,
            name_lower,
        });
    }

    let sys_count = systems.len();

    let mut sorted_name_indices: Vec<u32> = (0..u32::try_from(sys_count)?).collect();
    sorted_name_indices.sort_by(|&a, &b| {
        let sa = &systems[a as usize];
        let sb = &systems[b as usize];
        sa.name_lower.cmp(&sb.name_lower).then_with(|| a.cmp(&b))
    });

    let mut multi_word_indices: Vec<u32> = systems
        .iter()
        .enumerate()
        .filter(|(_, s)| s.name.contains(' '))
        .map(|(i, _)| i as u32)
        .collect();
    multi_word_indices.sort_by(|&a, &b| {
        let sa = &systems[a as usize];
        let sb = &systems[b as usize];
        sb.name_lower
            .len()
            .cmp(&sa.name_lower.len())
            .then_with(|| sa.name_lower.cmp(&sb.name_lower))
            .then_with(|| a.cmp(&b))
    });

    let mut adj: Vec<Vec<u32>> = vec![Vec::new(); sys_count];
    for &[a, b] in &raw.jumps {
        if let (Some(&ua), Some(&ub)) = (id_to_idx.get(&a), id_to_idx.get(&b)) {
            adj[ua as usize].push(ub);
            adj[ub as usize].push(ua);
        }
    }

    let mut adj_offsets: Vec<u32> = Vec::with_capacity(sys_count + 1);
    let mut adj_neighbors: Vec<u32> = Vec::with_capacity(raw.jumps.len() * 2);
    adj_offsets.push(0);
    for list in &mut adj {
        list.sort_unstable();
        list.dedup();
        adj_neighbors.extend_from_slice(list);
        adj_offsets.push(u32::try_from(adj_neighbors.len())?);
    }

    let mut w = BufWriter::new(File::create(out_dir.join("eve_map.bin"))?);
    w.write_all(b"AURAMAP1")?;
    w.write_all(&u32::try_from(regions.len())?.to_le_bytes())?;
    for r in &regions {
        write_str_u16(&mut w, r)?;
    }

    w.write_all(&u32::try_from(sys_count)?.to_le_bytes())?;
    for s in &systems {
        w.write_all(&s.id.to_le_bytes())?;
        w.write_all(&s.region_idx.to_le_bytes())?;
        w.write_all(&s.security.to_le_bytes())?;
        write_str_u16(&mut w, &s.name)?;
        write_str_u16(&mut w, &s.name_lower)?;
    }

    for &idx in &sorted_name_indices {
        w.write_all(&idx.to_le_bytes())?;
    }

    w.write_all(&u32::try_from(multi_word_indices.len())?.to_le_bytes())?;
    for &idx in &multi_word_indices {
        w.write_all(&idx.to_le_bytes())?;
    }

    for &off in &adj_offsets {
        w.write_all(&off.to_le_bytes())?;
    }

    w.write_all(&u32::try_from(adj_neighbors.len())?.to_le_bytes())?;
    for &nb in &adj_neighbors {
        w.write_all(&nb.to_le_bytes())?;
    }
    w.flush()?;
    Ok(())
}

type RawModifierTuple = (String, String, i32, i32, i32, i32, i32);
type RawEffectEntry = (i32, i32, i32, Vec<RawModifierTuple>);
type RawTypeEntry = (
    i32,
    String,
    i32,
    i32,
    f64,
    f64,
    f64,
    Vec<(i32, f64)>,
    Vec<i32>,
);

#[derive(Deserialize)]
struct RawDogmaJson {
    groups: HashMap<String, (i32, String)>,
    attributes: HashMap<String, (f64, i32, i32)>,
    effects: HashMap<String, RawEffectEntry>,
    types: Vec<RawTypeEntry>,
}

fn encode_dogma_func(s: &str) -> u8 {
    match s {
        "ItemModifier" => 0,
        "LocationModifier" => 1,
        "LocationGroupModifier" => 2,
        "LocationRequiredSkillModifier" => 3,
        "OwnerRequiredSkillModifier" => 4,
        _ => 255,
    }
}

fn encode_dogma_domain(s: &str) -> u8 {
    match s {
        "shipID" => 0,
        "charID" => 1,
        "itemID" => 2,
        "otherID" => 3,
        _ => 255,
    }
}

struct PackedDogmaType {
    type_id: i32,
    group_id: i32,
    category_id: i32,
    mass: f64,
    volume: f64,
    capacity: f64,
    attr_start: u32,
    attr_len: u16,
    eff_start: u32,
    eff_len: u16,
    name: String,
}

struct PackedDogmaArenas {
    attr_arena: Vec<(i32, f64)>,
    eff_arena: Vec<i32>,
    types: Vec<PackedDogmaType>,
}

fn pack_dogma_types(mut raw_types: Vec<RawTypeEntry>) -> Result<PackedDogmaArenas, Box<dyn Error>> {
    const ATTR_MASS: i32 = 4;

    raw_types.sort_by_key(|t| t.0);
    let mut attr_arena: Vec<(i32, f64)> = Vec::new();
    let mut eff_arena: Vec<i32> = Vec::new();
    let mut types: Vec<PackedDogmaType> = Vec::with_capacity(raw_types.len());

    for (tid, name, gid, cid, mass, vol, cap, attrs_vec, effs_vec) in raw_types {
        let mut attr_map: BTreeMap<i32, f64> = attrs_vec.into_iter().collect();
        if mass > 0.0 && attr_map.get(&ATTR_MASS).copied().unwrap_or(0.0) <= 0.0 {
            attr_map.insert(ATTR_MASS, mass);
        }
        let attr_start = u32::try_from(attr_arena.len())?;
        let attr_len = u16::try_from(attr_map.len())?;
        for (aid, val) in attr_map {
            attr_arena.push((aid, val));
        }

        let eff_start = u32::try_from(eff_arena.len())?;
        let eff_len = u16::try_from(effs_vec.len())?;
        eff_arena.extend_from_slice(&effs_vec);

        types.push(PackedDogmaType {
            type_id: tid,
            group_id: gid,
            category_id: cid,
            mass,
            volume: vol,
            capacity: cap,
            attr_start,
            attr_len,
            eff_start,
            eff_len,
            name,
        });
    }

    Ok(PackedDogmaArenas {
        attr_arena,
        eff_arena,
        types,
    })
}

fn write_dogma_arenas_and_types(
    w: &mut impl Write,
    packed: &PackedDogmaArenas,
) -> Result<(), Box<dyn Error>> {
    w.write_all(&u32::try_from(packed.attr_arena.len())?.to_le_bytes())?;
    for &(aid, val) in &packed.attr_arena {
        w.write_all(&aid.to_le_bytes())?;
        w.write_all(&val.to_le_bytes())?;
    }

    w.write_all(&u32::try_from(packed.eff_arena.len())?.to_le_bytes())?;
    for &eid in &packed.eff_arena {
        w.write_all(&eid.to_le_bytes())?;
    }

    w.write_all(&u32::try_from(packed.types.len())?.to_le_bytes())?;
    for t in &packed.types {
        w.write_all(&t.type_id.to_le_bytes())?;
        w.write_all(&t.group_id.to_le_bytes())?;
        w.write_all(&t.category_id.to_le_bytes())?;
        w.write_all(&t.mass.to_le_bytes())?;
        w.write_all(&t.volume.to_le_bytes())?;
        w.write_all(&t.capacity.to_le_bytes())?;
        w.write_all(&t.attr_start.to_le_bytes())?;
        w.write_all(&t.attr_len.to_le_bytes())?;
        w.write_all(&t.eff_start.to_le_bytes())?;
        w.write_all(&t.eff_len.to_le_bytes())?;
        write_str_u16(w, &t.name)?;
    }

    Ok(())
}

fn compile_eve_dogma(out_dir: &Path) -> Result<(), Box<dyn Error>> {
    let raw_str = fs::read_to_string("data/eve_dogma.json")?;
    let raw: RawDogmaJson = serde_json::from_str(&raw_str)?;

    let mut groups: Vec<(i32, i32, String)> = raw
        .groups
        .into_iter()
        .filter_map(|(k, (cat, name))| k.parse::<i32>().ok().map(|gid| (gid, cat, name)))
        .collect();
    groups.sort_by_key(|(gid, _, _)| *gid);

    let mut attributes: Vec<(i32, f64, u8)> = raw
        .attributes
        .into_iter()
        .filter_map(|(k, (def_v, _hig, stackable))| {
            k.parse::<i32>()
                .ok()
                .map(|aid| (aid, def_v, u8::from(stackable != 0)))
        })
        .collect();
    attributes.sort_by_key(|(aid, _, _)| *aid);

    let mut effects: Vec<(i32, RawEffectEntry)> = raw
        .effects
        .into_iter()
        .filter_map(|(k, v)| k.parse::<i32>().ok().map(|eid| (eid, v)))
        .collect();
    effects.sort_by_key(|(eid, _)| *eid);

    let packed = pack_dogma_types(raw.types)?;

    let mut w = BufWriter::new(File::create(out_dir.join("eve_dogma.bin"))?);
    w.write_all(b"AURADGM1")?;

    w.write_all(&u32::try_from(groups.len())?.to_le_bytes())?;
    for (gid, cid, name) in &groups {
        w.write_all(&gid.to_le_bytes())?;
        w.write_all(&cid.to_le_bytes())?;
        write_str_u16(&mut w, name)?;
    }

    w.write_all(&u32::try_from(attributes.len())?.to_le_bytes())?;
    for &(aid, def_v, stackable) in &attributes {
        w.write_all(&aid.to_le_bytes())?;
        w.write_all(&def_v.to_le_bytes())?;
        w.write_all(&[stackable])?;
    }

    w.write_all(&u32::try_from(effects.len())?.to_le_bytes())?;
    for (eid, (ecat, dur, dis, mods)) in &effects {
        w.write_all(&eid.to_le_bytes())?;
        w.write_all(&ecat.to_le_bytes())?;
        w.write_all(&dur.to_le_bytes())?;
        w.write_all(&dis.to_le_bytes())?;
        w.write_all(&u16::try_from(mods.len())?.to_le_bytes())?;
        for (func, domain, mod_attr, moding_attr, op, gid, skill_tid) in mods {
            w.write_all(&[encode_dogma_func(func), encode_dogma_domain(domain)])?;
            w.write_all(&mod_attr.to_le_bytes())?;
            w.write_all(&moding_attr.to_le_bytes())?;
            w.write_all(&op.to_le_bytes())?;
            w.write_all(&gid.to_le_bytes())?;
            w.write_all(&skill_tid.to_le_bytes())?;
        }
    }

    write_dogma_arenas_and_types(&mut w, &packed)?;

    w.flush()?;
    Ok(())
}

#[derive(Deserialize, Default)]
struct RawShipInfo {
    #[serde(rename = "class", default)]
    ship_class: String,
    #[serde(default)]
    faction: String,
    #[serde(default)]
    role: String,
    #[serde(default)]
    threat: String,
    #[serde(default)]
    tank: String,
    #[serde(default)]
    speed: String,
    #[serde(default)]
    notes: String,
    #[serde(default)]
    dps_profile: String,
    #[serde(default)]
    ewar: String,
}

#[derive(Deserialize)]
struct RawShipsFile {
    ship_database: HashMap<String, RawShipInfo>,
}

fn compile_ships(out_dir: &Path) -> Result<(), Box<dyn Error>> {
    let raw_str = fs::read_to_string("data/ships.json")?;
    let raw: RawShipsFile = serde_json::from_str(&raw_str)?;
    let mut entries: Vec<(String, RawShipInfo)> = raw.ship_database.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut w = BufWriter::new(File::create(out_dir.join("ships.bin"))?);
    w.write_all(b"AURASHP1")?;
    w.write_all(&u32::try_from(entries.len())?.to_le_bytes())?;
    for (name, info) in &entries {
        write_str_u16(&mut w, name)?;
        write_str_u16(&mut w, &info.ship_class)?;
        write_str_u16(&mut w, &info.faction)?;
        write_str_u16(&mut w, &info.role)?;
        write_str_u16(&mut w, &info.threat)?;
        write_str_u16(&mut w, &info.tank)?;
        write_str_u16(&mut w, &info.speed)?;
        write_str_u16(&mut w, &info.notes)?;
        write_str_u16(&mut w, &info.dps_profile)?;
        write_str_u16(&mut w, &info.ewar)?;
    }
    w.flush()?;
    Ok(())
}

#[derive(Deserialize, Default)]
struct RawCanonicalModule {
    #[serde(default)]
    slot: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    size: String,
    #[serde(default)]
    cpu: f64,
    #[serde(default)]
    powergrid: f64,
    #[serde(default)]
    cap_need: f64,
    #[serde(default)]
    duration: f64,
    #[serde(default)]
    calibration: f64,
    #[serde(default)]
    hp_bonus: f64,
    #[serde(default)]
    hp_mult: f64,
    #[serde(default)]
    shield_hp_pct: f64,
    #[serde(default)]
    armor_hp_pct: f64,
    #[serde(default)]
    cpu_bonus_pct: f64,
    #[serde(default)]
    pg_bonus_pct: f64,
    #[serde(default)]
    dps: f64,
    #[serde(default)]
    volley: f64,
    #[serde(default)]
    rep_amount: f64,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct RawModulesFile {
    canonical_modules: HashMap<String, RawCanonicalModule>,
}

fn compile_modules(out_dir: &Path) -> Result<(), Box<dyn Error>> {
    let raw_str = fs::read_to_string("data/modules.json")?;
    let raw: RawModulesFile = serde_json::from_str(&raw_str)?;
    let mut entries: Vec<(String, RawCanonicalModule)> =
        raw.canonical_modules.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut wm = BufWriter::new(File::create(out_dir.join("modules.bin"))?);
    let mut wd = BufWriter::new(File::create(out_dir.join("module_descriptions.bin"))?);

    let count_bytes = u32::try_from(entries.len())?.to_le_bytes();
    wm.write_all(b"AURAMOD1")?;
    wm.write_all(&count_bytes)?;
    wd.write_all(b"AURAMDS1")?;
    wd.write_all(&count_bytes)?;

    for (name, m) in &entries {
        write_str_u16(&mut wm, name)?;
        write_str_u16(&mut wm, &m.slot)?;
        write_str_u16(&mut wm, &m.category)?;
        write_str_u16(&mut wm, &m.size)?;
        for val in [
            m.cpu,
            m.powergrid,
            m.cap_need,
            m.duration,
            m.calibration,
            m.hp_bonus,
            m.hp_mult,
            m.shield_hp_pct,
            m.armor_hp_pct,
            m.cpu_bonus_pct,
            m.pg_bonus_pct,
            m.dps,
            m.volley,
            m.rep_amount,
        ] {
            wm.write_all(&val.to_le_bytes())?;
        }
        write_str_u32(&mut wd, &m.description)?;
    }

    wm.flush()?;
    wd.flush()?;
    Ok(())
}
