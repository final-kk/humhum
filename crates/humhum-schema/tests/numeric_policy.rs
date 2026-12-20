use humhum_schema::{
    Command, LiveParamCommand, ProjectState, automation::AutomationGesture, edits::*,
    settings::ProjectSettings, ui::UiSettings, vst3::SetVst3ParametersArgs,
};
use serde_json::Value;

// Inspect the generated schema, including optional fields, collection elements,
// inline enum variants, tuple payloads and map values. A new field must have a
// deliberate precision or source-preservation decision at the edit boundary.
fn check(root: &str, node: &Value, path: &str, missing: &mut Vec<String>) {
    let kind = &node["type"];
    if kind == "number"
        || kind
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v == "number"))
    {
        let key = path.rsplit('.').next().unwrap_or_default();
        if !matches!(
            key,
            "audition_velocity"|"preroll_beats"|"target_lufs"|
            "NoteEntry"|"clip_start_beat"|"clip_duration_beats"|"gain_delta_db"|"normalized_value"|
            "beat"|"fade_trim_beats"|"start_beat"|"end_beat"|"duration_beats"|"split_beat"|"project_end_beat"|"rhythm_step_beats"|"left_beat"|"right_beat"|"destination_beat"|"offset_beats"|"shift_beats"|
            "bpm"|"pan"|"humanize_offset_ms"|"velocity"|"density"|"swing"|"intensity"|"semitones"|
            "volume_db"|"gain_db"|"freq_hz"|"q"|"attack_ms"|"release_ms"|"threshold_db"|"knee_db"|"makeup_db"|"ratio"|"ceiling_db"|
            "room_size"|"damping"|"wet"|"dry"|"width"|"pre_delay_ms"|"decay_ms"|"sustain"|"cutoff_hz"|"resonance"|"detune_cents"|"brightness"|
            "fade_in_ms"|"fade_out_ms"|"crossfade_ms"|"start_ms"|"rate_hz"|"depth_cents"|"delay_ms"|"source_start_sec"|
            "initial_value"|"value"|"points"|
            // Native media positions and user-defined program parameters.
            "original_trim_sec"|"leading_sec"|"trailing_sec"|"fade_in_elapsed_sec"|"trim_start_sec"|"parameters"|
            // Layout and display rates.
            "scroll_beat"|"scroll_y"|"arrangement_zoom"|"piano_roll_zoom"|"uiSize"|"monoSize"|"agentSize"|"accentHue"|"neutralHue"|"chatWidth"|"dockHeight"|"timecodeFps"
        ) {
            missing.push(format!("{root}.{path}"));
        }
    }
    if let Some(fields) = node.get("properties").and_then(Value::as_object) {
        for (key, v) in fields {
            check(root, v, &format!("{path}.{key}"), missing);
        }
    }
    for key in ["oneOf", "anyOf", "allOf", "prefixItems"] {
        if let Some(list) = node.get(key).and_then(Value::as_array) {
            for v in list {
                check(root, v, path, missing);
            }
        }
    }
    for key in ["items", "additionalProperties"] {
        if let Some(n) = node.get(key) {
            check(root, n, path, missing);
        }
    }
    if let Some(defs) = node.get("$defs").and_then(Value::as_object) {
        for (key, v) in defs {
            check(root, v, key, missing);
        }
    }
}
#[test]
fn persisted_and_live_numeric_fields_have_a_policy() {
    let mut missing = Vec::new();
    for root in [
        schemars::schema_for!(Command),
        schemars::schema_for!(ProjectState),
        schemars::schema_for!(LiveParamCommand),
        schemars::schema_for!(AutomationGesture),
        schemars::schema_for!(ProjectSettings),
        schemars::schema_for!(humhum_schema::settings::AppPreferences),
        schemars::schema_for!(humhum_schema::device::RecordCommand),
        schemars::schema_for!(humhum_schema::media::ExportAudioArgs),
        schemars::schema_for!(humhum_schema::media::ImportMediaArgs),
        schemars::schema_for!(UiSettings),
        schemars::schema_for!(SetGlobalContextArgs),
        schemars::schema_for!(EditChordsArgs),
        schemars::schema_for!(AddSectionArgs),
        schemars::schema_for!(WriteNotesInput),
        schemars::schema_for!(PatchNotesInput),
        schemars::schema_for!(ReplaceNotesArgs),
        schemars::schema_for!(SetExpressionCurveArgs),
        schemars::schema_for!(EditConstraintArgs),
        schemars::schema_for!(UpdateMixerArgs),
        schemars::schema_for!(EditSendArgs),
        schemars::schema_for!(ArrangementEdit),
        schemars::schema_for!(EditEffectChainArgs),
        schemars::schema_for!(UpdateEffectArgs),
        schemars::schema_for!(EditAutomationArgs),
        schemars::schema_for!(SetVst3ParametersArgs),
    ] {
        let schema = root.as_value();
        check(schema["title"].as_str().unwrap(), schema, "", &mut missing);
    }
    assert!(missing.is_empty(), "Classify numeric fields: {missing:?}");
    check(
        "probe",
        &serde_json::json!({"properties":{"unclassified":{"type":["number","null"]}}}),
        "",
        &mut missing,
    );
    assert_eq!(missing.len(), 1);
}
