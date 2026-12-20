use crate::project::{Articulation, ExpressionKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Semantic articulation and expression mapping profile for an instrument or VST3 library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstrumentProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub default_articulation: Articulation,
    #[serde(default)]
    pub articulations: BTreeMap<Articulation, ArticulationRule>,
    #[serde(default)]
    pub expression_cc_map: BTreeMap<ExpressionKind, u8>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTrackProfileArgs {
    pub track_id: crate::TrackId,
    /// Pass null to clear the assignment.
    #[serde(deserialize_with = "Option::deserialize")]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArticulationRule {
    /// Optional keyswitch MIDI note triggered slightly ahead of note-on (e.g. for VST3 samplers).
    #[serde(default)]
    pub keyswitch_note: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyswitch_timing: Option<KeyswitchTiming>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<NoteTransitionRule>,
    /// Optional CC number/value pairs applied before note-on.
    #[serde(default)]
    pub cc_overrides: Vec<(u8, u8)>,
    /// Multiplicative note duration scale (e.g. staccato = 0.45, legato = 1.03).
    #[serde(default = "default_one")]
    pub gate_scale: f32,
    /// Multiplicative velocity scale.
    #[serde(default = "default_one")]
    pub velocity_scale: f32,
    /// Multiplicative envelope attack scale applied by NativeSynth.
    #[serde(default = "default_one")]
    pub attack_scale: f32,
    /// Additive brightness offset (-1.0..=1.0) applied by NativeSynth.
    #[serde(default)]
    pub brightness_offset: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct KeyswitchTiming {
    /// How long before the played note to press the switch.
    pub lead_ms: f32,
    /// How long after the played note starts to keep the switch pressed.
    pub hold_ms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoteTransitionRule {
    pub overlap_ms: f32,
    /// Require the same string when both notes identify their strings.
    #[serde(default)]
    pub same_string: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_interval_semitones: Option<u8>,
    /// Cap the second note's velocity to this fraction of the first note's velocity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub softer_than_source: Option<f32>,
}

const fn default_one() -> f32 {
    1.0
}

impl Default for ArticulationRule {
    fn default() -> Self {
        Self {
            keyswitch_note: None,
            keyswitch_timing: None,
            transition: None,
            cc_overrides: Vec::new(),
            gate_scale: 1.0,
            velocity_scale: 1.0,
            attack_scale: 1.0,
            brightness_offset: 0.0,
        }
    }
}

/// Returns a sensible fallback profile when a track has no explicit `profile_id`.
#[must_use]
pub fn default_profile() -> InstrumentProfile {
    let mut articulations = BTreeMap::new();
    articulations.insert(Articulation::Normal, ArticulationRule::default());
    articulations.insert(
        Articulation::Legato,
        ArticulationRule {
            keyswitch_note: None,
            cc_overrides: vec![(68, 127)],
            gate_scale: 1.03,
            velocity_scale: 0.95,
            attack_scale: 1.25,
            brightness_offset: -0.05,
            ..ArticulationRule::default()
        },
    );
    articulations.insert(
        Articulation::Staccato,
        ArticulationRule {
            keyswitch_note: None,
            cc_overrides: vec![(68, 0)],
            gate_scale: 0.42,
            velocity_scale: 1.08,
            attack_scale: 0.65,
            brightness_offset: 0.14,
            ..ArticulationRule::default()
        },
    );
    articulations.insert(
        Articulation::Spiccato,
        ArticulationRule {
            keyswitch_note: None,
            cc_overrides: Vec::new(),
            gate_scale: 0.30,
            velocity_scale: 1.12,
            attack_scale: 0.55,
            brightness_offset: 0.22,
            ..ArticulationRule::default()
        },
    );
    articulations.insert(
        Articulation::Pizzicato,
        ArticulationRule {
            keyswitch_note: None,
            cc_overrides: Vec::new(),
            gate_scale: 0.35,
            velocity_scale: 1.05,
            attack_scale: 0.50,
            brightness_offset: 0.10,
            ..ArticulationRule::default()
        },
    );
    articulations.insert(
        Articulation::Accent,
        ArticulationRule {
            keyswitch_note: None,
            cc_overrides: Vec::new(),
            gate_scale: 0.95,
            velocity_scale: 1.25,
            attack_scale: 0.70,
            brightness_offset: 0.20,
            ..ArticulationRule::default()
        },
    );

    let mut expression_cc_map = BTreeMap::new();
    expression_cc_map.insert(ExpressionKind::Dynamics, 11);
    expression_cc_map.insert(ExpressionKind::Brightness, 1);
    expression_cc_map.insert(ExpressionKind::Vibrato, 74);

    InstrumentProfile {
        id: "default_native".to_string(),
        name: "Default Native Profile".to_string(),
        default_articulation: Articulation::Normal,
        articulations,
        expression_cc_map,
    }
}
