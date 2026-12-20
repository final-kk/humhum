pub mod blobs;
pub mod blues_jazz;
pub mod demo;
pub mod error;
pub mod persistence;
pub mod precision;
pub mod store;
pub mod validation;
mod vocal;
mod numeric;
mod duplicate;

pub use blobs::{BLOBS_DIR, BlobStore, blob_filename, hash_blob};
pub use blues_jazz::create_blues_jazz_suite_project;
pub use demo::create_demo_project;
pub use error::StateError;
pub use freeze::{freeze_uses_track, frozen_signal_changed};
pub use persistence::{manifest_id,
    CLIPS_DIR, MANIFEST_FILE, MEDIA_DIR, TEMP_DIR, TRACKS_DIR, load_project_dir, save_project_dir,
};
pub use store::{ApplyResult, BranchDiff, BranchSummary, ProjectStore};
pub use track_colors::color_imported_tracks;
pub use validation::validate_project;
mod takes;
mod timeline;
mod track_colors;

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::{
        Articulation, BranchCommand, Clip, ClipContent, ClipId, Command, DspKind, DspNodeId,
        DspSlot, MixerChannel, NativeSynthConfig, NativeSynthPreset, NoteId, OutputTarget,
        PluginInstanceId, ProjectState, SemanticNote, SoundSource, SymbolicClip, TempoPoint,
        TrackId, TrackKind, Vst3PluginConfig,
    };

    #[test]
    fn demo_project_validates_cleanly() {
        let store = ProjectStore::with_demo();
        assert_eq!(store.current_state().tracks.len(), 4);
        assert!(validate_project(&store.current_state()).is_ok());
    }

    #[test]
    fn cue_route_validation_update_history_and_persistence() {
        use humhum_schema::routing::{AudioRoute, EditAudioRoute};
        let mut store = ProjectStore::with_demo();
        let source = store.current_state().tracks[0].id;
        let route = |output_pair, gain_db| AudioRoute::Cue { source_track: source, output_pair, pre_fader: true, gain_db };
        let set = |route| Command::EditAudioRoute(EditAudioRoute { route, enabled: true });
        store.apply_command(set(route(2,-6.))).unwrap();
        store.apply_command(set(route(2,-3.))).unwrap();
        assert_eq!(store.current_state().audio_routes, [route(2,-3.)]);
        let head = store.head_commit().to_owned();
        assert!(store.apply_command(set(route(1,0.))).is_err());
        assert!(store.apply_command(set(route(2,25.))).is_err());
        assert_eq!(store.head_commit(), head);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("routes");
        store.save_to_dir(&path).unwrap();
        let mut opened = ProjectStore::load_from_dir(&path).unwrap();
        assert_eq!(opened.current_state().audio_routes, [route(2,-3.)]);
        opened.undo().unwrap();
        assert_eq!(opened.current_state().audio_routes, [route(2,-6.)]);
    }

    #[test]
    fn proposal_rebase_preserves_disjoint_edits_and_rejects_overlap() {
        let mut store = ProjectStore::with_demo();
        let base = store.current_state();
        let rename = |index: usize, name: &str| Command::UpdateTrackMeta {
            track_id: base.tracks[index].id, name: Some(name.into()), color: None,
        };
        let proposed = rename(0, "Voice edit");
        store.apply_command(rename(1, "Piano edit")).unwrap();
        let (candidate, _) = store.preview_rebased_command(&base, proposed.clone()).unwrap();
        assert_eq!(candidate.tracks[0].name, "Voice edit");
        assert_eq!(candidate.tracks[1].name, "Piano edit");
        assert_ne!(store.current_state().tracks[0].name, "Voice edit");
        store.apply_command(rename(0, "Manual voice edit")).unwrap();
        assert!(matches!(store.preview_rebased_command(&base, proposed), Err(StateError::MergeConflict { .. })));
    }

    #[test]
    fn blues_jazz_32_track_3min_suite_validates_cleanly() {
        let proj = create_blues_jazz_suite_project();
        assert_eq!(proj.tracks.len(), 32);
        assert!(validate_project(&proj).is_ok());
        let bpm = proj.global.tempo_map[0].bpm;
        let max_beat = proj.global.loop_region.unwrap().end_beat;
        let duration_sec = (max_beat / bpm) * 60.0;
        assert!(duration_sec >= 180.0, "expected >= 180s, got {duration_sec}");
    }

    #[test]
    fn batch_rolls_back_atomically_on_failure() {
        let mut store = ProjectStore::with_demo();
        let initial_rev = store.revision();
        let new_track_id = TrackId::new();
        let missing_track_id = TrackId::new();

        let res = store.apply_command(Command::Batch {
            commands: vec![
                Command::AddTrack {
                    track_id: new_track_id,
                    name: "Should Roll Back".into(),
                    color: None,
                    kind: TrackKind::Instrument,
                    source: SoundSource::NativeSynth(NativeSynthConfig::default()),
                    profile_id: None,
                },
                Command::DeleteTrack {
                    track_id: missing_track_id,
                },
            ],
        });

        assert!(res.is_err());
        assert_eq!(store.revision(), initial_rev);
        assert!(!store
            .current_state()
            .tracks
            .iter()
            .any(|t| t.id == new_track_id));
    }

    #[test]
    fn routing_cycle_is_rejected() {
        let mut store = ProjectStore::new(ProjectState::new("Cycle Test"));
        let bus_a = TrackId::new();
        let bus_b = TrackId::new();

        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::AddTrack {
                        track_id: bus_a,
                        name: "Bus A".into(),
                        color: None,
                        kind: TrackKind::Bus,
                        source: SoundSource::None,
                        profile_id: None,
                    },
                    Command::AddTrack {
                        track_id: bus_b,
                        name: "Bus B".into(),
                        color: None,
                        kind: TrackKind::Bus,
                        source: SoundSource::None,
                        profile_id: None,
                    },
                ],
            })
            .unwrap();

        // Point Bus A -> Bus B
        store
            .apply_command(Command::UpdateTrackMixer {
                track_id: bus_a,
                mixer: MixerChannel {
                    output_target: OutputTarget::Bus { bus_id: bus_b },
                    ..Default::default()
                },
            })
            .unwrap();

        // Attempt Bus B -> Bus A (cycle!)
        let err = store
            .apply_command(Command::UpdateTrackMixer {
                track_id: bus_b,
                mixer: MixerChannel {
                    output_target: OutputTarget::Bus { bus_id: bus_a },
                    ..Default::default()
                },
            })
            .unwrap_err();
        assert!(matches!(err, StateError::RoutingCycle(_)));
    }

    #[test]
    fn undo_redo_and_parallel_branches_work() {
        let mut store = ProjectStore::with_demo();
        let base_tempo = store.current_state().global.tempo_map[0].bpm;

        store
            .apply_command(Command::SetTempo {
                tempo_map: vec![TempoPoint {
                    beat: 0.0,
                    bpm: 132.0,
                }],
            })
            .unwrap();
        assert_eq!(store.current_state().global.tempo_map[0].bpm, 132.0);
        assert!(store.can_undo());

        store.undo().unwrap();
        assert_eq!(store.current_state().global.tempo_map[0].bpm, base_tempo);
        assert!(store.can_redo());

        store.redo().unwrap();
        assert_eq!(store.current_state().global.tempo_map[0].bpm, 132.0);

        // Create branch & mutate independently
        store
            .apply_branch_command(BranchCommand::Create {
                name: "alt-chorus".into(),
                from: None,
                switch_to: true,
            })
            .unwrap();
        assert_eq!(store.active_branch(), "alt-chorus");

        let lead_id = TrackId::new();
        let clip_id = ClipId::new();
        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::AddTrack {
                        track_id: lead_id,
                        name: "Alt Lead".into(),
                        color: None,
                        kind: TrackKind::Instrument,
                        source: SoundSource::NativeSynth(NativeSynthConfig::from_preset(
                            NativeSynthPreset::ElectricPiano,
                        )),
                        profile_id: None,
                    },
                    Command::AddClip {
                        track_id: lead_id,
                        clip: Clip {
                            id: clip_id,
                            name: "Hook".into(),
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
                                    pitch: 72,
                                    start_beat: 0.0,
                                    duration_beats: 1.0,
                                    velocity: 0.8,
                                    articulation: Articulation::Legato,
                                    humanize_offset_ms: 0.0,
                                    performance: None,
                                }],
                                expression_lanes: Vec::new(),
                            }),
                        },
                    },
                ],
            })
            .unwrap();

        let diff = store.diff_branches("main", "alt-chorus").unwrap();
        assert!(!diff.same_project);
        assert_eq!(diff.added_tracks, vec!["Alt Lead".to_string()]);

        // Main remains untouched until merge
        store
            .apply_branch_command(BranchCommand::Switch {
                name: "main".into(),
            })
            .unwrap();
        assert_eq!(store.current_state().tracks.len(), 4);

        store
            .apply_branch_command(BranchCommand::Merge {
                source_branch: "alt-chorus".into(),
            })
            .unwrap();
        assert_eq!(store.current_state().tracks.len(), 5);
    }

    #[test]
    fn persistence_directory_bundle_roundtrip_and_orphan_cleanup() {
        let mut store = ProjectStore::with_demo();
        let proj_dir = std::env::temp_dir().join(format!("humhum_dir_test_{}", uuid::Uuid::new_v4()));

        store.save_to_dir(&proj_dir).unwrap();

        assert!(proj_dir.join(MANIFEST_FILE).is_file());
        assert!(proj_dir.join(TRACKS_DIR).is_dir());
        assert!(proj_dir.join(CLIPS_DIR).is_dir());
        assert!(proj_dir.join(BLOBS_DIR).is_dir());
        assert!(proj_dir.join(MEDIA_DIR).is_dir());
        assert!(proj_dir.join(TEMP_DIR).is_dir());

        // Every track and clip is stored by pure UUID filename.
        let original = store.current_state();
        for track in &original.tracks {
            assert!(proj_dir.join(TRACKS_DIR).join(format!("{}.json", track.id)).is_file());
            for clip in &track.clips {
                assert!(proj_dir.join(CLIPS_DIR).join(format!("{}.json", clip.id)).is_file());
            }
        }

        let loaded = ProjectStore::load_from_dir(&proj_dir).unwrap();
        assert_eq!(*original, *loaded.current_state());

        // Delete a track and re-save: orphan track/clip files should be removed.
        let removed_track = original.tracks.last().unwrap().clone();
        store
            .apply_command(Command::DeleteTrack {
                track_id: removed_track.id,
            })
            .unwrap();
        store.save_to_dir(&proj_dir).unwrap();
        assert!(!proj_dir
            .join(TRACKS_DIR)
            .join(format!("{}.json", removed_track.id))
            .exists());
        for clip in &removed_track.clips {
            assert!(!proj_dir
                .join(CLIPS_DIR)
                .join(format!("{}.json", clip.id))
                .exists());
        }

        // Single-file path must be rejected (no legacy format compatibility).
        let legacy_file = proj_dir.join(MANIFEST_FILE);
        assert!(ProjectStore::load_from_dir(&legacy_file).is_err());

        let _ = std::fs::remove_dir_all(proj_dir);
    }

    #[test]
    fn persistence_roundtrip_all_builtin_projects() {
        for proj in [
            create_demo_project(),
            create_blues_jazz_suite_project(),
        ] {
            let dir = std::env::temp_dir()
                .join(format!("humhum_builtin_rt_{}", uuid::Uuid::new_v4()));
            save_project_dir(&proj, &BlobStore::new(), &dir).unwrap();
            let (loaded, _blobs) = load_project_dir(&dir).unwrap();
            assert_eq!(proj.global, loaded.global, "global mismatch in {}", proj.name);
            assert_eq!(proj.master, loaded.master, "master mismatch in {}", proj.name);
            assert_eq!(
                proj.constraints, loaded.constraints,
                "constraints mismatch in {}",
                proj.name
            );
            assert_eq!(proj.tracks.len(), loaded.tracks.len());
            for (a, b) in proj.tracks.iter().zip(loaded.tracks.iter()) {
                assert_eq!(a.mixer, b.mixer, "mixer mismatch on {}", a.name);
                assert_eq!(a.source, b.source, "source mismatch on {}", a.name);
                assert_eq!(a.dsp_chain, b.dsp_chain, "dsp mismatch on {}", a.name);
                assert_eq!(a.sends, b.sends, "sends mismatch on {}", a.name);
                assert_eq!(a.clips.len(), b.clips.len(), "clip len mismatch on {}", a.name);
                for (ca, cb) in a.clips.iter().zip(b.clips.iter()) {
                    if ca != cb {
                        if let (ClipContent::Symbolic(sa), ClipContent::Symbolic(sb)) =
                            (&ca.content, &cb.content)
                        {
                            assert_eq!(sa.notes.len(), sb.notes.len(), "note count mismatch");
                            for (idx, (na, nb)) in sa.notes.iter().zip(sb.notes.iter()).enumerate() {
                                assert_eq!(
                                    na, nb,
                                    "note {idx} mismatch on track {} clip {}",
                                    a.name, ca.name
                                );
                            }
                            assert_eq!(sa.expression_lanes, sb.expression_lanes, "lanes mismatch");
                        }
                        assert_eq!(ca, cb, "clip mismatch on track {} clip {}", a.name, ca.name);
                    }
                }
                assert_eq!(a, b, "track mismatch on {}", a.name);
            }
            assert_eq!(proj, loaded);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn vst3_state_blob_command_undo_redo_and_shared_history_blobs_roundtrip() {
        let mut store = ProjectStore::new(ProjectState::new("VST3 Persistence Test"));
        let inst_id = PluginInstanceId::new();
        let fx_id = PluginInstanceId::new();
        let track_id = TrackId::new();

        let raw_chunk_v1 = b"VST3_CHUNK_V1_MAGIC_BYTES\x00\x01\x02\x03";
        let raw_chunk_v2 = b"VST3_CHUNK_V2_UPDATED_BYTES\xff\xfe";
        let fx_chunk = b"VST3_EFFECT_STATE_BLOB";
        let hash_v1 = store.blobs().put(raw_chunk_v1.as_slice()).unwrap();
        let hash_v2 = store.blobs().put(raw_chunk_v2.as_slice()).unwrap();
        let fx_hash = store.blobs().put(fx_chunk.as_slice()).unwrap();

        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::AddTrack {
                        track_id,
                        name: "VST3 Synth".into(),
                        color: None,
                        kind: TrackKind::Instrument,
                        source: SoundSource::ExternalVst3(Vst3PluginConfig {
                            instance_id: inst_id,
                            plugin_id: "surge-xt".into(),
                            class_id: None,
                            installation_id:"fixture".into(),plugin_path:String::new(),
                            plugin_name: "Surge XT".into(),
                            vendor: "Surge Synth Team".into(),
                            is_instrument: true,
                            reported_latency_samples: 0,
                            state_blob: Some(hash_v1.clone()),
                            instrument_selection: None,
                        }),
                        profile_id: None,
                    },
                    Command::InsertDspSlot {
                        track_id,
                        index: None,
                        slot: DspSlot {
                            id: DspNodeId::new(),
                            enabled: true,
                            kind: DspKind::ExternalVst3(Vst3PluginConfig {
                                instance_id: fx_id,
                                plugin_id: "zl-eq".into(),
                                class_id: None,
                                installation_id:"fixture".into(),plugin_path:String::new(),
                                plugin_name: "ZL Equalizer".into(),
                                vendor: "ZL Audio".into(),
                                is_instrument: false,
                                reported_latency_samples: 128,
                                state_blob: Some(fx_hash.clone()),
                                instrument_selection: None,
                            }),
                        },
                    },
                ],
            })
            .unwrap();

        // Update blob reference via CQRS command, verify undo/redo
        store
            .apply_command(Command::UpdateVst3StateBlob {
                instance_id: inst_id,
                state_blob: hash_v2.clone(),
                reported_latency_samples: 64,
            })
            .unwrap();
        match &store.current_state().tracks[0].source {
            SoundSource::ExternalVst3(cfg) => {
                assert_eq!(cfg.state_blob.as_deref(), Some(hash_v2.as_str()));
                assert_eq!(cfg.reported_latency_samples, 64);
            }
            _ => panic!("expected ExternalVst3"),
        }
        store.undo().unwrap();
        match &store.current_state().tracks[0].source {
            SoundSource::ExternalVst3(cfg) => {
                assert_eq!(cfg.state_blob.as_deref(), Some(hash_v1.as_str()));
                assert_eq!(cfg.reported_latency_samples, 0);
            }
            _ => panic!("expected ExternalVst3"),
        }
        store.redo().unwrap();

        // Persist to directory bundle and inspect content-addressed .bin blobs & pure-text JSON
        let dir = std::env::temp_dir().join(format!("humhum_vst3_dir_{}", uuid::Uuid::new_v4()));
        store.save_to_dir(&dir).unwrap();

        let v1_blob_path = dir.join(BLOBS_DIR).join(format!("{hash_v1}.bin"));
        let v2_blob_path = dir.join(BLOBS_DIR).join(format!("{hash_v2}.bin"));
        let fx_blob_path = dir.join(BLOBS_DIR).join(format!("{fx_hash}.bin"));
        assert!(v1_blob_path.is_file());
        assert!(v2_blob_path.is_file());
        assert!(fx_blob_path.is_file());
        assert!(std::fs::read(&v1_blob_path).unwrap().starts_with(b"HHZ1"));
        assert!(std::fs::read(&v2_blob_path).unwrap().starts_with(b"HHZ1"));
        assert!(std::fs::read(&fx_blob_path).unwrap().starts_with(b"HHZ1"));
        let disk_blobs = BlobStore::with_root(dir.clone());
        assert_eq!(&*disk_blobs.get(&hash_v1).unwrap(), raw_chunk_v1);
        assert_eq!(&*disk_blobs.get(&hash_v2).unwrap(), raw_chunk_v2);
        assert_eq!(&*disk_blobs.get(&fx_hash).unwrap(), fx_chunk);

        let track_json =
            std::fs::read_to_string(dir.join(TRACKS_DIR).join(format!("{track_id}.json"))).unwrap();
        assert!(!track_json.contains("state_chunk_base64"));
        assert!(track_json.contains(&hash_v2));

        // History snapshots are pure text with state_blob references only (zero base64).
        for entry in std::fs::read_dir(dir.join("history").join("snapshots")).unwrap() {
            let snap_json = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(!snap_json.contains("state_chunk_base64"));
            assert!(!snap_json.contains("has_state_chunk"));
        }

        let loaded = ProjectStore::load_from_dir(&dir).unwrap();
        assert_eq!(*store.current_state(), *loaded.current_state());

        // Delete track and re-save: historical blobs remain intact so undo after reopen works.
        store
            .apply_command(Command::DeleteTrack { track_id })
            .unwrap();
        store.save_to_dir(&dir).unwrap();
        assert!(v1_blob_path.is_file());
        assert!(v2_blob_path.is_file());
        let mut reopened = ProjectStore::load_from_dir(&dir).unwrap();
        assert!(reopened.current_state().tracks.is_empty());
        assert_eq!(*reopened.undo().unwrap().state, *loaded.current_state());
        let restored = reopened.undo().unwrap().state;
        let SoundSource::ExternalVst3(restored) = &restored.tracks[0].source else {
            panic!("expected historical VST3 source");
        };
        assert_eq!(restored.state_blob.as_deref(), Some(hash_v1.as_str()));
        assert_eq!(&*reopened.blobs().get(&hash_v1).unwrap(), raw_chunk_v1);

        // Standalone save_project_dir without history prunes orphan .bin files.
        let standalone_dir =
            std::env::temp_dir().join(format!("humhum_standalone_blobs_{}", uuid::Uuid::new_v4()));
        save_project_dir(&loaded.current_state(), loaded.blobs(), &standalone_dir).unwrap();
        assert!(standalone_dir.join(BLOBS_DIR).join(format!("{hash_v2}.bin")).is_file());
        save_project_dir(&reopened.current_state(), reopened.blobs(), &standalone_dir).unwrap();
        assert!(!standalone_dir.join(BLOBS_DIR).join(format!("{hash_v2}.bin")).exists());
        assert!(standalone_dir.join(BLOBS_DIR).join(format!("{hash_v1}.bin")).is_file());

        let _ = std::fs::remove_dir_all(standalone_dir);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn blob_store_validates_hashes_missing_files_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let blobs = BlobStore::new();
        let bytes = b"VC2!<IComponent>identical kontakt blob payload ".repeat(64);
        let h1 = blobs.put(bytes.as_slice()).unwrap();
        let h2 = blobs.put(bytes.as_slice()).unwrap();
        assert_eq!(h1, h2);
        assert!(blobs.get("not-a-valid-hash").is_err());

        let missing_hash = "0".repeat(64);
        assert!(blobs.get(&missing_hash).is_err());

        let set: std::collections::HashSet<String> = [h1.clone()].into_iter().collect();
        blobs.persist_blobs(dir.path(), &set).unwrap();
        let blob_path = dir.path().join(BLOBS_DIR).join(format!("{h1}.bin"));
        assert!(blob_path.is_file());
        let on_disk = std::fs::read(&blob_path).unwrap();
        assert!(on_disk.starts_with(b"HHZ1"));
        assert!(on_disk.len() < bytes.len(), "compressed blob must shrink on disk");

        let cold = BlobStore::with_root(dir.path().to_path_buf());
        assert_eq!(&*cold.get(&h1).unwrap(), bytes.as_slice());

        let staging = tempfile::tempdir().unwrap();
        let staged_path = cold.resolve_file_path(&h1, staging.path()).unwrap();
        assert_eq!(std::fs::read(&staged_path).unwrap(), bytes.as_slice());

        // Corrupt on-disk blob must be caught explicitly by header + SHA-256 verification.
        std::fs::write(&blob_path, b"corrupted").unwrap();
        let corrupted = BlobStore::with_root(dir.path().to_path_buf());
        assert!(corrupted.get(&h1).is_err());
    }

    #[test]
    fn three_way_merge_preserves_non_conflicting_edits_and_supports_undo() {
        let mut store = ProjectStore::with_demo();
        let track_id = store.current_state().tracks[0].id;
        let orig_pan = store.current_state().tracks[0].mixer.pan;
        let clip_id = store.current_state().tracks[0].clips[0].id;
        let orig_note_count = match &store.current_state().tracks[0].clips[0].content {
            ClipContent::Symbolic(s) => s.notes.len(),
            ClipContent::Audio(_) => panic!("expected symbolic clip"),
        };

        store
            .apply_branch_command(BranchCommand::Create {
                name: "feature".into(),
                from: Some(humhum_schema::history::BranchOrigin::Branch { name: "main".into() }),
                switch_to: false,
            })
            .unwrap();

        // Main: rename project, mute track 0, add note A
        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::SetProjectMeta {
                        name: "Main Arrangement".into(),
                    },
                    Command::UpdateTrackMixer {
                        track_id,
                        mixer: MixerChannel {
                            mute: true,
                            ..store.current_state().tracks[0].mixer.clone()
                        },
                    },
                    Command::UpsertNotes {
                        track_id,
                        clip_id,
                        notes: vec![SemanticNote {
                            channel: 1,
                            id: NoteId::new(),
                            pitch: 76,
                            start_beat: 0.5,
                            duration_beats: 0.5,
                            velocity: 0.85,
                            articulation: Articulation::Normal,
                            humanize_offset_ms: 0.0,
                            performance: None,
                        }],
                    },
                ],
            })
            .unwrap();

        // Feature: pan track 0, add note B
        store
            .apply_branch_command(BranchCommand::Switch {
                name: "feature".into(),
            })
            .unwrap();
        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::UpdateTrackMixer {
                        track_id,
                        mixer: MixerChannel {
                            pan: -0.45,
                            ..store.current_state().tracks[0].mixer.clone()
                        },
                    },
                    Command::UpsertNotes {
                        track_id,
                        clip_id,
                        notes: vec![SemanticNote {
                            channel: 1,
                            id: NoteId::new(),
                            pitch: 79,
                            start_beat: 1.5,
                            duration_beats: 0.5,
                            velocity: 0.8,
                            articulation: Articulation::Normal,
                            humanize_offset_ms: 0.0,
                            performance: None,
                        }],
                    },
                ],
            })
            .unwrap();

        store.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        let res = store
            .apply_branch_command(BranchCommand::Merge {
                source_branch: "feature".into(),
            })
            .unwrap();
        assert_eq!(res.active_branch, "main");
        assert_eq!(res.state.name, "Main Arrangement");
        let merged_track = &res.state.tracks[0];
        assert!(merged_track.mixer.mute);
        assert!((merged_track.mixer.pan - (-0.45)).abs() < 1e-6);
        let merged_notes = match &merged_track.clips[0].content {
            ClipContent::Symbolic(s) => &s.notes,
            ClipContent::Audio(_) => panic!("expected symbolic clip"),
        };
        assert_eq!(merged_notes.len(), orig_note_count + 2);
        assert!(merged_notes.iter().any(|n| n.pitch == 76));
        assert!(merged_notes.iter().any(|n| n.pitch == 79));

        // Undo restores pre-merge main state
        let undone = store.undo().unwrap();
        assert_eq!(undone.state.name, "Main Arrangement");
        assert!(undone.state.tracks[0].mixer.mute);
        assert!((undone.state.tracks[0].mixer.pan - orig_pan).abs() < 1e-6);
        let undone_notes = match &undone.state.tracks[0].clips[0].content {
            ClipContent::Symbolic(s) => &s.notes,
            ClipContent::Audio(_) => panic!("expected symbolic clip"),
        };
        assert_eq!(undone_notes.len(), orig_note_count + 1);
    }

    #[test]
    fn three_way_merge_detects_conflicts_and_leaves_target_unchanged() {
        let mut store = ProjectStore::with_demo();
        let track_id = store.current_state().tracks[0].id;

        store
            .apply_branch_command(BranchCommand::Create {
                name: "alt".into(),
                from: Some(humhum_schema::history::BranchOrigin::Branch { name: "main".into() }),
                switch_to: false,
            })
            .unwrap();

        // Both rename project differently
        store
            .apply_command(Command::SetProjectMeta {
                name: "Main Name".into(),
            })
            .unwrap();
        store
            .apply_branch_command(BranchCommand::Switch { name: "alt".into() })
            .unwrap();
        store
            .apply_command(Command::SetProjectMeta {
                name: "Alt Name".into(),
            })
            .unwrap();

        store.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        let err = store
            .apply_branch_command(BranchCommand::Merge {
                source_branch: "alt".into(),
            })
            .unwrap_err();
        assert!(matches!(err, StateError::MergeConflict { .. }));

        store
            .apply_branch_command(BranchCommand::Switch {
                name: "main".into(),
            })
            .unwrap();
        assert_eq!(store.current_state().name, "Main Name");

        // Conflict when one branch deletes a track modified by the other
        let mut store2 = ProjectStore::with_demo();
        let t2 = store2.current_state().tracks[0].id;
        store2
            .apply_branch_command(BranchCommand::Create {
                name: "del-branch".into(),
                from: Some(humhum_schema::history::BranchOrigin::Branch { name: "main".into() }),
                switch_to: false,
            })
            .unwrap();
        store2
            .apply_command(Command::UpdateTrackMeta {
                track_id: t2,
                name: Some("Renamed Lead".into()),
                color: None,
            })
            .unwrap();
        store2
            .apply_branch_command(BranchCommand::Switch {
                name: "del-branch".into(),
            })
            .unwrap();
        store2
            .apply_command(Command::DeleteTrack { track_id: t2 })
            .unwrap();

        store2.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        let err2 = store2
            .apply_branch_command(BranchCommand::Merge {
                source_branch: "del-branch".into(),
            })
            .unwrap_err();
        assert!(matches!(err2, StateError::MergeConflict { .. }));
        store2
            .apply_branch_command(BranchCommand::Switch {
                name: "main".into(),
            })
            .unwrap();
        assert!(store2.current_state().tracks.iter().any(|t| t.id == track_id || t.id == t2));
    }

    #[test]
    fn three_way_merge_rejects_cross_track_invalid_routing_and_supports_repeated_merges() {
        let mut store = ProjectStore::with_demo();
        let bus_id = TrackId::new();
        let inst_id = store.current_state().tracks[0].id;
        store
            .apply_command(Command::AddTrack {
                track_id: bus_id,
                name: "FX Bus".into(),
                color: None,
                kind: TrackKind::Bus,
                source: SoundSource::None,
                profile_id: None,
            })
            .unwrap();

        store
            .apply_branch_command(BranchCommand::Create {
                name: "route".into(),
                from: Some(humhum_schema::history::BranchOrigin::Branch { name: "main".into() }),
                switch_to: false,
            })
            .unwrap();

        // Main deletes FX Bus
        store
            .apply_command(Command::DeleteTrack { track_id: bus_id })
            .unwrap();

        // Route branch routes inst_id to FX Bus
        store
            .apply_branch_command(BranchCommand::Switch {
                name: "route".into(),
            })
            .unwrap();
        store
            .apply_command(Command::UpdateTrackMixer {
                track_id: inst_id,
                mixer: MixerChannel {
                    output_target: OutputTarget::Bus { bus_id },
                    ..store.current_state().tracks[0].mixer.clone()
                },
            })
            .unwrap();

        store.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        let err = store
            .apply_branch_command(BranchCommand::Merge {
                source_branch: "route".into(),
            })
            .unwrap_err();
        assert!(matches!(err, StateError::TrackNotFound(id) if id == bus_id));
        store
            .apply_branch_command(BranchCommand::Switch {
                name: "main".into(),
            })
            .unwrap();
        assert!(!store.current_state().tracks.iter().any(|t| t.id == bus_id));

        // Repeated merges advance the LCA
        let mut rep = ProjectStore::with_demo();
        rep.apply_branch_command(BranchCommand::Create {
            name: "side".into(),
            from: Some(humhum_schema::history::BranchOrigin::Branch { name: "main".into() }),
            switch_to: true,
        })
        .unwrap();
        rep.apply_command(Command::SetProjectMeta {
            name: "First Sync".into(),
        })
        .unwrap();
        rep.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        rep.apply_branch_command(BranchCommand::Merge {
            source_branch: "side".into(),
        })
        .unwrap();
        assert_eq!(rep.current_state().name, "First Sync");

        // Second cycle: side renames project again, main edits track 0 pan -> no conflict!
        let t0 = rep.current_state().tracks[0].id;
        rep.apply_command(Command::UpdateTrackMixer {
            track_id: t0,
            mixer: MixerChannel {
                pan: 0.3,
                ..rep.current_state().tracks[0].mixer.clone()
            },
        })
        .unwrap();
        rep.apply_branch_command(BranchCommand::Switch {
            name: "side".into(),
        })
        .unwrap();
        rep.apply_command(Command::SetProjectMeta {
            name: "Second Sync".into(),
        })
        .unwrap();
        rep.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        let merged2 = rep
            .apply_branch_command(BranchCommand::Merge {
                source_branch: "side".into(),
            })
            .unwrap();
        assert_eq!(merged2.state.name, "Second Sync");
        assert!((merged2.state.tracks[0].mixer.pan - 0.3).abs() < 1e-6);
    }

    #[test]
    fn branch_replace_overwrites_target_and_supports_undo() {
        let mut store = ProjectStore::with_demo();
        store
            .apply_branch_command(BranchCommand::Create {
                name: "alt".into(),
                from: Some(humhum_schema::history::BranchOrigin::Branch { name: "main".into() }),
                switch_to: false,
            })
            .unwrap();
        store
            .apply_command(Command::SetProjectMeta {
                name: "Main Exclusive".into(),
            })
            .unwrap();
        store
            .apply_branch_command(BranchCommand::Switch { name: "alt".into() })
            .unwrap();
        store
            .apply_command(Command::SetProjectMeta {
                name: "Alt Snapshot".into(),
            })
            .unwrap();

        store.apply_branch_command(BranchCommand::Switch { name: "main".into() }).unwrap();
        let replaced = store
            .apply_branch_command(BranchCommand::Replace {
                source_branch: "alt".into(),
            })
            .unwrap();
        assert_eq!(replaced.active_branch, "main");
        assert_eq!(replaced.state.name, "Alt Snapshot");

        let undone = store.undo().unwrap();
        assert_eq!(undone.state.name, "Main Exclusive");
    }

    #[test]
    fn json_schema_generation_succeeds() {
        let project_schema = schemars::schema_for!(ProjectState);
        let cmd_schema = schemars::schema_for!(Command);
        let v1 = serde_json::to_value(&project_schema).unwrap();
        let v2 = serde_json::to_value(&cmd_schema).unwrap();
        assert!(v1.is_object());
        assert!(v2.is_object());
    }

    #[test]
    fn text_only_state_blob_references_survive_ui_edits_without_stripping() {
        let mut store = ProjectStore::with_demo();
        let track_id = store.current_state().tracks[0].id;
        let inst_id = PluginInstanceId::new();
        let fx_id = PluginInstanceId::new();
        let master_fx_id = PluginInstanceId::new();
        let fx_slot_id = DspNodeId::new();
        let master_slot_id = DspNodeId::new();
        let blob_hash = store.blobs().put(vec![0x55; 64 * 1024]).unwrap();

        let make_cfg = |instance_id, is_instrument| Vst3PluginConfig {
            instance_id,
            plugin_id: "kontakt8".into(),
            class_id: None,
            installation_id:"fixture".into(),plugin_path:String::new(),
            plugin_name: "Kontakt 8".into(),
            vendor: "Native Instruments".into(),
            is_instrument,
            reported_latency_samples: 0,
            state_blob: Some(blob_hash.clone()),
            instrument_selection: None,
        };

        store
            .apply_command(Command::Batch {
                commands: vec![
                    Command::SetTrackSource {
                        track_id,
                        source: SoundSource::ExternalVst3(make_cfg(inst_id, true)),
                    },
                    Command::InsertDspSlot {
                        track_id,
                        index: None,
                        slot: DspSlot {
                            id: fx_slot_id,
                            enabled: true,
                            kind: DspKind::ExternalVst3(make_cfg(fx_id, false)),
                        },
                    },
                    Command::UpdateMasterBus {
                        volume_db: None,
                        dsp_chain: Some(vec![DspSlot {
                            id: master_slot_id,
                            enabled: true,
                            kind: DspKind::ExternalVst3(make_cfg(master_fx_id, false)),
                        }]),
                    },
                ],
            })
            .unwrap();

        for step in 1..=50 {
            let mut mixer = store.current_state().tracks[0].mixer.clone();
            mixer.volume_db = -10.0 + (step as f32) * 0.1;
            store
                .apply_command(Command::UpdateTrackMixer { track_id, mixer })
                .unwrap();
        }

        let ui_view = store.current_state();
        let ui_track = &ui_view.tracks[0];
        let mut toggled_fx = ui_track.dsp_chain.iter().find(|s| s.id == fx_slot_id).unwrap().clone();
        toggled_fx.enabled = false;
        store
            .apply_command(Command::UpdateDspSlot {
                track_id,
                slot: toggled_fx,
            })
            .unwrap();

        let mut master_chain = ui_view.master.dsp_chain.clone();
        master_chain[0].enabled = false;
        store
            .apply_command(Command::UpdateMasterBus {
                volume_db: None,
                dsp_chain: Some(master_chain),
            })
            .unwrap();

        store
            .apply_command(Command::SetTrackSource {
                track_id,
                source: ui_track.source.clone(),
            })
            .unwrap();

        let canonical = store.current_state();
        let SoundSource::ExternalVst3(src_cfg) = &canonical.tracks[0].source else { panic!() };
        let DspKind::ExternalVst3(fx_cfg) = &canonical.tracks[0].dsp_chain.iter().find(|s| s.id == fx_slot_id).unwrap().kind else { panic!() };
        let DspKind::ExternalVst3(master_cfg) = &canonical.master.dsp_chain[0].kind else { panic!() };
        assert_eq!(src_cfg.state_blob.as_deref(), Some(blob_hash.as_str()));
        assert_eq!(fx_cfg.state_blob.as_deref(), Some(blob_hash.as_str()));
        assert_eq!(master_cfg.state_blob.as_deref(), Some(blob_hash.as_str()));
        assert!(src_cfg.has_state() && fx_cfg.has_state() && master_cfg.has_state());
    }

    #[test]
    fn scoped_validation_matches_full_validation_invariants() {
        let mut store = ProjectStore::with_demo();
        let track_id = store.current_state().tracks[0].id;
        let clip_id = store.current_state().tracks[0].clips[0].id;
        let eq_id = DspNodeId::new();
        store
            .apply_command(Command::InsertDspSlot {
                track_id,
                index: None,
                slot: DspSlot {
                    id: eq_id,
                    enabled: true,
                    kind: DspKind::ParametricEq(humhum_schema::EqParams::default()),
                },
            })
            .unwrap();

        // Invalid pan rejected
        let mut bad_mixer = store.current_state().tracks[0].mixer.clone();
        bad_mixer.pan = 1.5;
        assert!(store.apply_command(Command::UpdateTrackMixer { track_id, mixer: bad_mixer }).is_err());

        // Invalid NaN master volume rejected
        assert!(store.apply_command(Command::UpdateMasterBus { volume_db: Some(f32::NAN), dsp_chain: None }).is_err());

        // Invalid EQ frequency rejected
        let mut bad_eq = humhum_schema::EqParams::default();
        bad_eq.bands[0].freq_hz = 5.0;
        assert!(store.apply_command(Command::UpdateDspSlot {
            track_id,
            slot: DspSlot { id: eq_id, enabled: true, kind: DspKind::ParametricEq(bad_eq) },
        }).is_err());

        // Invalid clip negative start rejected
        assert!(store.apply_command(Command::MoveResizeClip {
            track_id,
            clip_id,
            start_beat: -1.0,
            duration_beats: 4.0,
        }).is_err());

        // Invalid note velocity rejected
        assert!(store.apply_command(Command::UpsertNotes {
            track_id,
            clip_id,
            notes: vec![SemanticNote {
                id: NoteId::new(),
                channel: 1,
                pitch: 60,
                start_beat: 0.0,
                duration_beats: 1.0,
                velocity: 1.5,
                articulation: Articulation::Normal,
                humanize_offset_ms: 0.0,
                performance: None,
            }],
        }).is_err());

        // Valid mixer/clip edits succeed and pass full validate_project
        let mut good_mixer = store.current_state().tracks[0].mixer.clone();
        good_mixer.volume_db = -4.5;
        good_mixer.pan = -0.25;
        store.apply_command(Command::UpdateTrackMixer { track_id, mixer: good_mixer }).unwrap();
        store.apply_command(Command::MoveResizeClip { track_id, clip_id, start_beat: 1.0, duration_beats: 2.0 }).unwrap();
        crate::validation::validate_project(&store.current_state()).unwrap();
    }

    #[test]
    fn set_project_end_validates_undoes_and_merges() {
        let mut store = ProjectStore::with_demo();
        assert!(store.current_state().global.project_end_beat.is_none());

        // Reject invalid values (<= 0 or non-finite).
        let head = store.head_commit().to_owned();
        assert!(store.apply_command(Command::SetProjectEnd { project_end_beat: Some(0.0) }).is_err());
        assert!(store.apply_command(Command::SetProjectEnd { project_end_beat: Some(-4.0) }).is_err());
        assert!(store.apply_command(Command::SetProjectEnd { project_end_beat: Some(f64::NAN) }).is_err());
        assert_eq!(store.head_commit(), head);

        // Set explicit project_end_beat and verify undo/redo.
        let base = store.current_state();
        store.apply_command(Command::SetProjectEnd { project_end_beat: Some(64.0) }).unwrap();
        assert_eq!(store.current_state().global.project_end_beat, Some(64.0));
        store.undo().unwrap();
        assert_eq!(store.current_state().global.project_end_beat, None);
        store.redo().unwrap();
        assert_eq!(store.current_state().global.project_end_beat, Some(64.0));

        // Disjoint branch edit merges cleanly with SetProjectEnd.
        let rename = Command::UpdateTrackMeta {
            track_id: base.tracks[0].id,
            name: Some("Renamed Track".into()),
            color: None,
        };
        let (merged, _) = store.preview_rebased_command(&base, rename).unwrap();
        assert_eq!(merged.global.project_end_beat, Some(64.0));
        assert_eq!(merged.tracks[0].name, "Renamed Track");

        // Reset back to auto.
        store.apply_command(Command::SetProjectEnd { project_end_beat: None }).unwrap();
        assert_eq!(store.current_state().global.project_end_beat, None);
    }
}
mod clip_edit;
mod audio_edit;
mod freeze;
