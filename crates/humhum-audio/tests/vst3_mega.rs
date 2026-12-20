use humhum_audio::{OfflineBounceEngine, Vst3AudioBridge};
use humhum_compiler::{Vst3CompileContext, compile_with_vst3};
use humhum_schema::{
    Articulation, ChordEvent, ChordQuality, Clip, ClipContent, ClipId, Command, DspKind, DspNodeId,
    DspSlot, ExpressionKind, ExpressionLane, ExpressionPoint, InstrumentProfile, MixerChannel,
    NativeSynthConfig, NativeSynthPreset, NoteId, OutputTarget, PluginInstanceId, ProjectState,
    SemanticNote, SendRoute, SoundSource, SymbolicClip, Track, TrackId, TrackKind,
    Vst3PluginConfig,
};
use humhum_state::{
    BLOBS_DIR, BlobStore, ProjectStore, TRACKS_DIR, load_project_dir, save_project_dir,
};
use humhum_worker_ipc::{Vst3PluginDescriptor, Vst3WorkerProcess};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn routing_fixture() -> ProjectState {
    use NativeSynthPreset::*;
    let mut project = humhum_state::create_demo_project();
    project.name = "59-track routing stress test".into();
    project.global.tempo_map[0].bpm = 96.0;
    project.global.sections[0].duration_beats = 264.0;
    project.global.loop_region = Some(humhum_schema::BeatRange {
        start_beat: 0.0,
        end_beat: 264.0,
    });
    let pattern = std::mem::take(&mut project.global.chord_track);
    for bar in 0..66 {
        let mut chord = pattern[bar % pattern.len()].clone();
        chord.id = humhum_schema::ChordEventId::new();
        chord.start_beat = bar as f64 * 4.0;
        project.global.chord_track.push(chord);
    }
    project.constraints.clear();
    project.tracks.clear();
    let buses = [
        "Vocals Bus",
        "Piano Bus",
        "Rhythm Bus",
        "Strings Bus",
        "Hall Reverb Bus",
    ]
    .map(|name| {
        let id = TrackId::new();
        project.tracks.push(Track {
            id,
            input: None,
            name: name.into(),
            color: "#22d3ee".into(),
            color_mode: None,
            kind: TrackKind::Bus,
            source: SoundSource::None,
            profile_id: None,
            mixer: MixerChannel {
                volume_db: 0.0,
                pan: 0.0,
                mute: false,
                solo: false,
                output_target: OutputTarget::Master,
            },
            sends: vec![],
            dsp_chain: vec![],
            clips: vec![],
        });
        id
    });
    // Offset the second voice of each test pattern to exercise independent routing.
    for (part, (preset, bus, base)) in [
        (ConcertFlute, 0, 60),
        (AcousticPiano, 1, 48),
        (UprightBass, 2, 36),
        (DrumKit, 2, 36),
        (OrchestralStrings, 3, 48),
        (SoloCello, 3, 36),
        (SoloViolin, 3, 60),
    ]
    .into_iter()
    .enumerate()
    {
        for voice in 0..2 {
            let notes = project
                .global
                .chord_track
                .iter()
                .map(|chord| {
                    let pitch = if preset == DrumKit {
                        [36, 38][voice]
                    } else {
                        base + chord.root_pitch_class + [0, 7][voice]
                    };
                    note(
                        pitch,
                        chord.start_beat + voice as f64 * 1.5,
                        1.25,
                        0.76,
                        Articulation::Normal,
                    )
                })
                .collect();
            let mut track = make_instrument_track(
                &format!("Probe {part}-{voice}"),
                "#6366f1",
                SoundSource::NativeSynth(NativeSynthConfig::from_preset(preset)),
                None,
                -10.0,
                [-0.3, 0.3][voice],
                buses[bus],
                vec![],
                notes,
                vec![],
            );
            track.sends.push(SendRoute {
                target_bus: buses[4],
                gain_db: -18.0,
                pre_fader: false,
            });
            project.tracks.push(track);
        }
    }
    project
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn vault_vst3_dir() -> PathBuf {
    repo_root().join("target/test-assets").join("vst3")
}

fn vault_sfz_dir() -> PathBuf {
    repo_root().join("target/test-assets").join("sfz")
}

fn load_all_profiles() -> HashMap<String, InstrumentProfile> {
    let dir = repo_root().join("resources/profiles");
    let mut map = HashMap::new();
    for entry in fs::read_dir(&dir).expect("read profiles dir") {
        let entry = entry.expect("profile entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let raw = fs::read_to_string(&path).expect("read profile toml");
            let profile: InstrumentProfile = toml::from_str(&raw).expect("parse profile toml");
            map.insert(profile.id.clone(), profile);
        }
    }
    map
}

fn find_plugin_exact<'a>(
    plugins: &'a [Vst3PluginDescriptor],
    name_substr: &str,
    want_instrument: bool,
) -> &'a Vst3PluginDescriptor {
    let needle = name_substr.to_lowercase();
    plugins
        .iter()
        .find(|p| p.is_instrument == want_instrument && p.name.to_lowercase().contains(&needle))
        .unwrap_or_else(|| {
            panic!("missing VST3 plugin matching '{name_substr}' (instrument={want_instrument})")
        })
}

fn decode_juce_base64(s: &str) -> Vec<u8> {
    const ALPHABET: &[u8] = b".ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+";
    let dot = s.find('.').expect("missing JUCE size dot");
    let expected_len: usize = s[..dot].parse().expect("parse JUCE size prefix");
    let data = &s.as_bytes()[dot + 1..];
    let mut rev = [255u8; 256];
    for (idx, &ch) in ALPHABET.iter().enumerate() {
        rev[ch as usize] = idx as u8;
    }
    let mut out = Vec::with_capacity(expected_len + 3);
    for chunk in data.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let c0 = u32::from(rev[chunk[0] as usize]);
        let c1 = u32::from(rev[chunk[1] as usize]);
        let c2 = u32::from(rev[chunk[2] as usize]);
        let c3 = u32::from(rev[chunk[3] as usize]);
        let packed = c0 | (c1 << 6) | (c2 << 12) | (c3 << 18);
        out.push((packed & 0xFF) as u8);
        if out.len() < expected_len {
            out.push(((packed >> 8) & 0xFF) as u8);
        }
        if out.len() < expected_len {
            out.push(((packed >> 16) & 0xFF) as u8);
        }
    }
    out.truncate(expected_len);
    out
}

fn encode_juce_base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b".ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+";
    let mut out = format!("{}.", bytes.len());
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let packed = b0 | (b1 << 8) | (b2 << 16);
        out.push(ALPHABET[(packed & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 6) & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 12) & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 18) & 0x3F) as usize] as char);
    }
    out
}

fn build_sfizz_chunk_for_sfz(default_raw: &[u8], sfz_path: &Path) -> Vec<u8> {
    let xml = String::from_utf8_lossy(&default_raw[8..]);
    let s = xml.find("<IComponent>").expect("<IComponent>");
    let e = xml.find("</IComponent>").expect("</IComponent>");
    let icomp = decode_juce_base64(&xml[s + "<IComponent>".len()..e]);
    assert!(icomp.len() >= 13 && icomp[0..8] == [5, 0, 0, 0, 0, 0, 0, 0]);
    let norm = sfz_path.to_string_lossy().replace('\\', "/");
    let path_bytes = norm.as_bytes();
    let len_with_null = (path_bytes.len() + 1) as u32;

    let mut new_icomp = Vec::with_capacity(icomp.len() + path_bytes.len());
    new_icomp.extend_from_slice(&icomp[0..8]);
    new_icomp.extend_from_slice(&len_with_null.to_le_bytes());
    new_icomp.extend_from_slice(path_bytes);
    new_icomp.push(0);
    new_icomp.extend_from_slice(&icomp[13..]);

    let new_icomp_b64 = encode_juce_base64(&new_icomp);
    let new_xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\n<VST3PluginState>\n  <IComponent>{new_icomp_b64}</IComponent>\n</VST3PluginState>\n"
    );
    let xml_bytes = new_xml.as_bytes();
    let mut final_raw = Vec::with_capacity(8 + xml_bytes.len() + 1);
    final_raw.extend_from_slice(b"VC2!");
    final_raw.extend_from_slice(&(xml_bytes.len() as u32).to_le_bytes());
    final_raw.extend_from_slice(xml_bytes);
    final_raw.push(0);
    final_raw
}

fn note(
    pitch: u8,
    start_beat: f64,
    duration_beats: f64,
    velocity: f32,
    articulation: Articulation,
) -> SemanticNote {
    SemanticNote {
        channel: 1,
        id: NoteId::new(),
        pitch,
        start_beat,
        duration_beats,
        velocity,
        articulation,
        humanize_offset_ms: 4.0,
        performance: None,
    }
}

fn bar_chord(chords: &[ChordEvent], beat: f64) -> &ChordEvent {
    chords
        .iter()
        .find(|c| beat >= c.start_beat && beat < c.start_beat + c.duration_beats)
        .unwrap_or(&chords[0])
}

fn third_interval(q: ChordQuality) -> u8 {
    match q {
        ChordQuality::Minor | ChordQuality::Min7 | ChordQuality::Dim => 3,
        ChordQuality::Sus2 => 2,
        ChordQuality::Sus4 => 5,
        _ => 4,
    }
}

fn seventh_interval(q: ChordQuality) -> u8 {
    match q {
        ChordQuality::Maj7 => 11,
        ChordQuality::Dim => 9,
        _ => 10,
    }
}

fn make_vst3_cfg(desc: &Vst3PluginDescriptor, state_blob: Option<String>) -> Vst3PluginConfig {
    Vst3PluginConfig {
        instance_id: PluginInstanceId::new(),
        plugin_id: desc.plugin_id.clone(),
        class_id: desc.class_id.clone(),
        installation_id: desc.plugin_id.clone(),
        plugin_path: desc.path.clone(),
        plugin_name: desc.name.clone(),
        vendor: desc.vendor.clone(),
        is_instrument: desc.is_instrument,
        reported_latency_samples: 0,
        state_blob,
        instrument_selection: None,
    }
}

fn make_vst3_fx_slot(desc: &Vst3PluginDescriptor) -> DspSlot {
    DspSlot {
        id: DspNodeId::new(),
        enabled: true,
        kind: DspKind::ExternalVst3(make_vst3_cfg(desc, None)),
    }
}

#[allow(clippy::too_many_arguments)]
fn make_instrument_track(
    name: &str,
    color: &str,
    source: SoundSource,
    profile_id: Option<&str>,
    volume_db: f32,
    pan: f32,
    bus_id: TrackId,
    dsp_chain: Vec<DspSlot>,
    notes: Vec<SemanticNote>,
    expression_lanes: Vec<ExpressionLane>,
) -> Track {
    Track {
        id: TrackId::new(),
        input: None,
        name: name.to_string(),
        color: color.to_string(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source,
        profile_id: profile_id.map(str::to_string),
        mixer: MixerChannel {
            volume_db,
            pan,
            mute: false,
            solo: false,
            output_target: OutputTarget::Bus { bus_id },
        },
        sends: Vec::new(),
        dsp_chain,
        clips: vec![Clip {
            id: ClipId::new(),
            name: format!("{name} Part"),
            start_beat: 0.0,
            duration_beats: 264.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes,
                expression_lanes,
            }),
        }],
    }
}

fn dyn_lane(points: &[(f64, f32)]) -> ExpressionLane {
    ExpressionLane {
        kind: ExpressionKind::Dynamics,
        points: points
            .iter()
            .map(|&(beat, value)| ExpressionPoint { beat, value })
            .collect(),
    }
}

fn collect_configs(state: &ProjectState) -> Vec<Vst3PluginConfig> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for t in &state.tracks {
        if let SoundSource::ExternalVst3(cfg) = &t.source
            && seen.insert(cfg.instance_id)
        {
            out.push(cfg.clone());
        }
        for s in &t.dsp_chain {
            if s.enabled
                && let DspKind::ExternalVst3(cfg) = &s.kind
                && seen.insert(cfg.instance_id)
            {
                out.push(cfg.clone());
            }
        }
    }
    for s in &state.master.dsp_chain {
        if s.enabled
            && let DspKind::ExternalVst3(cfg) = &s.kind
            && seen.insert(cfg.instance_id)
        {
            out.push(cfg.clone());
        }
    }
    out
}

fn load_configs_into_worker(
    proc: &Vst3WorkerProcess,
    configs: &[Vst3PluginConfig],
    blobs: &BlobStore,
    staging_dir: &Path,
    is_offline: bool,
) -> Vst3CompileContext {
    let mut ctx = Vst3CompileContext::default();
    for (slot_idx, cfg) in configs.iter().enumerate() {
        let info = proc
            .load_plugin_with_class_id(
                slot_idx as u32,
                cfg.plugin_path.clone(),
                Some(cfg.plugin_id.clone()),
                cfg.class_id.clone(),
                is_offline,
            )
            .unwrap_or_else(|e| panic!("load_plugin slot {slot_idx} ('{}'): {e}", cfg.plugin_name));
        let mut latency_samples = info.latency_samples;
        if let Some(blob_hash) = &cfg.state_blob {
            let state_path = blobs
                .resolve_file_path(blob_hash, staging_dir)
                .unwrap_or_else(|e| {
                    panic!(
                        "resolve blob '{blob_hash}' slot {slot_idx} ('{}'): {e}",
                        cfg.plugin_name
                    )
                });
            let state_info = proc
                .set_state_file(slot_idx as u32, &state_path)
                .unwrap_or_else(|e| {
                    panic!(
                        "set_state_file slot {slot_idx} ('{}'): {e}",
                        cfg.plugin_name
                    )
                });
            latency_samples = state_info.latency_samples;
        }
        ctx.slots
            .insert(cfg.instance_id, (slot_idx, latency_samples));
    }
    ctx
}

#[test]
fn routing_59_track_vst3_mega_cold_reload_and_wav_export() {
    let vst3_dir = vault_vst3_dir();
    let sfz_root = vault_sfz_dir();
    let profiles = load_all_profiles();

    // 1. Scan all 12 VST3 bundles in the vault & grab sfizz clean template chunk
    let worker1 = Vst3WorkerProcess::spawn(48_000).expect("spawn worker1");
    let scanned = worker1
        .scan_plugins(vec![vst3_dir.to_string_lossy().into_owned()])
        .expect("scan vst3 vault");
    assert!(
        scanned.len() >= 12,
        "expected >=12 scanned VST3 bundles, found {}",
        scanned.len()
    );

    let sfizz_desc = find_plugin_exact(&scanned, "sfizz", true);
    let dexed_desc = find_plugin_exact(&scanned, "Dexed", true);
    let surge_xt_desc = find_plugin_exact(&scanned, "Surge XT", true);
    let surge_fx_desc = find_plugin_exact(&scanned, "Surge XT Effects", false);
    let zl_eq_desc = find_plugin_exact(&scanned, "ZL Equalizer", false);
    let mod_eq_desc = find_plugin_exact(&scanned, "modEQ", false);
    let zl_comp_desc = find_plugin_exact(&scanned, "ZL Compressor", false);
    let zl_lim_desc = find_plugin_exact(&scanned, "ZL Limiter", false);
    let df_hall_desc = find_plugin_exact(&scanned, "Dragonfly Hall", false);
    let df_plate_desc = find_plugin_exact(&scanned, "Dragonfly Plate", false);
    let df_room_desc = find_plugin_exact(&scanned, "Dragonfly Room", false);
    let df_early_desc = find_plugin_exact(&scanned, "Dragonfly Early", false);

    let tmp_blobs = tempfile::tempdir().expect("temp blob staging");
    let blobs = BlobStore::new();
    let default_sfizz_path = tmp_blobs.path().join("sfizz_default.bin");
    worker1
        .load_plugin(
            0,
            sfizz_desc.path.clone(),
            Some(sfizz_desc.plugin_uid.clone()),
            false,
        )
        .expect("load template sfizz");
    worker1
        .get_state_chunk_to_file(0, &default_sfizz_path)
        .expect("capture default sfizz chunk");
    let default_sfizz_bytes = fs::read(&default_sfizz_path).expect("read default sfizz bin");
    worker1.unload_plugin(0).expect("unload template sfizz");

    let sfizz_cfg = |rel_sfz: &str, label: &str| {
        let p = sfz_root.join(rel_sfz);
        assert!(p.is_file(), "missing SFZ file: {}", p.display());
        let chunk_bytes = build_sfizz_chunk_for_sfz(&default_sfizz_bytes, &p);
        let hash = blobs.put(chunk_bytes).expect("store sfizz state blob");
        let mut cfg = make_vst3_cfg(sfizz_desc, Some(hash));
        cfg.plugin_name = format!("sfizz ({label})");
        cfg
    };

    let mut project = routing_fixture();
    humhum_state::validate_project(&project).expect("valid routing fixture");

    let find_bus_id = |name_substr: &str| -> TrackId {
        project
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Bus && t.name.contains(name_substr))
            .unwrap_or_else(|| panic!("missing bus '{name_substr}'"))
            .id
    };
    let vocals_bus_id = find_bus_id("Vocals Bus");
    let piano_bus_id = find_bus_id("Piano Bus");
    let rhythm_bus_id = find_bus_id("Rhythm Bus");
    let strings_bus_id = find_bus_id("Strings Bus");
    let hall_bus_id = find_bus_id("Hall Reverb Bus");

    let synth_guitar_bus_id = TrackId::new();
    let plate_room_bus_id = TrackId::new();

    // Wire ALL 9 VST3 Effect bundles across existing Buses + Master
    for t in &mut project.tracks {
        if t.id == vocals_bus_id {
            t.dsp_chain.push(make_vst3_fx_slot(zl_eq_desc));
        } else if t.id == piano_bus_id {
            t.dsp_chain.push(make_vst3_fx_slot(mod_eq_desc));
        } else if t.id == rhythm_bus_id {
            t.dsp_chain.push(make_vst3_fx_slot(mod_eq_desc));
            t.dsp_chain.push(make_vst3_fx_slot(zl_comp_desc));
            t.dsp_chain.push(make_vst3_fx_slot(df_room_desc));
            t.sends.push(SendRoute {
                target_bus: plate_room_bus_id,
                gain_db: -15.0,
                pre_fader: false,
            });
        } else if t.id == strings_bus_id {
            t.dsp_chain.push(make_vst3_fx_slot(zl_eq_desc));
            t.dsp_chain.push(make_vst3_fx_slot(zl_comp_desc));
            t.dsp_chain.push(make_vst3_fx_slot(df_early_desc));
        } else if t.id == hall_bus_id {
            t.dsp_chain.push(make_vst3_fx_slot(df_hall_desc));
        }
    }

    // Add Synth & Guitar Bus (Surge XT Effects + ZL Equalizer 2) & Plate Aux Bus (DragonflyPlateReverb)
    project.tracks.push(Track {
        id: synth_guitar_bus_id,
        input: None,
        name: "Synth & Guitar Bus".into(),
        color: "#22d3ee".into(),
        color_mode: None,
        kind: TrackKind::Bus,
        source: SoundSource::None,
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -1.5,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: vec![
            SendRoute {
                target_bus: hall_bus_id,
                gain_db: -14.0,
                pre_fader: false,
            },
            SendRoute {
                target_bus: plate_room_bus_id,
                gain_db: -12.0,
                pre_fader: false,
            },
        ],
        dsp_chain: vec![
            make_vst3_fx_slot(surge_fx_desc),
            make_vst3_fx_slot(zl_eq_desc),
        ],
        clips: Vec::new(),
    });
    project.tracks.push(Track {
        id: plate_room_bus_id,
        input: None,
        name: "Plate & Room Aux Bus".into(),
        color: "#06b6d4".into(),
        color_mode: None,
        kind: TrackKind::Bus,
        source: SoundSource::None,
        profile_id: None,
        mixer: MixerChannel {
            volume_db: -9.0,
            pan: 0.0,
            mute: false,
            solo: false,
            output_target: OutputTarget::Master,
        },
        sends: Vec::new(),
        dsp_chain: vec![make_vst3_fx_slot(df_plate_desc)],
        clips: Vec::new(),
    });

    // Master chain: insert ZL Equalizer 2 + ZL Compressor + ZL Limiter (682 smp PDC!)
    project.master.dsp_chain.push(make_vst3_fx_slot(zl_eq_desc));
    project
        .master
        .dsp_chain
        .push(make_vst3_fx_slot(zl_comp_desc));
    project
        .master
        .dsp_chain
        .push(make_vst3_fx_slot(zl_lim_desc));

    let chords = project.global.chord_track.clone();
    let leg = Articulation::Legato;
    let norm = Articulation::Normal;
    let stac = Articulation::Staccato;
    let spic = Articulation::Spiccato;
    let pizz = Articulation::Pizzicato;
    let acc = Articulation::Accent;

    // 3. Add remaining 6 NativeSynthPresets so ALL 13 NativeSynthPreset variants are exercised!
    let mut ep_notes = Vec::new();
    let mut pad_notes = Vec::new();
    let mut pluck_notes = Vec::new();
    let mut organ_notes = Vec::new();
    let mut brass_notes = Vec::new();
    let mut blues_notes = Vec::new();

    for bar_idx in 8..62 {
        let beat0 = (bar_idx as f64) * 4.0;
        let c = bar_chord(&chords, beat0);
        let r = c.root_pitch_class;
        let bass = if r >= 8 { 24 + r } else { 36 + r }; // ~32..43
        let root_mid = 48 + r;
        let third = third_interval(c.quality);
        let sev = seventh_interval(c.quality);

        // ElectricPiano, WarmPad, PluckBass across most bars
        ep_notes.push(note(root_mid + 12, beat0 + 0.5, 2.8, 0.58, norm));
        ep_notes.push(note(root_mid + 12 + third, beat0 + 1.5, 2.0, 0.54, norm));

        pad_notes.push(note(root_mid, beat0, 3.85, 0.45, leg));
        pad_notes.push(note(root_mid + 7, beat0, 3.85, 0.42, leg));

        pluck_notes.push(note(bass, beat0, 0.9, 0.65, stac));
        pluck_notes.push(note(bass + 7, beat0 + 2.0, 0.9, 0.56, norm));

        if (16..54).contains(&bar_idx) {
            organ_notes.push(note(root_mid + third, beat0, 3.7, 0.46, leg));
            organ_notes.push(note(root_mid + sev, beat0 + 0.25, 3.4, 0.44, leg));
        }
        if (38..54).contains(&bar_idx) {
            brass_notes.push(note(root_mid + 12, beat0, 1.5, 0.62, acc));
            brass_notes.push(note(root_mid + 12 + 7, beat0 + 2.0, 1.6, 0.60, norm));
        }
        if (24..56).contains(&bar_idx) {
            blues_notes.push(note(root_mid + 12 + third, beat0 + 0.5, 0.65, 0.56, norm));
            blues_notes.push(note(root_mid + 12 + sev, beat0 + 2.5, 0.85, 0.58, norm));
        }
    }

    type NativeAddition<'a> = (
        &'a str,
        &'a str,
        NativeSynthPreset,
        Option<&'a str>,
        TrackId,
        Vec<SemanticNote>,
    );
    let native_additions: &[NativeAddition<'_>] = &[
        (
            "Native EPiano Rhodes Layer",
            "#10b981",
            NativeSynthPreset::ElectricPiano,
            Some("native_keys"),
            piano_bus_id,
            ep_notes,
        ),
        (
            "Native Warm Pad Bloom",
            "#6366f1",
            NativeSynthPreset::WarmPad,
            Some("native_strings_demo"),
            strings_bus_id,
            pad_notes,
        ),
        (
            "Native Pluck Bass Double",
            "#f59e0b",
            NativeSynthPreset::PluckBass,
            Some("native_acoustic"),
            rhythm_bus_id,
            pluck_notes,
        ),
        (
            "Native Hammond B3 Swells",
            "#14b8a6",
            NativeSynthPreset::HammondOrgan,
            Some("native_keys"),
            synth_guitar_bus_id,
            organ_notes,
        ),
        (
            "Native Jazz Brass Mutes",
            "#f43f5e",
            NativeSynthPreset::JazzBrass,
            Some("native_strings_demo"),
            strings_bus_id,
            brass_notes,
        ),
        (
            "Native Blues Guitar Comp",
            "#84cc16",
            NativeSynthPreset::BluesGuitar,
            Some("native_acoustic"),
            synth_guitar_bus_id,
            blues_notes,
        ),
    ];
    for (name, color, preset, prof, bus, notes) in native_additions {
        project.tracks.push(make_instrument_track(
            name,
            color,
            SoundSource::NativeSynth(NativeSynthConfig::from_preset(*preset)),
            *prof,
            -18.0,
            0.0,
            *bus,
            Vec::new(),
            notes.clone(),
            Vec::new(),
        ));
    }

    // 4. Add 32 VST3 Instrument Tracks spanning Drums, Bass, Guitar, Keys, Winds, Synths, SSO Strings!
    // 4A. Drums (8 sfizz tracks)
    let mut all_kit_notes = Vec::new();
    let mut kick_notes = Vec::new();
    let mut snare_notes = Vec::new();
    let mut hat_notes = Vec::new();
    let mut hitom_notes = Vec::new();
    let mut lotom_notes = Vec::new();
    let mut ride_notes = Vec::new();
    let mut crash_notes = Vec::new();

    for bar_idx in 8..60 {
        let beat0 = (bar_idx as f64) * 4.0;
        all_kit_notes.push(note(35, beat0, 0.4, 0.78, norm));
        all_kit_notes.push(note(42, beat0 + 1.0, 0.3, 0.62, norm));
        all_kit_notes.push(note(40, beat0 + 2.0, 0.4, 0.68, norm));
        all_kit_notes.push(note(52, beat0 + 3.0, 0.8, 0.58, norm));

        if bar_idx >= 16 {
            kick_notes.push(note(35, beat0, 0.45, 0.84, norm));
            kick_notes.push(note(35, beat0 + 2.5, 0.45, 0.72, norm));
            hat_notes.push(note(42, beat0 + 0.5, 0.25, 0.65, norm));
            hat_notes.push(note(42, beat0 + 1.5, 0.25, 0.68, norm));
            hat_notes.push(note(42, beat0 + 2.5, 0.25, 0.62, norm));
            hat_notes.push(note(42, beat0 + 3.5, 0.25, 0.70, norm));
        }
        if (24..56).contains(&bar_idx) {
            snare_notes.push(note(40, beat0 + 1.0, 0.4, 0.78, norm));
            snare_notes.push(note(40, beat0 + 3.0, 0.4, 0.80, norm));
            ride_notes.push(note(52, beat0, 0.9, 0.64, norm));
            ride_notes.push(note(52, beat0 + 1.0, 0.7, 0.58, norm));
            ride_notes.push(note(52, beat0 + 2.0, 0.9, 0.66, norm));
            ride_notes.push(note(52, beat0 + 3.0, 0.7, 0.60, norm));
        }
        if matches!(bar_idx, 15 | 23 | 37 | 45 | 53) {
            hitom_notes.push(note(45, beat0 + 2.0, 0.4, 0.82, norm));
            hitom_notes.push(note(45, beat0 + 2.5, 0.4, 0.86, norm));
            lotom_notes.push(note(43, beat0 + 3.0, 0.5, 0.84, norm));
            lotom_notes.push(note(43, beat0 + 3.5, 0.5, 0.88, norm));
        }
        if matches!(bar_idx, 16 | 24 | 38 | 46 | 54) {
            crash_notes.push(note(55, beat0, 2.5, 0.76, norm));
        }
    }

    let drum_tracks: &[(&str, &str, f32, Vec<SemanticNote>)] = &[
        (
            "VST3 Salamander Full Kit",
            "drums/ALL.sfz",
            -17.0,
            all_kit_notes,
        ),
        ("VST3 Kick Drum", "drums/kick.sfz", -14.0, kick_notes),
        ("VST3 Snare Drum", "drums/snare.sfz", -16.0, snare_notes),
        ("VST3 Hi-Hat", "drums/hihat.sfz", -19.0, hat_notes),
        ("VST3 Hi Tom", "drums/hitom.sfz", -17.0, hitom_notes),
        ("VST3 Lo Tom", "drums/lotom.sfz", -17.0, lotom_notes),
        ("VST3 Ride Cymbal", "drums/ride.sfz", -19.0, ride_notes),
        ("VST3 Crashes FX", "drums/crashesFX.sfz", -19.0, crash_notes),
    ];
    for (name, rel, vol, notes) in drum_tracks {
        project.tracks.push(make_instrument_track(
            name,
            "#f59e0b",
            SoundSource::ExternalVst3(sfizz_cfg(rel, name)),
            None,
            *vol,
            0.0,
            rhythm_bus_id,
            Vec::new(),
            notes.clone(),
            Vec::new(),
        ));
    }

    // 4B. Bass (3 sfizz upright basses + 1 Surge XT sub bass)
    let mut bass_pizz_notes = Vec::new();
    let mut bass_arco_notes = Vec::new();
    let mut bass_sw_notes = Vec::new();
    let mut surge_sub_notes = Vec::new();

    for bar_idx in 8..62 {
        let beat0 = (bar_idx as f64) * 4.0;
        let c = bar_chord(&chords, beat0);
        let root_lo = if c.root_pitch_class >= 8 {
            24 + c.root_pitch_class
        } else {
            36 + c.root_pitch_class
        };
        bass_pizz_notes.push(note(root_lo, beat0, 1.8, 0.80, norm));
        bass_pizz_notes.push(note(root_lo + 7, beat0 + 2.0, 1.5, 0.72, norm));

        if (24..58).contains(&bar_idx) {
            bass_arco_notes.push(note(root_lo, beat0, 3.6, 0.74, norm));
        }
        if (38..56).contains(&bar_idx) {
            bass_sw_notes.push(note(root_lo, beat0, 1.8, 0.76, norm));
            bass_sw_notes.push(note(root_lo + 5, beat0 + 2.0, 1.7, 0.70, norm));
            surge_sub_notes.push(note(root_lo - 12, beat0, 3.6, 0.62, norm));
        }
    }

    project.tracks.push(make_instrument_track(
        "VST3 Upright Bass Pizz",
        "#d97706",
        SoundSource::ExternalVst3(sfizz_cfg(
            "bass/d_smolken_rubner_bass_pizz.sfz",
            "Bass Pizz",
        )),
        None,
        -15.0,
        -0.06,
        rhythm_bus_id,
        Vec::new(),
        bass_pizz_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 Upright Bass Arco",
        "#b45309",
        SoundSource::ExternalVst3(sfizz_cfg(
            "bass/d_smolken_rubner_bass_arco.sfz",
            "Bass Arco",
        )),
        None,
        -16.5,
        0.06,
        rhythm_bus_id,
        Vec::new(),
        bass_arco_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 Double Bass Switched",
        "#92400e",
        SoundSource::ExternalVst3(sfizz_cfg(
            "bass/d_smolken_rubner_bass_switched.sfz",
            "Bass Switched",
        )),
        None,
        -16.5,
        0.0,
        rhythm_bus_id,
        Vec::new(),
        bass_sw_notes,
        Vec::new(),
    ));
    let mut surge_sub_cfg = make_vst3_cfg(surge_xt_desc, None);
    surge_sub_cfg.plugin_name = "Surge XT (Sub Bass)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Surge XT Sub Bass",
        "#f97316",
        SoundSource::ExternalVst3(surge_sub_cfg),
        None,
        -20.0,
        0.0,
        rhythm_bus_id,
        Vec::new(),
        surge_sub_notes,
        Vec::new(),
    ));

    // 4C. Guitars, Keys, Woodwind & Dexed FM Synths (9 tracks)
    let mut ovation_notes = Vec::new();
    let mut funk_notes = Vec::new();
    let mut sal_piano_notes = Vec::new();
    let mut jrhodes_notes = Vec::new();
    let mut flute_notes = Vec::new();
    let mut dexed_ep_notes = Vec::new();
    let mut dexed_bell_notes = Vec::new();
    let mut dexed_lead_notes = Vec::new();
    let mut surge_pad_notes = Vec::new();

    for bar_idx in 4..62 {
        let beat0 = (bar_idx as f64) * 4.0;
        let c = bar_chord(&chords, beat0);
        let mid = 48 + c.root_pitch_class;
        let third = third_interval(c.quality);
        let sev = seventh_interval(c.quality);

        ovation_notes.push(note(mid, beat0, 0.9, 0.72, norm));
        ovation_notes.push(note(mid + 7, beat0 + 1.0, 0.9, 0.66, norm));
        ovation_notes.push(note(mid + 12 + third, beat0 + 2.0, 0.9, 0.68, norm));
        ovation_notes.push(note(mid + 12 + 7, beat0 + 3.0, 0.9, 0.64, norm));

        sal_piano_notes.push(note(mid - 12, beat0, 3.8, 0.66, norm));
        sal_piano_notes.push(note(mid + 12 + third, beat0 + 0.5, 3.0, 0.60, norm));
        sal_piano_notes.push(note(mid + 12 + 7, beat0 + 1.0, 2.6, 0.58, norm));

        jrhodes_notes.push(note(mid + 12, beat0, 3.7, 0.64, norm));
        jrhodes_notes.push(note(mid + 12 + sev, beat0 + 0.5, 3.2, 0.58, norm));

        dexed_ep_notes.push(note(mid + 12, beat0 + 1.0, 2.5, 0.56, norm));
        dexed_bell_notes.push(note(mid + 24, beat0, 1.5, 0.52, norm));
        surge_pad_notes.push(note(mid + third, beat0, 3.8, 0.48, norm));
        surge_pad_notes.push(note(mid + 7, beat0, 3.8, 0.46, norm));

        if (24..56).contains(&bar_idx) {
            funk_notes.push(note(mid + third, beat0 + 0.5, 0.35, 0.72, stac));
            funk_notes.push(note(mid + sev, beat0 + 1.5, 0.35, 0.70, stac));
            funk_notes.push(note(mid + 12, beat0 + 2.5, 0.35, 0.74, stac));
            flute_notes.push(note(mid + 24, beat0, 1.8, 0.76, leg));
            flute_notes.push(note(mid + 24 + third, beat0 + 2.0, 1.7, 0.72, leg));
            dexed_lead_notes.push(note(mid + 12 + 7, beat0 + 0.5, 1.4, 0.54, norm));
        }
    }

    project.tracks.push(make_instrument_track(
        "VST3 Ovation Acoustic Guitar",
        "#84cc16",
        SoundSource::ExternalVst3(sfizz_cfg(
            "guitar_acoustic/OvationGuitar-master/Ovation Guitar (mw1 for 12-string).sfz",
            "Ovation Guitar",
        )),
        None,
        -17.0,
        -0.25,
        synth_guitar_bus_id,
        Vec::new(),
        ovation_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 Damiens Funky Guitar",
        "#a3e635",
        SoundSource::ExternalVst3(sfizz_cfg(
            "guitar_funk/DamiensFunkyGuitar-master/Damiens funky guitar.sfz",
            "Funk Guitar",
        )),
        None,
        -18.0,
        0.28,
        synth_guitar_bus_id,
        Vec::new(),
        funk_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 Salamander Grand Piano",
        "#38bdf8",
        SoundSource::ExternalVst3(sfizz_cfg(
            "piano/Salamander Grand Piano V3.sfz",
            "Salamander Piano",
        )),
        None,
        -15.5,
        0.0,
        piano_bus_id,
        vec![make_vst3_fx_slot(zl_eq_desc)],
        sal_piano_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 jRhodes Electric Piano",
        "#06b6d4",
        SoundSource::ExternalVst3(sfizz_cfg(
            "rhodes/jlearman.jRhodes3c-master/jRhodes3c-looped-flac-sfz/_jRhodes-stereo-looped.sfz",
            "jRhodes",
        )),
        None,
        -16.5,
        -0.18,
        piano_bus_id,
        Vec::new(),
        jrhodes_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 Ixox Concert Flute",
        "#2dd4bf",
        SoundSource::ExternalVst3(sfizz_cfg(
            "flute/Ixox.Flute-master/Ixox Flute.sfz",
            "Ixox Flute",
        )),
        None,
        -17.0,
        0.16,
        vocals_bus_id,
        Vec::new(),
        flute_notes,
        Vec::new(),
    ));

    let mut dexed_ep_cfg = make_vst3_cfg(dexed_desc, None);
    dexed_ep_cfg.plugin_name = "Dexed (FM E-Piano)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Dexed FM E-Piano",
        "#34d399",
        SoundSource::ExternalVst3(dexed_ep_cfg),
        None,
        -22.0,
        0.22,
        piano_bus_id,
        Vec::new(),
        dexed_ep_notes,
        Vec::new(),
    ));
    let mut dexed_bell_cfg = make_vst3_cfg(dexed_desc, None);
    dexed_bell_cfg.plugin_name = "Dexed (FM Celesta Bell)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Dexed FM Celesta Bell",
        "#60a5fa",
        SoundSource::ExternalVst3(dexed_bell_cfg),
        None,
        -23.0,
        -0.22,
        vocals_bus_id,
        Vec::new(),
        dexed_bell_notes,
        Vec::new(),
    ));
    let mut dexed_lead_cfg = make_vst3_cfg(dexed_desc, None);
    dexed_lead_cfg.plugin_name = "Dexed (FM Lead Counter)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Dexed FM Lead Counter",
        "#c084fc",
        SoundSource::ExternalVst3(dexed_lead_cfg),
        None,
        -22.5,
        0.14,
        synth_guitar_bus_id,
        vec![make_vst3_fx_slot(mod_eq_desc)],
        dexed_lead_notes,
        Vec::new(),
    ));
    let mut surge_pad_cfg = make_vst3_cfg(surge_xt_desc, None);
    surge_pad_cfg.plugin_name = "Surge XT (Warm Analog Pad)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Surge XT Warm Analog Pad",
        "#818cf8",
        SoundSource::ExternalVst3(surge_pad_cfg),
        None,
        -22.5,
        0.0,
        synth_guitar_bus_id,
        Vec::new(),
        surge_pad_notes,
        Vec::new(),
    ));

    // 4D. Hybrid Synths & String Cyborgs (5 tracks)
    let mut surge_arp_notes = Vec::new();
    let mut surge_lead_notes = Vec::new();
    let mut cyborg_bh_notes = Vec::new();
    let mut cyborg_if_notes = Vec::new();
    let mut cyborg_zn_notes = Vec::new();

    for bar_idx in 16..58 {
        let beat0 = (bar_idx as f64) * 4.0;
        let c = bar_chord(&chords, beat0);
        let mid = 48 + c.root_pitch_class;
        let third = third_interval(c.quality);

        surge_arp_notes.push(note(mid + 12, beat0, 0.75, 0.56, norm));
        surge_arp_notes.push(note(mid + 12 + third, beat0 + 1.0, 0.75, 0.54, norm));
        surge_arp_notes.push(note(mid + 12 + 7, beat0 + 2.0, 0.75, 0.58, norm));
        surge_arp_notes.push(note(mid + 24, beat0 + 3.0, 0.75, 0.52, norm));

        cyborg_bh_notes.push(note(mid, beat0, 3.8, 0.62, norm));
        cyborg_if_notes.push(note(mid + 12 + third, beat0, 3.8, 0.58, norm));
        cyborg_zn_notes.push(note(mid + 12 + 7, beat0, 3.8, 0.55, norm));

        if (38..54).contains(&bar_idx) {
            surge_lead_notes.push(note(mid + 24 + third, beat0, 1.8, 0.60, norm));
            surge_lead_notes.push(note(mid + 24, beat0 + 2.0, 1.8, 0.56, norm));
        }
    }

    let mut surge_arp_cfg = make_vst3_cfg(surge_xt_desc, None);
    surge_arp_cfg.plugin_name = "Surge XT (Pluck Arp)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Surge XT Pluck Arp",
        "#a855f7",
        SoundSource::ExternalVst3(surge_arp_cfg),
        None,
        -22.5,
        -0.30,
        synth_guitar_bus_id,
        Vec::new(),
        surge_arp_notes,
        Vec::new(),
    ));
    let mut surge_lead_cfg = make_vst3_cfg(surge_xt_desc, None);
    surge_lead_cfg.plugin_name = "Surge XT (Chorus Lead)".into();
    project.tracks.push(make_instrument_track(
        "VST3 Surge XT Chorus Lead",
        "#ec4899",
        SoundSource::ExternalVst3(surge_lead_cfg),
        None,
        -23.0,
        0.30,
        synth_guitar_bus_id,
        Vec::new(),
        surge_lead_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 String Cyborgs Blackheart",
        "#6366f1",
        SoundSource::ExternalVst3(sfizz_cfg(
            "strings_synth/karoryfer.string-cyborgs-master/Programs/Blackheart.sfz",
            "Cyborgs Blackheart",
        )),
        None,
        -19.0,
        -0.35,
        strings_bus_id,
        Vec::new(),
        cyborg_bh_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 String Cyborgs Ironface",
        "#4f46e5",
        SoundSource::ExternalVst3(sfizz_cfg(
            "strings_synth/karoryfer.string-cyborgs-master/Programs/Ironface.sfz",
            "Cyborgs Ironface",
        )),
        None,
        -19.5,
        0.35,
        strings_bus_id,
        Vec::new(),
        cyborg_if_notes,
        Vec::new(),
    ));
    project.tracks.push(make_instrument_track(
        "VST3 String Cyborgs Zinc",
        "#4338ca",
        SoundSource::ExternalVst3(sfizz_cfg(
            "strings_synth/karoryfer.string-cyborgs-master/Programs/Zinc.sfz",
            "Cyborgs Zinc",
        )),
        None,
        -20.0,
        0.0,
        strings_bus_id,
        Vec::new(),
        cyborg_zn_notes,
        Vec::new(),
    ));

    // 4E. Orchestral Strings (6 SSO KS tracks exercising semantic Articulations!)
    let mut sso_vln1_notes = Vec::new();
    let mut sso_vln2_notes = Vec::new();
    let mut sso_vla_notes = Vec::new();
    let mut sso_vcl_notes = Vec::new();
    let mut sso_bas_notes = Vec::new();
    let mut sso_all_notes = Vec::new();

    for bar_idx in 24..60 {
        let beat0 = (bar_idx as f64) * 4.0;
        let c = bar_chord(&chords, beat0);
        let r = c.root_pitch_class;
        let cello_root = 48 + if r <= 3 { r + 12 } else { r };
        let bass_root = if r >= 8 { 24 + r } else { 36 + r };
        let third = third_interval(c.quality);

        // Violins I: Legato phrasing + Accent climaxes
        let art_v1 = if (46..=51).contains(&bar_idx) {
            acc
        } else {
            leg
        };
        sso_vln1_notes.push(note(cello_root + 24, beat0, 2.0, 0.78, art_v1));
        sso_vln1_notes.push(note(cello_root + 24 + third, beat0 + 2.0, 1.9, 0.80, leg));

        // Violins II: Staccato rhythmic motion in chorus, Normal sustain elsewhere
        if (38..54).contains(&bar_idx) {
            sso_vln2_notes.push(note(cello_root + 12 + third, beat0, 0.8, 0.75, stac));
            sso_vln2_notes.push(note(cello_root + 12 + 7, beat0 + 2.0, 0.8, 0.75, stac));
        } else {
            sso_vln2_notes.push(note(cello_root + 12 + third, beat0, 3.7, 0.65, norm));
        }

        // Violas: Pizzicato in Verse 2, Spiccato in Chorus
        let art_vla = if bar_idx < 38 { pizz } else { spic };
        sso_vla_notes.push(note(cello_root + 7, beat0, 0.9, 0.74, art_vla));
        sso_vla_notes.push(note(cello_root + 12, beat0 + 2.0, 0.9, 0.72, art_vla));

        // Celli: Warm Legato + Accent
        sso_vcl_notes.push(note(cello_root, beat0, 3.85, 0.82, leg));

        // Contrabasses: Pizzicato early, Normal Arco in Chorus
        let art_bas = if bar_idx < 38 { pizz } else { norm };
        sso_bas_notes.push(note(bass_root, beat0, 1.8, 0.80, art_bas));
        if (38..54).contains(&bar_idx) {
            sso_bas_notes.push(note(bass_root, beat0 + 2.0, 1.8, 0.78, norm));
        }

        // Full All-Strings Tous Ensemble (Sustain swells)
        if (38..58).contains(&bar_idx) {
            sso_all_notes.push(note(cello_root, beat0, 3.85, 0.74, norm));
            sso_all_notes.push(note(cello_root + 12 + third, beat0, 3.85, 0.70, norm));
        }
    }

    let string_dyn = dyn_lane(&[(96.0, 0.55), (152.0, 0.88), (216.0, 0.62)]);
    project.tracks.push(make_instrument_track(
        "VST3 SSO 1st Violins KS",
        "#60a5fa",
        SoundSource::ExternalVst3(sfizz_cfg(
            "sso/Sonatina Symphonic Orchestra/Strings - Performance/1st Violins KS.sfz",
            "SSO 1st Violins KS",
        )),
        None,
        -15.5,
        -0.45,
        strings_bus_id,
        Vec::new(),
        sso_vln1_notes,
        vec![string_dyn.clone()],
    ));
    project.tracks.push(make_instrument_track(
        "VST3 SSO 2nd Violins KS",
        "#3b82f6",
        SoundSource::ExternalVst3(sfizz_cfg(
            "sso/Sonatina Symphonic Orchestra/Strings - Performance/2nd Violins KS.sfz",
            "SSO 2nd Violins KS",
        )),
        None,
        -16.0,
        -0.22,
        strings_bus_id,
        Vec::new(),
        sso_vln2_notes,
        vec![string_dyn.clone()],
    ));
    project.tracks.push(make_instrument_track(
        "VST3 SSO Violas KS",
        "#2563eb",
        SoundSource::ExternalVst3(sfizz_cfg(
            "sso/Sonatina Symphonic Orchestra/Strings - Performance/Violas KS.sfz",
            "SSO Violas KS",
        )),
        None,
        -16.0,
        0.22,
        strings_bus_id,
        Vec::new(),
        sso_vla_notes,
        vec![string_dyn.clone()],
    ));
    project.tracks.push(make_instrument_track(
        "VST3 SSO Celli KS",
        "#1d4ed8",
        SoundSource::ExternalVst3(sfizz_cfg(
            "sso/Sonatina Symphonic Orchestra/Strings - Performance/Celli KS.sfz",
            "SSO Celli KS",
        )),
        None,
        -15.0,
        0.38,
        strings_bus_id,
        Vec::new(),
        sso_vcl_notes,
        vec![string_dyn.clone()],
    ));
    project.tracks.push(make_instrument_track(
        "VST3 SSO Basses KS",
        "#1e40af",
        SoundSource::ExternalVst3(sfizz_cfg(
            "sso/Sonatina Symphonic Orchestra/Strings - Performance/Basses KS.sfz",
            "SSO Basses KS",
        )),
        None,
        -15.0,
        0.48,
        strings_bus_id,
        Vec::new(),
        sso_bas_notes,
        vec![string_dyn.clone()],
    ));
    project.tracks.push(make_instrument_track(
        "VST3 SSO All Strings KS",
        "#93c5fd",
        SoundSource::ExternalVst3(sfizz_cfg(
            "sso/Sonatina Symphonic Orchestra/Strings - Performance/All Strings KS.sfz",
            "SSO All Strings KS",
        )),
        None,
        -16.5,
        0.0,
        strings_bus_id,
        Vec::new(),
        sso_all_notes,
        vec![string_dyn],
    ));

    println!("Mega project assembled: {} tracks", project.tracks.len());
    assert!(
        project.tracks.len() >= 50,
        "expected >=50 tracks, got {}",
        project.tracks.len()
    );

    // Assert ALL 13 NativeSynthPreset variants are used
    let used_native: HashSet<NativeSynthPreset> = project
        .tracks
        .iter()
        .filter_map(|t| match &t.source {
            SoundSource::NativeSynth(c) => Some(c.preset),
            _ => None,
        })
        .collect();
    assert_eq!(
        used_native.len(),
        13,
        "expected all 13 NativeSynthPresets used, got {:?}",
        used_native
    );

    // 5. Commit through ProjectStore -> Sync Worker #1 -> capture real state chunks & latencies
    let mut store = ProjectStore::new(project);
    let initial_configs = collect_configs(store.current_state().as_ref());
    println!(
        "Loading {} VST3 instances into Worker #1...",
        initial_configs.len()
    );
    let _ctx1 =
        load_configs_into_worker(&worker1, &initial_configs, &blobs, tmp_blobs.path(), false);

    let mut chunk_cmds = Vec::with_capacity(initial_configs.len());
    for (slot_idx, cfg) in initial_configs.iter().enumerate() {
        let blob_path = tmp_blobs.path().join(format!("slot_{slot_idx}.bin"));
        let info = worker1
            .get_state_chunk_to_file(slot_idx as u32, &blob_path)
            .unwrap_or_else(|e| panic!("get_state_chunk_to_file slot {slot_idx}: {e}"));
        let hash = blobs
            .put_file(&blob_path)
            .unwrap_or_else(|e| panic!("put_file slot {slot_idx}: {e}"));
        chunk_cmds.push(Command::UpdateVst3StateBlob {
            instance_id: cfg.instance_id,
            state_blob: hash,
            reported_latency_samples: info.latency_samples,
        });
    }
    store
        .apply_command(Command::Batch {
            commands: chunk_cmds,
        })
        .expect("commit captured VST3 blobs via CQRS");

    // 6. Save project directory -> verify blobs/<sha256>.bin + clean JSONs
    let output = tempfile::tempdir().expect("test output");
    let bundle_dir = output.path().join("vst3_mega");
    save_project_dir(store.current_state().as_ref(), &blobs, &bundle_dir)
        .expect("save 59-track mega bundle");

    let blob_files: Vec<_> = fs::read_dir(bundle_dir.join(BLOBS_DIR))
        .expect("read blobs dir")
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("bin"))
        .collect();
    assert!(
        !blob_files.is_empty() && blob_files.len() <= initial_configs.len(),
        "blobs/*.bin count ({}) should be non-empty and deduplicated (<= {})",
        blob_files.len(),
        initial_configs.len()
    );
    for entry in fs::read_dir(bundle_dir.join(TRACKS_DIR)).expect("read tracks dir") {
        let json_txt = fs::read_to_string(entry.unwrap().path()).expect("read track json");
        assert!(
            !json_txt.contains("state_chunk_base64"),
            "track JSON must not inline raw base64 chunks"
        );
    }

    // 7. Terminate Worker #1 completely -> Cold Reload into Worker #2!
    worker1.shutdown();
    println!("Worker #1 shut down cleanly; cold-reloading project bundle from disk...");

    let (reloaded, reloaded_blobs) = load_project_dir(&bundle_dir).expect("cold-reload bundle");
    assert_eq!(reloaded.tracks.len(), 59);
    let mut reloaded_configs = collect_configs(&reloaded);
    for cfg in &mut reloaded_configs {
        assert!(cfg.plugin_path.is_empty());
        let local = initial_configs
            .iter()
            .find(|c| c.installation_id == cfg.installation_id)
            .unwrap();
        cfg.plugin_path.clone_from(&local.plugin_path);
    }
    assert_eq!(reloaded_configs.len(), initial_configs.len());
    for cfg in &reloaded_configs {
        let hash = cfg
            .state_blob
            .as_deref()
            .unwrap_or_else(|| panic!("reloaded VST3 '{}' missing state_blob", cfg.plugin_name));
        assert!(
            bundle_dir
                .join(BLOBS_DIR)
                .join(format!("{hash}.bin"))
                .is_file(),
            "missing blob file for '{}': {hash}.bin",
            cfg.plugin_name
        );
    }

    let worker2 = Vst3WorkerProcess::spawn(48_000).expect("spawn fresh worker2");
    let ctx2 = load_configs_into_worker(
        &worker2,
        &reloaded_configs,
        &reloaded_blobs,
        tmp_blobs.path(),
        true,
    );

    let plan = compile_with_vst3(&reloaded, 1, &profiles, Some(&ctx2))
        .expect("compile cold-reloaded 59-track plan");
    println!(
        "Cold-reloaded CompiledPlan: {} tracks, {} total_samples, global PDC = {} samples",
        plan.track_metas.len(),
        plan.total_samples,
        plan.pdc_report.total_latency_samples
    );
    assert!(
        plan.pdc_report.total_latency_samples >= 682,
        "expected global PDC >= 682 samples from Master ZL Limiter, got {}",
        plan.pdc_report.total_latency_samples
    );

    // 8. Export full 66-bar (264-beat) WAV through OfflineBounceEngine & inspect telemetry
    let export_wav = output.path().join("vst3_mega.wav");
    if let Some(parent) = export_wav.parent() {
        fs::create_dir_all(parent).expect("create exports dir");
    }
    let bridge = Arc::new(Vst3AudioBridge::with_worker(Arc::new(worker2)));
    let bounce = OfflineBounceEngine::render_and_analyze_with_vst3(
        &plan,
        None,
        Some(&export_wav),
        Some(bridge),
    )
    .expect("offline bounce 59-track mega project");

    let tel = &bounce.telemetry;
    println!(
        "Exported WAV ({:?}): {:.2}s rendered in {} ms | LUFS-I={:.2}, TruePeak={:.2} dBTP",
        bounce.wav_path,
        tel.duration_sec,
        bounce.render_ms,
        tel.integrated_lufs,
        tel.true_peak_dbtp
    );
    assert!(export_wav.is_file(), "exported WAV missing");
    let wav_bytes = fs::metadata(&export_wav).expect("wav metadata").len();
    assert!(
        wav_bytes > 10_000_000,
        "WAV unexpectedly small ({wav_bytes} bytes)"
    );
    assert!(
        tel.duration_sec > 140.0,
        "expected >140s duration for 66 bars, got {:.2}s",
        tel.duration_sec
    );
    assert!(
        tel.integrated_lufs.is_finite()
            && tel.integrated_lufs > -32.0
            && tel.integrated_lufs < -1.0,
        "unhealthy Master LUFS-I: {:.2}",
        tel.integrated_lufs
    );
    assert!(
        tel.true_peak_dbtp.is_finite() && tel.true_peak_dbtp > -20.0 && tel.true_peak_dbtp <= 0.5,
        "unhealthy Master True Peak: {:.2} dBTP",
        tel.true_peak_dbtp
    );

    // Verify EVERY single Instrument track produced non-silent audio!
    let mut silent_instruments = Vec::new();
    for tm in &tel.track_metrics {
        let is_instrument = reloaded
            .tracks
            .iter()
            .find(|t| t.id == tm.track_id)
            .is_some_and(|t| t.kind == TrackKind::Instrument);
        println!(
            "  Track {:<34} | peak={:6.2} dBFS | rms={:6.2} dBFS",
            tm.track_name, tm.peak_dbfs, tm.rms_dbfs
        );
        if is_instrument && (!tm.peak_dbfs.is_finite() || tm.peak_dbfs <= -70.0) {
            silent_instruments.push(format!("{} ({:.2} dBFS)", tm.track_name, tm.peak_dbfs));
        }
    }
    assert!(
        silent_instruments.is_empty(),
        "one or more instrument tracks were silent or invalid: {:?}",
        silent_instruments
    );
}
