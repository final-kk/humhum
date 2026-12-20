use humhum_audio::{OfflineBounceEngine, Vst3AudioBridge};
use humhum_compiler::{Vst3CompileContext, compile_with_vst3};
use humhum_schema::{
    Articulation, BeatRange, Clip, ClipContent, ClipId, DspKind, DspNodeId, DspSlot,
    NativeSynthConfig, NativeSynthPreset, NoteId, PluginInstanceId, ProjectState, SemanticNote,
    SoundSource, SymbolicClip, Track, TrackId, TrackKind, Vst3PluginConfig,
};
use humhum_state::{BLOBS_DIR, BlobStore, TRACKS_DIR, load_project_dir, save_project_dir};
use humhum_worker_ipc::{
    FLAG_OFFLINE, ShmMidiEvent, Vst3PluginDescriptor, Vst3WorkerProcess,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

fn vault_vst3_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("target/test-assets")
        .join("vst3")
}

fn find_plugin<'a>(
    plugins: &'a [Vst3PluginDescriptor],
    name_substr: &str,
) -> Option<&'a Vst3PluginDescriptor> {
    plugins
        .iter()
        .find(|p| p.name.to_lowercase().contains(&name_substr.to_lowercase()))
}

fn rms_db(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -120.0;
    }
    let sum_sq: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    let rms = (sum_sq / samples.len() as f64).sqrt() as f32;
    if rms <= 1e-6 {
        -120.0
    } else {
        20.0 * rms.log10()
    }
}

fn debug_instrument_plugin(proc: &Vst3WorkerProcess, desc: &Vst3PluginDescriptor, chunk_override: Option<&[u8]>) {
    println!("=== Debugging Instrument: {} ({}) ===", desc.name, desc.path);
    assert!(desc.is_instrument, "{} should report is_instrument=true", desc.name);
    let info = proc
        .load_plugin(0, desc.path.clone(), Some(desc.plugin_uid.clone()), true)
        .expect("load instrument plugin");
    println!(
        "  Loaded slot 0: latency={} samples, in={}, out={}, accepts_midi={}, load_ms={}",
        info.latency_samples, info.num_inputs, info.num_outputs, info.accepts_midi, info.worker_load_ms
    );
    if desc.name == "Surge XT" {
        let catalog = proc.list_parameters(0).expect("enumerate Surge XT parameters");
        println!("  Full parameter count: {}", catalog.len());
        let parameter = catalog.get(512).expect("Surge XT parameter past the first page");
        assert_eq!(parameter.index, 512);
        assert!(parameter.param_id.is_some());
        assert_eq!(proc.get_parameter(0, parameter.index).unwrap().param_id, parameter.param_id);
    }

    let tmp_state = tempfile::tempdir().expect("temp state dir");
    if let Some(raw_bytes) = chunk_override {
        let override_path = tmp_state.path().join("override.bin");
        std::fs::write(&override_path, raw_bytes).expect("write override.bin");
        let restored = proc.set_state_file(0, &override_path).expect("set_state_file");
        println!("  Applied custom state blob (latency={})", restored.latency_samples);
    }

    // Trigger C4 + E4 + G4 chord and render 24 blocks (~0.25s @ 48kHz)
    let midi_on = [
        ShmMidiEvent { sample_offset: 0, status: 0x90, data1: 60, data2: 110, _pad: 0 },
        ShmMidiEvent { sample_offset: 0, status: 0x90, data1: 64, data2: 105, _pad: 0 },
        ShmMidiEvent { sample_offset: 0, status: 0x90, data1: 67, data2: 100, _pad: 0 },
    ];
    let mut rendered_l = Vec::with_capacity(512 * 24);
    let mut rendered_r = Vec::with_capacity(512 * 24);
    let mut block_l = [0.0_f32; 512];
    let mut block_r = [0.0_f32; 512];

    for blk in 0..24 {
        let evs: &[ShmMidiEvent] = if blk == 0 { &midi_on } else { &[] };
        unsafe {
            proc.process_slot_rt(
                0,
                512,
                evs,
                &[],
                &[],
                &mut block_l,
                &mut block_r,
                FLAG_OFFLINE,
                120.0,
                (blk * 512) as i64,
                (blk * 512) as f64 / 24_000.0,
                10_000,
            )
            .expect("process instrument block");
        }
        for &s in &block_l {
            assert!(s.is_finite(), "{} produced non-finite left sample", desc.name);
        }
        for &s in &block_r {
            assert!(s.is_finite(), "{} produced non-finite right sample", desc.name);
        }
        rendered_l.extend_from_slice(&block_l);
        rendered_r.extend_from_slice(&block_r);
    }

    let db_l = rms_db(&rendered_l);
    let db_r = rms_db(&rendered_r);
    println!("  Output RMS: L={db_l:.2} dBFS, R={db_r:.2} dBFS");
    assert!(db_l > -60.0 || db_r > -60.0, "{} produced silence! L={db_l}, R={db_r}", desc.name);

    // State blob roundtrip
    let blob1_path = tmp_state.path().join("blob1.bin");
    let chunk1 = proc.get_state_chunk_to_file(0, &blob1_path).expect("get_state_chunk_to_file");
    println!("  State blob size: {} bytes", chunk1.byte_len);
    assert!(chunk1.byte_len > 0);
    assert!(std::fs::metadata(&blob1_path).expect("blob1 stat").len() > 0);

    proc.unload_plugin(0).expect("unload");
    proc.load_plugin(1, desc.path.clone(), Some(desc.plugin_uid.clone()), true)
        .expect("reload in slot 1");
    proc.set_state_file(1, &blob1_path)
        .expect("restore state blob in slot 1");
    let blob2_path = tmp_state.path().join("blob2.bin");
    let chunk2 = proc.get_state_chunk_to_file(1, &blob2_path).expect("get_state_chunk_to_file slot 1");
    assert!(chunk2.byte_len > 0);
    proc.unload_plugin(1).expect("unload slot 1");
}

#[test]
fn explicit_component_selector_is_strict() {
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn Worker");
    let plugins = proc
        .scan_plugins(vec![dir.join("Dexed.vst3").display().to_string()])
        .expect("scan Dexed");
    let dexed = find_plugin(&plugins, "Dexed").expect("Dexed.vst3 missing from vault");
    let class_id = dexed.class_id.clone().expect("factory CID");
    assert_eq!(class_id.len(), 32);

    let loaded = proc
        .load_plugin_with_class_id(0, dexed.path.clone(), None, Some(class_id.clone()), true)
        .expect("load exact CID");
    assert_eq!(loaded.class_id, class_id);
    let tmp_state = tempfile::tempdir().expect("temp state dir");
    let before_path = tmp_state.path().join("before.bin");
    let before = proc.get_state_chunk_to_file(0, &before_path).expect("capture loaded state");
    let err = proc
        .load_plugin_with_class_id(0, dexed.path.clone(), None, Some("0".repeat(32)), true)
        .expect_err("reject unknown CID");
    assert!(err.to_string().contains("does not match any component"));
    let err = proc
        .load_plugin_with_class_id(
            0,
            dexed.path.clone(),
            Some("wrong-legacy-id".into()),
            Some(class_id),
            true,
        )
        .expect_err("reject conflicting selectors");
    assert!(err.to_string().contains("does not match any component"));
    let after_path = tmp_state.path().join("after.bin");
    assert_eq!(
        proc.get_state_chunk_to_file(0, &after_path).expect("preserve installed slot"),
        before
    );
    assert_eq!(
        std::fs::read(&after_path).unwrap(),
        std::fs::read(&before_path).unwrap()
    );
}

#[test]
fn worker_applies_automation_points_inside_one_block_by_native_id() {
    use humhum_worker_ipc::{IpcRtError, ShmParamEvent, Vst3Block};
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn Worker");
    let plugins = proc.scan_plugins(vec![dir.to_string_lossy().into_owned()]).unwrap();
    let effect = find_plugin(&plugins, "Surge XT Effects").expect("Surge XT Effects fixture");
    proc.load_plugin(0, effect.path.clone(), Some(effect.plugin_uid.clone()), true).unwrap();
    let parameter = proc.list_parameters(0).unwrap().into_iter()
        .find(|param| param.is_automatable && param.step_count == 0 && param.param_id.is_some())
        .expect("automatable continuous parameter");
    let id = parameter.param_id.unwrap();
    let mut left = [0.0; 128];
    let mut right = [0.0; 128];
    let input = [0.25; 128];
    let mut render = |offset| {
        let parameters = [
            ShmParamEvent { param_id: id, sample_offset: 13, value: 0.25 },
            ShmParamEvent { param_id: id, sample_offset: offset, value: 0.75 },
        ];
        let block = Vst3Block { auxiliary_inputs: &[], output_mask: 0, frames: 128, midi: &[], parameters: &parameters, left: &input, right: &input,
            flags: FLAG_OFFLINE, bpm: 120.0, playhead_sample: 0, playhead_beat: 0.0 };
        unsafe { proc.process_audio_block(0, block, &mut left, &mut right, 10_000) }
    };
    render(71).unwrap();
    let live = proc.find_parameter(0, id).unwrap().unwrap();
    assert_eq!(live.param_id, Some(id));
    assert!((live.value - 0.75).abs() < 0.001);
    assert_eq!(render(13), Err(IpcRtError::SlotFaulted));
}

#[test]
fn native_vst3_preset_restores_parameter_state_in_a_cold_instance() {
    let tmp_preset = tempfile::tempdir().unwrap();
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn Worker");
    let plugins = proc.scan_plugins(vec![dir.to_string_lossy().into_owned()]).unwrap();
    let effect = find_plugin(&plugins, "Surge XT Effects").expect("Surge XT Effects fixture");
    proc.load_plugin(0, effect.path.clone(), Some(effect.plugin_uid.clone()), true).unwrap();
    let parameter = proc.list_parameters(0).unwrap().into_iter().find(|parameter| parameter.name == "Output Mix").unwrap();
    let id = parameter.param_id.unwrap();
    proc.set_parameter(0, parameter.index, 0.27).unwrap();
    let input = [0.0; 32];
    let mut left = [0.0; 32];
    let mut right = [0.0; 32];
    unsafe { proc.process_slot_rt(0, 32, &[], &input, &input, &mut left, &mut right, FLAG_OFFLINE, 120.0, 0, 0.0, 10_000) }.unwrap();
    let preset_path = tmp_preset.path().join("preset.bin");
    proc.get_vst3_preset_to_file(0, &preset_path).unwrap();
    assert!(std::fs::read(&preset_path).unwrap().starts_with(b"VST3"));
    proc.unload_plugin(0).unwrap();
    proc.load_plugin(0, effect.path.clone(), Some(effect.plugin_uid.clone()), true).unwrap();
    proc.set_vst3_preset_file(0, &preset_path).unwrap();
    let actual = proc.find_parameter(0, id).unwrap().unwrap().value;
    assert!((actual - 0.27).abs() < 0.005, "restored value {actual}");
}

#[test]
fn debug_plugin_01_dexed_synth() {
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn worker");
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let dexed = find_plugin(&plugins, "Dexed").expect("Dexed.vst3 missing from vault");
    debug_instrument_plugin(&proc, dexed, None);
    proc.shutdown();
}

#[test]
fn debug_plugin_04_sfizz_inspect_state_chunk() {
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn worker");
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let sfizz = find_plugin(&plugins, "sfizz").expect("sfizz.vst3 missing from vault");
    println!("=== Debugging sfizz: {} ({}) ===", sfizz.name, sfizz.path);
    let info = proc
        .load_plugin(0, sfizz.path.clone(), Some(sfizz.plugin_uid.clone()), true)
        .expect("load sfizz");
    let sfizz_params = proc.list_parameters(0).expect("list sfizz parameters");
    println!(
        "  Loaded slot 0: latency={}, in={}, out={}, accepts_midi={}, params={}",
        info.latency_samples, info.num_inputs, info.num_outputs, info.accepts_midi, sfizz_params.len()
    );
    for p in sfizz_params.iter().take(15) {
        println!(
            "    param[{}] '{}' = {:.3} ({}) [{}]",
            p.index, p.name, p.value, p.text, p.label
        );
    }
    let tmp_state = tempfile::tempdir().expect("temp state dir");
    let raw_path = tmp_state.path().join("sfizz_default.bin");
    let _chunk = proc.get_state_chunk_to_file(0, &raw_path).expect("get sfizz state chunk");
    let raw = std::fs::read(&raw_path).expect("read sfizz state bin");
    println!("  Raw state chunk len={} bytes", raw.len());
    println!("  Raw state UTF8 lossy:\n{}", String::from_utf8_lossy(&raw));
    println!(
        "  Raw hex prefix: {:02x?}",
        &raw[..raw.len().min(64)]
    );

    // Decode JUCE MemoryBlock::toBase64Encoding payload inside <IComponent>...</IComponent>
    let xml = String::from_utf8_lossy(&raw);
    if let (Some(s), Some(e)) = (xml.find("<IComponent>"), xml.find("</IComponent>")) {
        let juce_b64 = &xml[s + "<IComponent>".len()..e];
        let icomp = decode_juce_base64(juce_b64);
        println!("  Decoded IComponent len={} bytes: {:02x?}", icomp.len(), icomp);
    }

    proc.unload_plugin(0).expect("unload sfizz");
    proc.shutdown();
}

fn decode_juce_base64(s: &str) -> Vec<u8> {
    let dot = s.find('.').expect("JUCE base64 length separator '.'");
    let expected_len: usize = s[..dot].parse().expect("JUCE base64 length");
    let chars = &s.as_bytes()[dot + 1..];
    const ALPHABET: &[u8] = b".ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+";
    let mut table = [255u8; 256];
    for (i, &c) in ALPHABET.iter().enumerate() {
        table[c as usize] = i as u8;
    }
    let mut out = Vec::with_capacity(expected_len);
    for chunk in chars.chunks(4) {
        let mut v = [0u32; 4];
        for (i, &b) in chunk.iter().enumerate() {
            v[i] = u32::from(table[b as usize]);
        }
        let packed = v[0] | (v[1] << 6) | (v[2] << 12) | (v[3] << 18);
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
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let packed = b0 | (b1 << 8) | (b2 << 16);
        out.push(ALPHABET[(packed & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 6) & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 12) & 0x3F) as usize] as char);
        out.push(ALPHABET[((packed >> 18) & 0x3F) as usize] as char);
    }
    out
}

fn build_sfizz_chunk_for_sfz(default_raw: &[u8], sfz_path: &std::path::Path) -> Vec<u8> {
    let xml = String::from_utf8_lossy(&default_raw[8..]);
    let s = xml.find("<IComponent>").expect("<IComponent>");
    let e = xml.find("</IComponent>").expect("</IComponent>");
    let icomp = decode_juce_base64(&xml[s + "<IComponent>".len()..e]);
    assert!(icomp.len() >= 13 && icomp[0..8] == [5, 0, 0, 0, 0, 0, 0, 0]);
    // Replace empty str8 [1, 0, 0, 0, 0] at offset 8..13 with new sfz path (forward slashes + null).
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

#[test]
fn debug_plugin_06_sfizz_all_instruments() {
    let dir = vault_vst3_dir();
    let sfz_root = dir.parent().unwrap().join("sfz");
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn worker");
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let sfizz = find_plugin(&plugins, "sfizz").expect("sfizz.vst3 missing");

    let tmp_state = tempfile::tempdir().expect("temp state dir");
    let default_path = tmp_state.path().join("sfizz_default.bin");
    // Get clean default template blob
    proc.load_plugin(0, sfizz.path.clone(), Some(sfizz.plugin_uid.clone()), true)
        .expect("load sfizz template");
    proc.get_state_chunk_to_file(0, &default_path).expect("default chunk");
    let default_chunk = std::fs::read(&default_path).expect("read default sfizz bin");
    proc.unload_plugin(0).expect("unload template");

    let cases: &[(&str, &str, &[u8])] = &[
        ("Drums (Salamander ALL)", "drums/ALL.sfz", &[35, 38, 42]),
        ("Bass (Double Bass Pizz)", "bass/d_smolken_rubner_bass_pizz.sfz", &[38, 45, 50]),
        ("Bass (Double Bass Arco)", "bass/d_smolken_rubner_bass_arco.sfz", &[38, 45, 50]),
        ("Guitar (Ovation Acoustic)", "guitar_acoustic/OvationGuitar-master/Ovation Guitar (mw1 for 12-string).sfz", &[52, 55, 59]),
        ("Guitar (Damiens Funky)", "guitar_funk/DamiensFunkyGuitar-master/Damiens funky guitar.sfz", &[57, 60, 64]),
        ("Piano (Salamander Grand)", "piano/Salamander Grand Piano V3.sfz", &[60, 64, 67]),
        ("EP (jRhodes3c)", "rhodes/jlearman.jRhodes3c-master/jRhodes3c-looped-flac-sfz/_jRhodes-stereo-looped.sfz", &[60, 64, 67]),
        ("Woodwind (Ixox Flute)", "flute/Ixox.Flute-master/Ixox Flute.sfz", &[69, 72, 76]),
        ("Strings (String Cyborgs Blackheart)", "strings_synth/karoryfer.string-cyborgs-master/Programs/Blackheart.sfz", &[60, 64, 67]),
        ("Strings (SSO 1st Violins KS)", "sso/Sonatina Symphonic Orchestra/Strings - Performance/1st Violins KS.sfz", &[37, 67, 74]),
        ("Strings (SSO 2nd Violins KS)", "sso/Sonatina Symphonic Orchestra/Strings - Performance/2nd Violins KS.sfz", &[40, 62, 69]),
        ("Strings (SSO Violas KS)", "sso/Sonatina Symphonic Orchestra/Strings - Performance/Violas KS.sfz", &[36, 57, 60]),
        ("Strings (SSO Celli KS)", "sso/Sonatina Symphonic Orchestra/Strings - Performance/Celli KS.sfz", &[85, 50, 57]),
        ("Strings (SSO Basses KS)", "sso/Sonatina Symphonic Orchestra/Strings - Performance/Basses KS.sfz", &[84, 38, 45]),
        ("Strings (SSO All Strings KS)", "sso/Sonatina Symphonic Orchestra/Strings - Performance/All Strings KS.sfz", &[24, 50, 62]),
    ];

    for (label, rel_path, pitches) in cases {
        let sfz_path = sfz_root.join(rel_path);
        assert!(sfz_path.is_file(), "missing SFZ file: {}", sfz_path.display());
        let chunk_bytes = build_sfizz_chunk_for_sfz(&default_chunk, &sfz_path);
        let chunk_path = tmp_state.path().join("sfizz_case.bin");
        std::fs::write(&chunk_path, &chunk_bytes).expect("write sfizz_case.bin");
        println!("=== Debugging sfizz [{label}] ===");
        proc.load_plugin(0, sfizz.path.clone(), Some(sfizz.plugin_uid.clone()), true)
            .expect("load sfizz");
        proc.set_state_file(0, &chunk_path)
            .expect("set sfizz sfz path chunk");

        let mut midi_on = Vec::new();
        for &p in *pitches {
            midi_on.push(ShmMidiEvent {
                sample_offset: 0,
                status: 0x90,
                data1: p,
                data2: 112,
                _pad: 0,
            });
        }
        // Also send CC11=115 & CC1=85
        midi_on.insert(0, ShmMidiEvent { sample_offset: 0, status: 0xB0, data1: 11, data2: 115, _pad: 0 });
        midi_on.insert(1, ShmMidiEvent { sample_offset: 0, status: 0xB0, data1: 1, data2: 85, _pad: 0 });

        let mut rendered_l = Vec::new();
        let mut rendered_r = Vec::new();
        let mut blk_l = [0.0_f32; 512];
        let mut blk_r = [0.0_f32; 512];
        for blk in 0..32 {
            let evs: &[ShmMidiEvent] = if blk == 0 { &midi_on } else { &[] };
            unsafe {
                proc.process_slot_rt(
                    0,
                    512,
                    evs,
                    &[],
                    &[],
                    &mut blk_l,
                    &mut blk_r,
                    FLAG_OFFLINE,
                    120.0,
                    (blk * 512) as i64,
                    (blk * 512) as f64 / 24_000.0,
                    15_000,
                )
                .expect("process sfizz block");
            }
            rendered_l.extend_from_slice(&blk_l);
            rendered_r.extend_from_slice(&blk_r);
        }
        let db_l = rms_db(&rendered_l);
        let db_r = rms_db(&rendered_r);
        println!("  [{label}] RMS L={db_l:.2} dBFS, R={db_r:.2} dBFS");
        assert!(db_l > -60.0 || db_r > -60.0, "{label} produced silence!");

        // Verify GetStateChunk preserves the loaded SFZ path
        let saved_path = tmp_state.path().join("sfizz_saved.bin");
        proc.get_state_chunk_to_file(0, &saved_path).expect("get chunk");
        let saved_raw = std::fs::read(&saved_path).unwrap();
        let saved_xml = String::from_utf8_lossy(&saved_raw[8..]);
        let s = saved_xml.find("<IComponent>").unwrap();
        let e = saved_xml.find("</IComponent>").unwrap();
        let icomp2 = decode_juce_base64(&saved_xml[s + 12..e]);
        let icomp2_str = String::from_utf8_lossy(&icomp2);
        assert!(
            icomp2_str.contains(".sfz"),
            "{label} saved state chunk lost .sfz reference: {icomp2_str}"
        );
        proc.unload_plugin(0).expect("unload sfizz");
    }

    proc.shutdown();
}

#[test]
fn vst3_pdc_non_zero_latency_parallel_alignment() {
    let dir = vault_vst3_dir();
    let proc = Arc::new(Vst3WorkerProcess::spawn(48_000).expect("spawn worker"));
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let zl_lim = find_plugin(&plugins, "ZL Limiter").expect("ZL Limiter missing");
    let lim_info = proc
        .load_plugin(0, zl_lim.path.clone(), Some(zl_lim.plugin_uid.clone()), true)
        .expect("load ZL Limiter");
    assert!(
        lim_info.latency_samples > 0,
        "expected ZL Limiter to report non-zero latency, got {}",
        lim_info.latency_samples
    );
    println!(
        "  ZL Limiter live reported latency = {} samples",
        lim_info.latency_samples
    );

    let lim_inst_id = PluginInstanceId::new();
    let mut state = ProjectState::new("VST3 PDC Alignment");
    state.master.dsp_chain.clear();

    let t_vst = TrackId::new();
    let t_dry = TrackId::new();
    let make_click_clip = |name: &str| Clip {
        id: ClipId::new(),
        name: name.into(),
        start_beat: 0.0,
        duration_beats: 4.0,
        muted: false,
        content: ClipContent::Symbolic(SymbolicClip {
            drummer: None,
            midi_events: Vec::new(),
            vocal: None,
            notes: vec![SemanticNote {
                channel: 1,
                id: NoteId::new(),
                pitch: 36,
                start_beat: 0.25,
                duration_beats: 0.25,
                velocity: 0.9,
                articulation: Articulation::Normal,
                humanize_offset_ms: 0.0,
                performance: None,
            }],
            expression_lanes: Vec::new(),
        }),
    };

    state.tracks.push(Track {
        id: t_vst,
        input: None,
        name: "Wet (ZL Limiter)".into(),
        color: "#10b981".into(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
            NativeSynthPreset::DrumKit,
        )),
        profile_id: None,
        mixer: Default::default(),
        sends: Vec::new(),
        dsp_chain: vec![DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ExternalVst3(Vst3PluginConfig {
                instance_id: lim_inst_id,
                plugin_id: zl_lim.plugin_id.clone(),
                class_id: zl_lim.class_id.clone(),
                installation_id: zl_lim.plugin_id.clone(),plugin_path:String::new(),
                plugin_name: zl_lim.name.clone(),
                vendor: zl_lim.vendor.clone(),
                is_instrument: false,
                reported_latency_samples: lim_info.latency_samples,
                state_blob: None,
                instrument_selection: None,
            }),
        }],
        clips: vec![make_click_clip("WetClick")],
    });

    state.tracks.push(Track {
        id: t_dry,
        input: None,
        name: "Dry Parallel".into(),
        color: "#3b82f6".into(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
            NativeSynthPreset::DrumKit,
        )),
        profile_id: None,
        mixer: Default::default(),
        sends: Vec::new(),
        dsp_chain: Vec::new(),
        clips: vec![make_click_clip("DryClick")],
    });

    let mut ctx = Vst3CompileContext::default();
    ctx.slots.insert(lim_inst_id, (0, lim_info.latency_samples));
    let plan = compile_with_vst3(&state, 1, &HashMap::new(), Some(&ctx)).unwrap();
    assert_eq!(
        plan.pdc_report.total_latency_samples,
        lim_info.latency_samples as usize
    );
    assert_eq!(plan.pdc_report.inserted_delay_nodes.len(), 1);
    assert_eq!(
        plan.pdc_report.inserted_delay_nodes[0].delay_samples,
        lim_info.latency_samples as usize
    );

    // Bounce both solo'd wet and solo'd dry independently and compare onset sample indices!
    let bridge = Arc::new(Vst3AudioBridge::with_worker(Arc::clone(&proc)));
    let range = Some(BeatRange {
        start_beat: 0.0,
        end_beat: 2.0,
    });

    let wet_wav = std::env::temp_dir().join(format!("humhum_pdc_wet_{}.wav", TrackId::new()));
    let dry_wav = std::env::temp_dir().join(format!("humhum_pdc_dry_{}.wav", TrackId::new()));

    let mut state_wet = state.clone();
    state_wet.tracks[1].mixer.mute = true;
    let plan_wet = compile_with_vst3(&state_wet, 1, &HashMap::new(), Some(&ctx)).unwrap();
    OfflineBounceEngine::render_and_analyze_with_vst3(
        &plan_wet,
        range,
        Some(&wet_wav),
        Some(Arc::clone(&bridge)),
    )
    .expect("bounce wet");

    proc.reset_plugin(0).unwrap();
    let mut state_dry = state.clone();
    state_dry.tracks[0].mixer.mute = true;
    // Keep track 0 active in DAG (mute only mutes fader/source, DSP still reports latency)
    let plan_dry = compile_with_vst3(&state_dry, 1, &HashMap::new(), Some(&ctx)).unwrap();
    OfflineBounceEngine::render_and_analyze_with_vst3(
        &plan_dry,
        range,
        Some(&dry_wav),
        Some(Arc::clone(&bridge)),
    )
    .expect("bounce dry");

    let first_onset = |path: &PathBuf| -> usize {
        let reader = hound::WavReader::open(path).unwrap();
        let samples: Vec<f32> = reader
            .into_samples::<i32>()
            .map(|s| s.unwrap() as f32 / 8_388_607.0)
            .collect();
        samples
            .as_chunks::<2>()
            .0
            .iter()
            .position(|lr| lr[0].abs().max(lr[1].abs()) > 0.02)
            .expect("expected audible onset")
    };
    let wet_onset = first_onset(&wet_wav);
    let dry_onset = first_onset(&dry_wav);
    println!("  PDC alignment: wet_onset={wet_onset} samples, dry_onset={dry_onset} samples");
    assert!(
        wet_onset.abs_diff(dry_onset) <= 4,
        "PDC misalignment! wet={wet_onset}, dry={dry_onset}"
    );

    let _ = std::fs::remove_file(wet_wav);
    let _ = std::fs::remove_file(dry_wav);
    proc.shutdown();
}

#[test]
fn vst3_plugins_dir_state_chunk_persistence_and_cold_reload() {
    let dir = vault_vst3_dir();
    let sfz_path = dir.parent().unwrap().join("sfz/drums/ALL.sfz");

    // Worker 1: load Dexed + sfizz + ZL Equalizer 2, tweak & capture real state chunks
    let proc1 = Arc::new(Vst3WorkerProcess::spawn(48_000).expect("spawn worker 1"));
    let plugins = proc1
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let dexed_desc = find_plugin(&plugins, "Dexed").unwrap().clone();
    let sfizz_desc = find_plugin(&plugins, "sfizz").unwrap().clone();
    let zleq_desc = find_plugin(&plugins, "ZL Equalizer").unwrap().clone();

    let tmp_state = tempfile::tempdir().expect("temp state dir");
    let blobs = BlobStore::new();

    proc1
        .load_plugin(0, dexed_desc.path.clone(), Some(dexed_desc.plugin_uid.clone()), true)
        .unwrap();
    let dexed_bin = tmp_state.path().join("dexed.bin");
    let dexed_chunk = proc1.get_state_chunk_to_file(0, &dexed_bin).unwrap();
    let dexed_blob = blobs.put_file(&dexed_bin).unwrap();

    proc1
        .load_plugin(1, sfizz_desc.path.clone(), Some(sfizz_desc.plugin_uid.clone()), true)
        .unwrap();
    let sfizz_default_bin = tmp_state.path().join("sfizz_default.bin");
    proc1.get_state_chunk_to_file(1, &sfizz_default_bin).unwrap();
    let sfizz_default = std::fs::read(&sfizz_default_bin).unwrap();
    let sfizz_custom_bin = tmp_state.path().join("sfizz_custom.bin");
    std::fs::write(&sfizz_custom_bin, build_sfizz_chunk_for_sfz(&sfizz_default, &sfz_path)).unwrap();
    let sfizz_chunk = proc1
        .set_state_file(1, &sfizz_custom_bin)
        .unwrap();
    let sfizz_blob = blobs.put_file(&sfizz_custom_bin).unwrap();

    proc1
        .load_plugin(2, zleq_desc.path.clone(), Some(zleq_desc.plugin_uid.clone()), true)
        .unwrap();
    let zleq_bin = tmp_state.path().join("zleq.bin");
    let zleq_chunk = proc1.get_state_chunk_to_file(2, &zleq_bin).unwrap();
    let zleq_blob = blobs.put_file(&zleq_bin).unwrap();

    let dexed_id = PluginInstanceId::new();
    let sfizz_id = PluginInstanceId::new();
    let zleq_id = PluginInstanceId::new();
    let t1 = TrackId::new();
    let t2 = TrackId::new();

    let mut project = ProjectState::new("VST3 Cold Reload Test");
    project.tracks.push(Track {
        id: t1,
        input: None,
        name: "Dexed Keys".into(),
        color: "#10b981".into(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::ExternalVst3(Vst3PluginConfig {
            instance_id: dexed_id,
            plugin_id: dexed_desc.plugin_id.clone(),
            class_id: dexed_desc.class_id.clone(),
            installation_id: dexed_desc.plugin_id.clone(),plugin_path:String::new(),
            plugin_name: dexed_desc.name.clone(),
            vendor: dexed_desc.vendor.clone(),
            is_instrument: true,
            reported_latency_samples: dexed_chunk.latency_samples,
            state_blob: Some(dexed_blob.clone()),
            instrument_selection: None,
        }),
        profile_id: None,
        mixer: Default::default(),
        sends: Vec::new(),
        dsp_chain: vec![DspSlot {
            id: DspNodeId::new(),
            enabled: true,
            kind: DspKind::ExternalVst3(Vst3PluginConfig {
                instance_id: zleq_id,
                plugin_id: zleq_desc.plugin_id.clone(),
                class_id: zleq_desc.class_id.clone(),
                installation_id: zleq_desc.plugin_id.clone(),plugin_path:String::new(),
                plugin_name: zleq_desc.name.clone(),
                vendor: zleq_desc.vendor.clone(),
                is_instrument: false,
                reported_latency_samples: zleq_chunk.latency_samples,
                state_blob: Some(zleq_blob.clone()),
                instrument_selection: None,
            }),
        }],
        clips: vec![Clip {
            id: ClipId::new(),
            name: "Chords".into(),
            start_beat: 0.0,
            duration_beats: 4.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: vec![
                    SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 62,
                        start_beat: 0.0,
                        duration_beats: 2.0,
                        velocity: 0.85,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    },
                    SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 69,
                        start_beat: 0.0,
                        duration_beats: 2.0,
                        velocity: 0.85,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    },
                ],
                expression_lanes: Vec::new(),
            }),
        }],
    });
    project.tracks.push(Track {
        id: t2,
        input: None,
        name: "sfizz Drums".into(),
        color: "#f59e0b".into(),
        color_mode: None,
        kind: TrackKind::Instrument,
        source: SoundSource::ExternalVst3(Vst3PluginConfig {
            instance_id: sfizz_id,
            plugin_id: sfizz_desc.plugin_id.clone(),
            class_id: sfizz_desc.class_id.clone(),
            installation_id: sfizz_desc.plugin_id.clone(),plugin_path:String::new(),
            plugin_name: sfizz_desc.name.clone(),
            vendor: sfizz_desc.vendor.clone(),
            is_instrument: true,
            reported_latency_samples: sfizz_chunk.latency_samples,
            state_blob: Some(sfizz_blob.clone()),
            instrument_selection: None,
        }),
        profile_id: None,
        mixer: Default::default(),
        sends: Vec::new(),
        dsp_chain: Vec::new(),
        clips: vec![Clip {
            id: ClipId::new(),
            name: "Beat".into(),
            start_beat: 0.0,
            duration_beats: 4.0,
            muted: false,
            content: ClipContent::Symbolic(SymbolicClip {
                drummer: None,
                midi_events: Vec::new(),
                vocal: None,
                notes: vec![
                    SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 35,
                        start_beat: 0.0,
                        duration_beats: 0.5,
                        velocity: 0.9,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    },
                    SemanticNote {
                        channel: 1,
                        id: NoteId::new(),
                        pitch: 38,
                        start_beat: 1.0,
                        duration_beats: 0.5,
                        velocity: 0.9,
                        articulation: Articulation::Normal,
                        humanize_offset_ms: 0.0,
                        performance: None,
                    },
                ],
                expression_lanes: Vec::new(),
            }),
        }],
    });

    let bundle_dir =
        std::env::temp_dir().join(format!("humhum_vst3_bundle_{}", TrackId::new()));
    save_project_dir(&project, &blobs, &bundle_dir).unwrap();
    assert!(
        bundle_dir
            .join(BLOBS_DIR)
            .join(format!("{dexed_blob}.bin"))
            .is_file()
    );
    assert!(
        bundle_dir
            .join(BLOBS_DIR)
            .join(format!("{sfizz_blob}.bin"))
            .is_file()
    );
    assert!(
        bundle_dir
            .join(BLOBS_DIR)
            .join(format!("{zleq_blob}.bin"))
            .is_file()
    );
    let t1_json =
        std::fs::read_to_string(bundle_dir.join(TRACKS_DIR).join(format!("{t1}.json"))).unwrap();
    assert!(!t1_json.contains("state_chunk_base64"));

    proc1.shutdown();
    drop(proc1);

    // Cold reload into brand new Worker 2
    let (loaded, loaded_blobs) = load_project_dir(&bundle_dir).unwrap();
    assert_eq!(project, loaded);

    let proc2 = Arc::new(Vst3WorkerProcess::spawn(48_000).expect("spawn worker 2"));
    let mut ctx = Vst3CompileContext::default();
    let mut next_slot = 0usize;
    for track in &loaded.tracks {
        if let SoundSource::ExternalVst3(cfg) = &track.source {
            let info = proc2
                .load_plugin_with_class_id(
                    next_slot as u32,
                    plugins.iter().find(|p|p.plugin_id==cfg.installation_id).unwrap().path.clone(),
                    Some(cfg.plugin_id.clone()),
                    cfg.class_id.clone(),
                    true,
                )
                .unwrap();
            if let Some(blob_hash) = &cfg.state_blob {
                let blob_path = loaded_blobs
                    .resolve_file_path(blob_hash, tmp_state.path())
                    .unwrap();
                proc2.set_state_file(next_slot as u32, &blob_path).unwrap();
            }
            ctx.slots.insert(cfg.instance_id, (next_slot, info.latency_samples));
            next_slot += 1;
        }
        for slot in &track.dsp_chain {
            if let DspKind::ExternalVst3(cfg) = &slot.kind {
                let info = proc2
                    .load_plugin_with_class_id(
                        next_slot as u32,
                        plugins.iter().find(|p|p.plugin_id==cfg.installation_id).unwrap().path.clone(),
                        Some(cfg.plugin_id.clone()),
                        cfg.class_id.clone(),
                        true,
                    )
                    .unwrap();
                if let Some(blob_hash) = &cfg.state_blob {
                    let blob_path = loaded_blobs
                        .resolve_file_path(blob_hash, tmp_state.path())
                        .unwrap();
                    proc2.set_state_file(next_slot as u32, &blob_path).unwrap();
                }
                ctx.slots.insert(cfg.instance_id, (next_slot, info.latency_samples));
                next_slot += 1;
            }
        }
    }

    let plan = compile_with_vst3(&loaded, 1, &HashMap::new(), Some(&ctx)).unwrap();
    let bridge2 = Arc::new(Vst3AudioBridge::with_worker(proc2));
    let bounce = OfflineBounceEngine::render_and_analyze_with_vst3(
        &plan,
        Some(BeatRange {
            start_beat: 0.0,
            end_beat: 3.0,
        }),
        None,
        Some(bridge2),
    )
    .expect("cold reload bounce");
    println!(
        "  Cold-reload bounce: LUFS={:.2}, Peak={:.2} dBFS, tracks={}",
        bounce.telemetry.integrated_lufs,
        bounce.telemetry.peak_dbfs,
        bounce.telemetry.track_metrics.len()
    );
    assert!(bounce.telemetry.integrated_lufs > -45.0);
    assert!(bounce.telemetry.peak_dbfs > -40.0);
    for tm in &bounce.telemetry.track_metrics {
        println!(
            "    Track '{}' rms={:.2} dBFS, lufs={:.2}",
            tm.track_name, tm.rms_dbfs, tm.integrated_lufs
        );
        assert!(tm.rms_dbfs > -55.0, "track '{}' silent after cold reload", tm.track_name);
    }

    let _ = std::fs::remove_dir_all(bundle_dir);
}

#[test]
fn vst3_worker_crash_isolation_and_auto_recovery() {
    let dir = vault_vst3_dir();
    let proc1 = Arc::new(Vst3WorkerProcess::spawn(48_000).expect("spawn worker 1"));
    let plugins = proc1
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let dexed = find_plugin(&plugins, "Dexed").unwrap().clone();

    proc1
        .load_plugin(0, dexed.path.clone(), Some(dexed.plugin_uid.clone()), false)
        .unwrap();
    let tmp_state = tempfile::tempdir().unwrap();
    let saved_blob_path = tmp_state.path().join("crash_saved.bin");
    proc1.get_state_chunk_to_file(0, &saved_blob_path).unwrap();

    let bridge = Vst3AudioBridge::with_worker(Arc::clone(&proc1));
    let midi_on = [ShmMidiEvent {
        sample_offset: 0,
        status: 0x90,
        data1: 60,
        data2: 110,
        _pad: 0,
    }];
    let mut out_l = [0.0_f32; 512];
    let mut out_r = [0.0_f32; 512];

    bridge.process_slot(0, 512, &midi_on, &[], &[], &mut out_l, &mut out_r, false, true, false, 120.0, 0, 0.0).unwrap();
    assert!(rms_db(&out_l) > -50.0, "expected audio before crash");

    // Simulate catastrophic plugin/worker crash
    proc1.kill();
    assert!(!proc1.is_alive());

    // RT bridge must NOT hang or panic; outputs safe silence & increments fault_count
    out_l.fill(1.0);
    out_r.fill(1.0);
    assert!(bridge.process_slot(0, 512, &[], &[], &[], &mut out_l, &mut out_r, false, true, false, 120.0, 512, 0.5).is_err());
    assert_eq!(out_l, [0.0; 512]);
    assert_eq!(out_r, [0.0; 512]);
    assert!(bridge.fault_count() >= 1);

    // Respawn Worker 2, restore state chunk, swap cleanly, and resume audio
    let proc2 = Arc::new(Vst3WorkerProcess::spawn(48_000).expect("respawn worker 2"));
    proc2
        .load_plugin(0, dexed.path, Some(dexed.plugin_uid), false)
        .unwrap();
    proc2.set_state_file(0, &saved_blob_path).unwrap();
    bridge.swap_worker(Some(proc2));
    bridge.reset_fault_count();

    bridge.process_slot(0, 512, &midi_on, &[], &[], &mut out_l, &mut out_r, false, true, false, 120.0, 0, 0.0).unwrap();
    let recovered_db = rms_db(&out_l);
    println!("  Crash recovered audio RMS={recovered_db:.2} dBFS");
    assert!(recovered_db > -50.0, "expected recovered audio after worker respawn");
}

#[test]
fn debug_plugin_05_surge_xt() {
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn worker");
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    let surge_inst = plugins
        .iter()
        .find(|p| p.name == "Surge XT" && p.is_instrument)
        .expect("Surge XT instrument missing");
    debug_instrument_plugin(&proc, surge_inst, None);

    let surge_fx = plugins
        .iter()
        .find(|p| p.name.contains("Surge XT Effects") && !p.is_instrument)
        .expect("Surge XT Effects missing");
    debug_effect_plugin(&proc, surge_fx, false);
    proc.shutdown();
}

fn debug_effect_plugin(proc: &Vst3WorkerProcess, desc: &Vst3PluginDescriptor, tweak_param_for_test: bool) {
    println!("=== Debugging Effect: {} ({}) ===", desc.name, desc.path);
    assert!(!desc.is_instrument, "{} should report is_instrument=false", desc.name);
    let info = proc
        .load_plugin(0, desc.path.clone(), Some(desc.plugin_uid.clone()), true)
        .expect("load effect plugin");
    println!(
        "  Loaded slot 0: latency={} samples, in={}, out={}, load_ms={}",
        info.latency_samples, info.num_inputs, info.num_outputs, info.worker_load_ms
    );
    let enumerated = proc.list_parameters(0).expect("list all parameter pages");
    println!("  Full parameter count: {}", enumerated.len());
    for (index, parameter) in enumerated.iter().enumerate() {
        assert_eq!(parameter.index as usize, index);
        assert!(parameter.param_id.is_some());
    }
    for p in enumerated.iter().take(12) {
        println!(
            "    param[{}] '{}' = {:.3} ({}) [{}]",
            p.index, p.name, p.value, p.text, p.label
        );
    }

    if tweak_param_for_test && !enumerated.is_empty() {
        // Nudge first automatable parameter subtly if needed, just to verify parameter writes work
        if let Some(p) = enumerated.iter().find(|p| p.is_automatable) {
            let new_val = if p.value < 0.7 { 0.75 } else { 0.25 };
            proc.set_parameter(0, p.index, new_val).expect("write parameter");
            let observed = proc.get_parameter(0, p.index).expect("read written parameter");
            assert_eq!(observed.index, p.index);
            assert_eq!(observed.name, p.name);
            assert!((observed.value - new_val).abs() < 0.001);
            assert!(proc.get_parameter(0, u32::MAX).is_err());
        }
    }

    // Feed multi-harmonic stereo test tone (-12 dBFS 220Hz + 880Hz + impulse)
    let mut in_l = [0.0_f32; 512];
    let mut in_r = [0.0_f32; 512];
    let mut out_l = [0.0_f32; 512];
    let mut out_r = [0.0_f32; 512];
    let mut total_out_l = Vec::with_capacity(512 * 16);
    let mut total_out_r = Vec::with_capacity(512 * 16);

    for blk in 0..16 {
        for i in 0..512 {
            let t = ((blk * 512 + i) as f32) / 48_000.0;
            let sig = 0.22 * (2.0 * std::f32::consts::PI * 220.0 * t).sin()
                + 0.14 * (2.0 * std::f32::consts::PI * 1320.0 * t).sin()
                + 0.08 * (2.0 * std::f32::consts::PI * 4400.0 * t).sin();
            in_l[i] = sig;
            in_r[i] = sig * 0.9;
        }
        unsafe {
            proc.process_slot_rt(
                0,
                512,
                &[],
                &in_l,
                &in_r,
                &mut out_l,
                &mut out_r,
                FLAG_OFFLINE,
                120.0,
                (blk * 512) as i64,
                (blk * 512) as f64 / 24_000.0,
                10_000,
            )
            .expect("process effect block");
        }
        for i in 0..512 {
            assert!(out_l[i].is_finite(), "{} produced non-finite L", desc.name);
            assert!(out_r[i].is_finite(), "{} produced non-finite R", desc.name);
        }
        total_out_l.extend_from_slice(&out_l);
        total_out_r.extend_from_slice(&out_r);
    }

    let db_l = rms_db(&total_out_l);
    let db_r = rms_db(&total_out_r);
    println!("  Effect Output RMS: L={db_l:.2} dBFS, R={db_r:.2} dBFS");
    assert!(db_l > -50.0 && db_r > -50.0, "{} silenced audio! L={db_l}, R={db_r}", desc.name);

    let tmp_state = tempfile::tempdir().unwrap();
    let fx_blob_path = tmp_state.path().join("effect.bin");
    let chunk = proc.get_state_chunk_to_file(0, &fx_blob_path).expect("get effect state chunk");
    println!("  State blob size: {} bytes", chunk.byte_len);
    assert!(chunk.byte_len > 0);

    proc.unload_plugin(0).expect("unload");
    proc.load_plugin(2, desc.path.clone(), Some(desc.plugin_uid.clone()), true)
        .expect("reload effect in slot 2");
    proc.set_state_file(2, &fx_blob_path).expect("restore effect chunk");
    proc.unload_plugin(2).expect("unload slot 2");
}

#[test]
fn debug_plugin_02_eq_effects() {
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn worker");
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    println!("Scanned {} plugins:", plugins.len());
    for p in &plugins {
        println!("  - {} [inst={}] ({})", p.name, p.is_instrument, p.path);
    }
    let zl_eq = find_plugin(&plugins, "ZL Equalizer").expect("ZL Equalizer missing");
    debug_effect_plugin(&proc, zl_eq, false);
    let modeq = find_plugin(&plugins, "modEQ").expect("modEQ missing");
    debug_effect_plugin(&proc, modeq, true);
    proc.shutdown();
}

#[test]
fn debug_plugin_03_mixing_comp_limiter_reverb() {
    let dir = vault_vst3_dir();
    let proc = Vst3WorkerProcess::spawn(48_000).expect("spawn worker");
    let plugins = proc
        .scan_plugins(vec![dir.to_string_lossy().into_owned()])
        .expect("scan vault");
    for name in [
        "ZL Compressor",
        "ZL Limiter",
        "Dragonfly Hall",
        "Dragonfly Plate",
        "Dragonfly Room",
        "Dragonfly Early",
    ] {
        let desc = find_plugin(&plugins, name)
            .unwrap_or_else(|| panic!("missing mixing plugin matching '{name}'"));
        debug_effect_plugin(&proc, desc, false);
    }
    proc.shutdown();
}
