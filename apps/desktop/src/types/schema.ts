export type TrackId = string;
export type ClipId = string;
export type NoteId = string;
export type DspNodeId = string;
export type ConstraintId = string;
export type SectionId = string;
export type ChordEventId = string;

export type ScaleMode =
  | "major"
  | "minor"
  | "dorian"
  | "phrygian"
  | "lydian"
  | "mixolydian";

export type ChordQuality =
  | "major"
  | "minor"
  | "maj7"
  | "min7"
  | "dom7"
  | "sus2"
  | "sus4"
  | "dim"
  | "aug";

export type TrackKind = "instrument" | "audio" | "bus";

export type NativeSynthPreset =
  | "electric_piano"
  | "warm_pad"
  | "pluck_bass"
  | "drum_kit"
  | "soft_jazz_kit"
  | "acoustic_guitar"
  | "upright_bass"
  | "hammond_organ"
  | "jazz_brass"
  | "blues_guitar"
  | "acoustic_piano"
  | "felt_piano"
  | "solo_cello"
  | "concert_flute"
  | "solo_violin"
  | "orchestral_strings";

export type EqFilterType =
  | "low_shelf"
  | "bell"
  | "high_shelf"
  | "high_pass"
  | "low_pass";

export type Articulation =
  | "normal"
  | "legato"
  | "staccato"
  | "spiccato"
  | "pizzicato"
  | "accent"
  | "hammer_on"
  | "pull_off"
  | "slide"
  | "attack_mute"
  | "palm_mute"
  | "natural_harmonic"
  | "artificial_harmonic"
  | "body_hit"
  | "string_slap"
  | "left_hand_tap";

export type ExpressionKind =
  | "dynamics"
  | "expression"
  | "brightness"
  | "vibrato"
  | "pitch_bend";

export interface BeatRange {
  start_beat: number;
  end_beat: number;
}

export interface TempoPoint {
  beat: number;
  bpm: number;
}

export interface TimeSignaturePoint {
  beat: number;
  numerator: number;
  denominator: number;
}

export interface KeySignature {
  root_pitch_class: number;
  mode: ScaleMode;
}

export interface SectionMarker {
  id: SectionId;
  name: string;
  start_beat: number;
  duration_beats: number;
  color: string;
}

export interface ChordEvent {
  id: ChordEventId;
  start_beat: number;
  duration_beats: number;
  root_pitch_class: number;
  quality: ChordQuality;
  bass_pitch_class: number | null;
  label: string;
}

export type CompositionModel="score"|"linked"|"procedural"|"layered"|"merge";
export type Intent="off"|"context"|"active";
export interface GlobalContext {
  composition?:{model:CompositionModel;intent:Intent;phrases?:Record<string,{origin:string;links?:unknown[];program?:{revision:number;seed:number;source:string};layers?:{name:string;enabled:boolean}[]}>};
  imported_midi_tempo?: { beat: number; micros_per_quarter: number }[];
  sample_rate: number;
  tempo_map: TempoPoint[];
  time_signatures: TimeSignaturePoint[];
  key_signature: KeySignature;
  sections: SectionMarker[];
  chord_track: ChordEvent[];
  loop_region: BeatRange | null;
  project_end_beat?: number | null;
}

export type PluginInstanceId = string;

export interface Vst3PluginConfig {
  instance_id: PluginInstanceId;
  plugin_id: string;
  installation_id: string;
  class_id?: string;
  plugin_name: string;
  vendor?: string;
  is_instrument: boolean;
  reported_latency_samples?: number;
  state_blob?: string | null;
  instrument_selection?: { instrument_id: string; name: string };
}

export interface Vst3PluginDescriptor {
  catalog_id?: string;
  adapter_id?: string;
  adapter_error?: string;
  scan_error?: string;
  can_refresh_sounds?: boolean;
  catalog?: { instruments: number; presets: number; adapter?: string; notice?: string; warning?: string; skipped?: number };
  plugin_id: string;
  plugin_uid: string;
  class_id?: string;
  installation_id?: string;
  name: string;
  vendor: string;
  category: string;
  version: string;
  path: string;
  is_instrument: boolean;
  num_inputs: number;
  num_outputs: number;
}

export interface SoundPage {
  instruments: { id: string; name: string; library?: string }[];
  next_cursor?: string;
  total: number;
  diagnostics?: { message: string }[];
}

export interface SoundScanTask {
  installation_id: string;
  status: "queued" | "running" | "complete" | "failed" | "cancelled";
}

export interface Vst3ScanProgress {
  refresh_only: boolean;
  threads: number;
  sound_tasks?: SoundScanTask[];
  indexed: number;
  index_total: number;
  id: string;
  status: "enumerating" | "scanning" | "cancelling" | "complete" | "cancelled" | "failed";
  total: number;
  items: { path: string; plugins: Vst3PluginDescriptor[]; error?: string }[];
  error?: string;
}

export interface Vst3ParamInfo {
  index: number;
  param_id?: number;
  step_count: number;
  name: string;
  label: string;
  value: number;
  default_value: number;
  is_automatable: boolean;
  text: string;
}

export interface Vst3StatusPayload {
  ok: boolean;
  message: string;
}

export interface Vst3ParameterWriteReceipt extends Vst3StatusPayload {
  committed_version?: ProjectVersion;
  observed_parameter?: Vst3ParamInfo;
}

export type ShortcutPreset = "humhum" | "cubase" | "logic_pro" | "ableton_live" | "fl_studio";
export type ShortcutPlatform = "windows" | "macos";
export interface ShortcutMacro {
  id: string;
  name: string;
  commands: string[];
}
export interface ShortcutProfile {
  platform: ShortcutPlatform;
  preset: ShortcutPreset;
  bindings: Record<string, string[]>;
  macros: ShortcutMacro[];
}

export interface ResourcePaths {
  project_directory: string | null;
  import_directory: string | null;
  profiles_directory: string | null;
  adapter_search_paths: string[];
  vst3_preset_search_paths: string[];
  vst3_search_paths: string[];
  include_default_vst3_paths: boolean;
  skip_instrument_scan?: boolean;
  diffsinger_search_paths: string[];
  include_default_diffsinger_paths: boolean;
}
export interface AppSettings {
  paths: ResourcePaths;
  preferences: AppPreferences;
}
export type Vst3ScanThreads = { mode: "auto" } | { mode: "all" } | { mode: "manual"; threads: number };

export type DuplicatePlacement = "each" | "group" | "end";
export type DuplicateContents = Record<
  "clips" | "source" | "effects" | "mixer" | "routing" | "automation" | "input" | "takes", boolean
>;
export interface DuplicatePreferences {
  contents: DuplicateContents;
  single: Exclude<DuplicatePlacement, "group">;
  multiple: DuplicatePlacement;
  select_copies: boolean;
  show_options: boolean;
}

export interface AppPreferences {
  track_duplication?: DuplicatePreferences;
  network: import("../../agent/protocol.ts").Network;
  revision: number;
  audio: AudioSettings;
  vst3_auto_recover: boolean;
  vst3_progressive_load: boolean;
  vst3_lazy_dormant_load: boolean;
  vst3_scan_threads: Vst3ScanThreads;
  follow_playhead: boolean;
  shortcut_preset: ShortcutPreset;
  shortcut_profiles?: ShortcutProfile[];
  audition_duration_ms: number;
  audition_velocity: number;
  default_arrangement_zoom: number;
  default_piano_roll_zoom: number;
  last_project_path?: string | null;
  recent_project_paths?: string[];
}

export type AudioBackend = "system" | "wasapi_shared" | "wasapi_exclusive" | "asio" | "core_audio" | "headless";
export interface AudioSettings {
  backend: AudioBackend;
  output_device: string | null;
  input_device: string | null;
  midi_device: string | null;
  sample_rate: number | null;
  buffer_size: number | null;
  pdc_enabled: boolean | null;
}
export type AudioInput = { type: "device" } | { type: "mono"; channel: number } | { type: "stereo"; left: number; right: number };
export type TrackInput = { type: "audio"; channels: AudioInput } | { type: "midi"; channel?: number | null };
export interface AudioDeviceInfo { id: string; name: string; channels?: number | null; sample_rates: number[]; buffer_min?: number | null; buffer_max?: number | null }
export interface DeviceCatalog {
  backends: AudioBackend[];
  outputs: AudioDeviceInfo[];
  inputs: AudioDeviceInfo[];
  midi_inputs: { id: string; name: string }[];
}

export type RecordCommand = { type: "status" | "start" | "stop" | "cancel" }
  | { type: "measure_calibration"; reference_clip_id: ClipId; recorded_clip_id: ClipId; range: BeatRange }
  | { type: "set_options"; options: RecordingOptions }
  | { type: "set_calibration"; offset_samples: number }
  | { type: "monitor"; track_id: TrackId; enabled: boolean }
  | { type: "arm"; track_id: TrackId; armed: boolean };
export interface RecordingStatus {
  pending_take?: boolean;
  calibration_measurement?: { sample_rate: number; reference_peak_sample: number; recorded_peak_sample: number;
    measured_delay_samples: number; suggested_offset_samples: number };
  options?: RecordingOptions;
  recording_offset_samples?: number;
  monitored_track_ids?: TrackId[];
  monitoring?: {
    active: boolean; sample_rate: number; queued_frames: number; output_buffer_frames: number;
    graph_latency_samples: number; dropped_audio_frames: number; dropped_midi_events: number;
    underrun_frames: number; input_peaks: { track_id: TrackId; peak: number }[];
  };
  input_error?: string;
  recorded_clips?: { track_id: TrackId; clip_id: ClipId }[];
  armed_track_ids: TrackId[];
  recording: boolean;
  start_beat?: number | null;
  committed_revision?: number | null;
}

export interface AppSettingsSnapshot {
  settings: AppSettings;
  active_config_dir: string;
  default_config_dir: string;
  default_projects_dir: string;
  default_voicebank_dir: string;
  config_override: boolean;
  app_local_config_dir?: string | null;
  cached_vst3_count: number;
  vst3_scan_cores: number | null;
  last_vst3_scan_epoch_secs?: number | null;
}

export interface ConfigMigrationReport {
  snapshot: AppSettingsSnapshot;
  action: "copy" | "adopt";
  message: string;
}

export interface NativeSynthConfig {
  preset: NativeSynthPreset;
  attack_ms: number;
  decay_ms: number;
  sustain: number;
  release_ms: number;
  cutoff_hz: number;
  resonance: number;
  detune_cents: number;
  brightness: number;
}

export type SoundSource =
  | {type:"sampler";zones:SampleZone[]}
  | ({ type: "native_synth" } & NativeSynthConfig)
  | ({ type: "external_vst3" } & Vst3PluginConfig)
  | ({ type: "vocal" } & VocalVoice)
  | { type: "audio_player" }
  | { type: "none" };

export type OutputTarget =
  | { type: "master" }
  | { type: "bus"; bus_id: TrackId };

export interface MixerChannel {
  volume_db: number;
  pan: number;
  mute: boolean;
  solo: boolean;
  output_target: OutputTarget;
}

export interface SendRoute {
  target_bus: TrackId;
  gain_db: number;
  pre_fader: boolean;
}

export interface EqBand {
  enabled: boolean;
  filter_type: EqFilterType;
  freq_hz: number;
  gain_db: number;
  q: number;
}

export interface EqParams {
  bands: [EqBand, EqBand, EqBand, EqBand];
}

export interface CompressorParams {
  threshold_db: number;
  ratio: number;
  attack_ms: number;
  release_ms: number;
  knee_db: number;
  makeup_db: number;
}

export interface LimiterParams {
  ceiling_db: number;
  release_ms: number;
  lookahead_samples: number;
}

export interface GainParams {
  gain_db: number;
  pan: number;
}

export interface ReverbParams {
  room_size: number;
  damping: number;
  wet: number;
  dry: number;
  width: number;
  pre_delay_ms: number;
}

export type DspKind =
  | ({ type: "parametric_eq" } & EqParams)
  | ({ type: "compressor" } & CompressorParams)
  | ({ type: "limiter" } & LimiterParams)
  | ({ type: "gain" } & GainParams)
  | ({ type: "reverb" } & ReverbParams)
  | ({ type: "external_vst3" } & Vst3PluginConfig);

export interface DspSlot {
  id: DspNodeId;
  enabled: boolean;
  kind: DspKind;
}

export interface SemanticNote {
  channel?: number;
  id: NoteId;
  pitch: number;
  start_beat: number;
  duration_beats: number;
  velocity: number;
  articulation: Articulation;
  humanize_offset_ms: number;
  performance?: {
    string?: number;
    fret?: number;
    transition_from?: NoteId;
  };
}

export interface ExpressionPoint {
  beat: number;
  value: number;
}

export interface ExpressionLane {
  kind: ExpressionKind;
  points: ExpressionPoint[];
}

export type MidiChannelEvent = { beat: number; channel: number } & (
  { type: "control_change"; cc: number; value: number } | { type: "pitch_bend"; value: number } |
  { type: "poly_pressure"; key: number; value: number } | { type: "program_change"; program: number } | { type: "channel_pressure"; value: number }
);

export interface SymbolicClip {
  drummer?: DrumRecipe;
  midi_events?: MidiChannelEvent[];
  notes: SemanticNote[];
  expression_lanes: ExpressionLane[];
  vocal?: VocalScore;
}

export interface DrumRecipe {
  settings: {seed:number; density:number; intensity:number; swing:number; fills:boolean};
  locked_pitches?: number[];
  locked_ranges?: BeatRange[];
}

export interface VocalVoice {
  backend: "diffsinger" | "vocal_render";
  voice_id: string;
  language: string;
}
export type VocalParameter = "pitch_cents" | "breathiness_db" | "voicing_db" | "formant_semitones"
  | "pitch_expression" | "speaker_mix" | "pronunciation_speed" | "tension_db" | "energy_db" | "gain_db";
export interface VocalSetup {
  speaker_weights?:Record<string,number>;speaker?:string; blend?:string; vocoder?:string; steps?:number; speedup?:number; prediction_steps?:number; depth_permille?:number;
  score_pitch?:boolean; manual_variance?:boolean; intensity_percent?:number; tone_only?:boolean; split_ms?:number; padding_ms?:number; max_preroll_ms?:number; max_overlap_ms?:number; seed?:number;
}
export interface VocalCapabilities {
  speakers:string[]; vocoders:string[]; pitch:boolean; predicted:VocalParameter[]; pitch_retake:boolean;
  variance_retake:boolean; breath:boolean; prediction_steps:boolean; steps:boolean; speedup:boolean; max_depth_permille?:number; seeded:boolean;
}
export interface VocalRegion {
  start_beat:number; end_beat:number; mode:"offset"|"absolute"|"auto"; parameter:VocalParameter; points:VocalPoint[]; fade_ms?:number; fade_trim_beats?:[number,number];
}
export interface VocalTake { end_note_id:string; seed:number; scope:"pitch"|"variance"|"both" }
export interface VocalTraces { seconds:number[]; predicted:Partial<Record<VocalParameter,number[]>>; target:Partial<Record<VocalParameter,number[]>> }
export interface VocalVibrato { attack_ms?:number; release_ms?:number; phase_deg?:number; asymmetry?:number; link_percent?:number; replace_pitch?:boolean; rate_hz: number; depth_cents: number; delay_ms: number }
export interface VocalPoint { beat: number; value: number }
export interface VocalPhoneme { duration_percent?:number; symbol: string; start_ms: number | null }
export interface VocalSyllable {
  note_ids: NoteId[];
  text: string;
  language?: string;
  pronunciation?: string;
  phonemes?: VocalPhoneme[];
  pronunciation_locked?: boolean;
}
export interface VocalScore {
  tuning?:{setup:VocalSetup; regions:VocalRegion[]; breaths:Record<string,number>;takes:Record<string,VocalTake>};
  syllables?: VocalSyllable[];
  curves?: Partial<Record<VocalParameter, VocalPoint[]>>;
  vibrato?: Record<NoteId, VocalVibrato>;
}
export type VocalEdit =
  | {type:"paint";region:VocalRegion}
  | {type:"set_setup";setup:VocalSetup}
  | {type:"set_breath";note_id:string;duration_ms:number}
  | {type:"set_take";note_id:string;take:VocalTake|null}
  | { type: "set_syllable"; syllable: VocalSyllable }
  | { type: "delete_syllable"; first_note_id: NoteId }
  | { type: "set_curve"; parameter: VocalParameter; points: VocalPoint[] }
  | { type: "set_vibrato"; note_id: NoteId; value: VocalVibrato | null };
export interface VocalVoiceInfo { capabilities?:VocalCapabilities; voice: VocalVoice; name: string; voice_type?: VocalVoiceType | null; supported_languages: string[]; languages: { code: string; has_dictionary: boolean }[]; parameters: VocalParameter[]; path?: string }

export interface VocalRenderSummary { total: number; ready: number; failed: number; pending: number }
export type VocalVoiceType = "female" | "male" | "androgynous" | "variable";

export interface VocalCatalogItem {
  id: string;
  name: string;
  voice_type?: VocalVoiceType;
  languages: string[];
  recorded_languages?: string[];
  monolingual: boolean;
  installed: boolean;
  release_url: string;
  terms_url?: string;
  voice?: VocalVoice;
}

export interface VocalPronunciationInput { text: string; language?: string; pronunciation?: string; phonemes?: string[] }
export interface VocalPronunciationCheck { index: number; text: string; phonemes?: string[]; error?: string }
export interface VocalPhrase {
  phrase_id?: string;
  start_beat?: number;
  end_beat?: number;
  status: "queued" | "rendering" | "ready" | "failed";
  error?: string;
  measurements?: { pronunciations?:{first_note_id:string;phonemes:VocalPhoneme[]}[]; peak: number; rms: number; samples: number; sample_rate: number };
}
export type VocalAction =
  | {type:"traces"; track_id:TrackId;clip_id:ClipId; query:{phrase_id:string;parameter?:VocalParameter;max_points?:number;start_seconds?:number;end_seconds?:number}}
  | { type: "list_voices" }
  | { type: "voice_catalog"; language?: string; voice_type?: VocalVoiceType; monolingual?: boolean }
  | { type: "check_pronunciation"; voice: VocalVoice; units: VocalPronunciationInput[] }
  | { type: "inspect" | "render"; track_id: TrackId; clip_id: ClipId }
  | { type: "read_audio"; candidate?:{note_id:string;take:VocalTake|null};track_id: TrackId; clip_id: ClipId; phrase_id: string; offset_seconds?: number };
export interface VocalResponse {
  traces?:VocalTraces;
  render_summary?: VocalRenderSummary;
  pronunciation_summary?: { total: number; failed: number };
  units?: VocalPronunciationCheck[];
  voices?: VocalVoiceInfo[];
  catalog?: VocalCatalogItem[];
  phrases?: VocalPhrase[];
  audio_base64?: string;
}

export interface AudioClip {
  generation?:import("../../agent/protocol").AudioGeneration;
  warp?: AudioWarp;
  file_path: string;
  trim_start_sec: number;
  gain_db: number;
  fade_in_ms: number;
  fade_out_ms: number;
  source_window?: { original_trim_sec: number; leading_sec: number; trailing_sec: number; fade_in_elapsed_sec?: number };
}

export interface AudioWarp {source_rate:number;semitones:number;offset_beats:number;anchors:{frame:number;beat:number}[]}
export interface SampleZone {id:string;file_path:string;root:number;low:number;high:number;min_velocity:number;max_velocity:number;
  start_frame:number;end_frame:number|null;mode:"one_shot"|"gate"|"loop"}

export type AudioEventChanges = Partial<Record<"left_beat" | "right_beat" | "source_start_sec" | "gain_db" | "fade_in_ms" | "fade_out_ms", number>>;
export type AudioMediaQuery = { type: "fingerprint"; clip_id: ClipId }
  | { type: "list"; cursor?: number; limit?: number }
  | { type: "missing_in_package"; package_path: string }
  | { type: "waveform"; clip_id: ClipId; start_frame?: number; frame_count?: number; bins?: number };
export interface MediaSource {
  source_path: string; references: { track_id: TrackId; clip_id: ClipId }[];
  sample_rate?: number; frames?: number; channels?: number; error?: string;
}
export type AudioMediaReport = { type: "fingerprint"; clip_id: ClipId; bytes: number; sha256: string }
  | { type: "list"; sources: MediaSource[]; next_cursor: number | null }
  | { type: "missing_in_package"; assets: {relative_path: string; clip_name: string; sha256?: string}[] }
  | { type: "waveform"; clip_id: ClipId; sample_rate: number; source_frames: number; start_frame: number; frame_count: number; extrema: [number, number][] };

export type ClipContent =
  | ({ type: "symbolic" } & SymbolicClip)
  | ({ type: "audio" } & AudioClip);

export interface Clip {
  id: ClipId;
  name: string;
  start_beat: number;
  duration_beats: number;
  muted?: boolean;
  content: ClipContent;
}

export type TrackColorMode = "instrument" | "order" | "manual";

export interface Track {
  id: TrackId;
  input?: TrackInput | null;
  name: string;
  color: string;
  color_mode?: TrackColorMode;
  kind: TrackKind;
  source: SoundSource;
  profile_id: string | null;
  mixer: MixerChannel;
  sends: SendRoute[];
  dsp_chain: DspSlot[];
  clips: Clip[];
}

export interface MasterBus {
  volume_db: number;
  dsp_chain: DspSlot[];
}

export type CrossTrackConstraint =
  | {
      type: "bass_follow_chord_root";
      id: ConstraintId;
      track_id: TrackId;
      octave: number;
      rhythm_step_beats: number;
    }
  | {
      type: "register_avoidance";
      id: ConstraintId;
      target_track_id: TrackId;
      reference_track_id: TrackId;
      min_semitone_gap: number;
    };

export type AudioRoute =
  | { type: "plugin_output"; instance_id: string; bus_index: number; target_bus: TrackId }
  | { type: "sidechain"; source_track: TrackId; instance_id: string; bus_index: number; pre_fader: boolean; gain_db: number }
  | { type: "cue"; source_track: TrackId; output_pair: number; pre_fader: boolean; gain_db: number };
export interface PluginBus { index: number; name: string; channels: number; enabled: boolean }
export interface RoutingPlugin { instance_id: string; inputs: PluginBus[]; outputs: PluginBus[] }
export interface RoutingPage { plugins: RoutingPlugin[]; routes: AudioRoute[]; next_cursor?: string; max_output_pair: number }
export interface MonitorPath {
  input_available: boolean;
  track_audible: boolean;
  sample_rate: number;
  graph_latency_samples: number;
  stages: {
    node_id: string;
    kind: "audio_input" | "instrument" | "vst3_instrument" | "vst3_effect" | "equalizer" | "compressor" | "limiter"
      | "gain" | "fader" | "send" | "reverb" | "delay_compensation" | "plugin_aux_output" | "bus" | "master";
    name?: string;
    owner?: string;
    plugin?: string;
    plugin_stats?: { reported_latency_samples: number; missed_blocks: number; late_blocks: number; worker_faults: number };
    latency_samples: number;
    cumulative_latency_samples: number;
    cue_output_pair?: number;
    inputs?: { from: string; input_bus: number; gain_l: number; gain_r: number }[];
  }[];
}

export type AutomationMode = "read"|"touch"|"latch"|"write";
export type AutomationGesture = {action:"status"}|{action:"arm";mode:AutomationMode;track_id?:string;target:AutomationTarget;initial_value:number}
  |{action:"touch"|"move";pass_id:string;value:number}|{action:"release"|"finish"|"cancel";pass_id:string};
export type AutomationPass = {mode:AutomationMode;pass_id?:string;track_id?:string;target?:AutomationTarget;writing?:boolean;value?:number};

export interface FreezePort {bus_index:number;instance_id?:string}
export interface FreezeStatus {
  track_id: string;
  routed: FreezePort[];
  ports: { bus_index:number; instance_id?:string; sample_rate:number; frames:number; stale:boolean }[];
}

export interface ProjectState {
  audio_routes?: AudioRoute[];
  take_groups?: TakeGroup[];
  schema_version: number;
  id: string;
  name: string;
  global: GlobalContext;
  master: MasterBus;
  tracks: Track[];
  constraints: CrossTrackConstraint[];
  automation?: AutomationLane[];
}

export interface RecordingOptions {
  count_in_bars: number;
  preroll_beats: number;
  punch: BeatRange | null;
  cycle: BeatRange | null;
}
export interface TakeSelection { take_id: ClipId; range: BeatRange; crossfade_ms: number }
export interface TakeGroup { id: ClipId; track_id: TrackId; takes: Clip[]; comp: { clip_id: ClipId; children?: ClipId[]; selection: TakeSelection }[] }
export type RangeAudition = { range: BeatRange; include_audio: boolean;
  source: { type: "mix" } | { type: "take" | "comp"; group_id: ClipId; take_id?: ClipId; solo?: boolean }
    | { type: "history"; target: { type: "commit"; hash: string } | { type: "checkpoint"; name: string } } };

export type AutomationTarget = { type: "volume" | "pan" | "low_pass" }
  | { type: "reverb_send"; bus_id: TrackId }
  | { type: "vst3_parameter"; instance_id: PluginInstanceId; param_id: number };
export interface AutomationPoint { beat: number; value: number; interpolation?: "linear" | "hold" }
export interface AutomationLane {
  track_id?: TrackId | null;
  target: AutomationTarget;
  points: AutomationPoint[];
}

export interface InstrumentProfile {
  id: string;
  name: string;
  default_articulation: Articulation;
  articulations?: Partial<Record<Articulation, {
    keyswitch_note?: number | null;
    cc_overrides?: [number, number][];
  }>>;
}

export type Command =
  | {type:"start_composition";model:CompositionModel;intent:Intent}
  | {type:"set_audio_warp";track_id:string;clip_id:string;warp:AudioWarp|null;duration_beats?:number}
  | { type: "edit_audio_route"; route: AudioRoute; enabled: boolean }
  | { type: "edit_take_comp"; operation_id: ClipId; edit: { group_id: ClipId; action: "select"; selection: TakeSelection } }
  | { type: "edit_audio_event"; track_id: TrackId; clip_id: ClipId; changes: AudioEventChanges }
  | { type: "crossfade_events"; track_id: TrackId; left_clip_id: ClipId; right_clip_id: ClipId }
  | { type: "edit_timeline_range"; operation_id: ClipId; edit: { track_ids: TrackId[]; range: BeatRange; operation: { action: "delete" } | { action: "copy_to" | "move_to"; destination_beat: number } } }
  | { type: "relink_audio_media"; track_id: TrackId; clip_id: ClipId; replacement_path: string }
  | { type: "set_track_input"; track_id: TrackId; input: TrackInput | null }
  | { type: "set_project_meta"; name: string }
  | { type: "apply_vocal_edits"; track_id: TrackId; clip_id: ClipId; edits: VocalEdit[] }
  | { type: "import_midi_tempo"; events: { beat: number; micros_per_quarter: number }[] }
  | { type: "set_tempo"; tempo_map: TempoPoint[] }
  | { type: "set_time_signature"; time_signatures: TimeSignaturePoint[] }
  | { type: "set_key_signature"; key_signature: KeySignature }
  | { type: "set_loop_region"; loop_region: BeatRange | null }
  | { type: "set_project_end"; project_end_beat: number | null }
  | { type: "upsert_section"; section: SectionMarker }
  | { type: "delete_section"; section_id: SectionId }
  | { type: "upsert_chord"; chord: ChordEvent }
  | { type: "delete_chord"; chord_id: ChordEventId }
  | {
      type: "add_track";
      track_id: TrackId;
      name: string;
      color: string | null;
      kind: TrackKind;
      source: SoundSource;
      profile_id: string | null;
    }
  | { type: "update_track_meta"; track_id: TrackId; name: string | null; color: string | null }
  | { type: "duplicate_tracks"; operation_id: TrackId; edit: {
      track_ids: TrackId[]; placement: DuplicatePlacement; copies: number; contents: DuplicateContents; label: "zh" | "copy";
    } }
  | { type: "assign_track_colors"; track_ids: TrackId[]; by_order: boolean; preserve_manual: boolean }
  | { type: "update_track_mixer"; track_id: TrackId; mixer: MixerChannel }
  | { type: "update_master_bus"; volume_db: number | null; dsp_chain: DspSlot[] | null }
  | { type: "set_track_source"; track_id: TrackId; source: SoundSource }
  | { type: "set_track_profile"; track_id: TrackId; profile_id: string | null }
  | { type: "set_track_sends"; track_id: TrackId; sends: SendRoute[] }
  | { type: "delete_track"; track_id: TrackId }
  | { type: "insert_dsp_slot"; track_id: TrackId; index: number | null; slot: DspSlot }
  | { type: "update_dsp_slot"; track_id: TrackId; slot: DspSlot }
  | { type: "remove_dsp_slot"; track_id: TrackId; node_id: DspNodeId }
  | { type: "reorder_dsp_chain"; track_id: TrackId; ordered_node_ids: DspNodeId[] }
  | { type: "add_clip"; track_id: TrackId; clip: Clip }
  | {
      type: "move_resize_clip";
      track_id: TrackId;
      clip_id: ClipId;
      start_beat: number;
      duration_beats: number;
    }
  | { type: "transfer_clip"; track_id: TrackId; clip_id: ClipId; target_track_id: TrackId; start_beat: number }
  | { type: "rename_clip"; track_id: TrackId; clip_id: ClipId; name: string }
  | { type: "set_clip_muted"; track_id: TrackId; clip_id: ClipId; muted: boolean }
  | { type: "split_clip"; track_id: TrackId; clip_id: ClipId; split_beat: number; right_clip_id: ClipId }
  | { type: "delete_clip"; track_id: TrackId; clip_id: ClipId }
  | { type: "upsert_notes"; track_id: TrackId; clip_id: ClipId; notes: SemanticNote[] }
  | { type: "patch_notes"; track_id: TrackId; clip_id: ClipId; patches: { note_id: NoteId; pitch?: number; start_beat?: number; duration_beats?: number; velocity?: number }[] }
  | { type: "delete_notes"; track_id: TrackId; clip_id: ClipId; note_ids: NoteId[] }
  | { type: "set_expression_lane"; track_id: TrackId; clip_id: ClipId; lane: ExpressionLane }
  | { type: "edit_midi_events"; track_id: TrackId; clip_id: ClipId; action: "replace_range"; range: BeatRange; events: MidiChannelEvent[] }
  | { type: "upsert_constraint"; constraint: CrossTrackConstraint }
  | { type: "delete_constraint"; constraint_id: ConstraintId }
  | { type: "set_automation_lane"; lane: AutomationLane }
  | {
      type: "update_vst3_state_blob";
      instance_id: PluginInstanceId;
      state_blob: string;
      reported_latency_samples: number;
    }
  | { type: "batch"; commands: Command[] };

export type BranchCommand =
  | { type: "create"; name: string; from?: { type: "branch" | "checkpoint"; name: string } | { type: "commit"; hash: string }; switch_to: boolean }
  | { type: "switch"; name: string }
  | { type: "merge"; source_branch: string }
  | { type: "replace"; source_branch: string }
  | { type: "delete"; name: string };

export type TransportCommand =
  | { type: "play" }
  | { type: "pause" }
  | { type: "stop" }
  | { type: "seek"; beat: number }
  | { type: "set_loop"; enabled: boolean; range: BeatRange | null }
  | { type:"set_monitor";session_id:string;track_id:string|null;mute:boolean;solo:boolean }
  | { type: "set_metronome"; enabled: boolean }
  | { type: "test_tone"; duration_ms: number }
  | { type: "panic" }
  | {
      type: "audition_note";
      track_id: TrackId;
      pitch: number;
      velocity: number;
      duration_ms: number;
    };

export interface StateDiffEvent {
  kind: string;
  summary: string;
  affected_track_id?: TrackId | null;
  affected_clip_id?: ClipId | null;
}

export interface SpectrumBand {
  center_hz: number;
  magnitude_db: number;
}

export interface TrackTelemetry {
  track_id: TrackId;
  track_name: string;
  peak_dbfs: number;
  rms_dbfs: number;
  integrated_lufs: number;
  dominant_freq_hz: number;
}

export interface MaskingHotspot {
  track_a_id: TrackId;
  track_a_name: string;
  track_b_id: TrackId;
  track_b_name: string;
  freq_low_hz: number;
  freq_high_hz: number;
  severity: number;
  suggestion: string;
}

export interface AudioTelemetry {
  skipped_plugins?: string[];
  duration_sec: number;
  sample_rate: number;
  peak_dbfs: number;
  true_peak_dbtp: number;
  integrated_lufs: number;
  short_term_lufs_max: number;
  dynamic_range_lu: number;
  stereo_correlation: number | null;
  spectrum_bands: SpectrumBand[];
  track_metrics: TrackTelemetry[];
  masking_hotspots: MaskingHotspot[];
  waveform_peaks?: number[];
}

export interface ProjectVersion {
  session_id: string;
  branch: string;
  revision: number;
  sequence: number;
  head_commit?: string;
}

export type HistoryTarget = { type: "commit"; hash: string } | { type: "checkpoint"; name: string };

export interface CommitSummary {
  hash: string;
  parents: string[];
  summary: string;
}

export interface ProjectHistory {
  active_branch: string;
  head: string;
  branches: { name: string; head: string }[];
  checkpoints: { name: string; commit: string; description?: string }[];
  commits: CommitSummary[];
  recent_moves: { revision: number; branch: string; from: string; to: string; kind: string }[];
  next_cursor: string | null;
}

export interface HistoryComparison {
  from: string;
  to: string;
  changed_project_fields: string[];
  added_tracks: { id: TrackId; name: string }[];
  removed_tracks: { id: TrackId; name: string }[];
  modified_tracks: { id: TrackId; name: string }[];
}

export interface HeadMoveReview {
  movement: { branch: string; from: string; to: string; relation: "same" | "backward" | "fast_forward" | "diverged" };
  version: ProjectVersion;
}

export interface HistoryAudition {
  target: HistoryTarget;
  range: BeatRange;
}

export type HistoryOperation =
  | { type: "list"; args: { limit?: number; cursor?: string; branch?: string } }
  | { type: "compare"; args: { from: HistoryTarget; to?: HistoryTarget } }
  | { type: "checkpoint"; args: { name: string; description?: string; target?: HistoryTarget } }
  | { type: "inspect_move" | "move"; args: { target: HistoryTarget } };

export type DawProjectOperation =
  | { operation: "preflight"; source_path: string }
  | { operation: "confirm_import"; preparation_id: string; destination_path: string }
  | { operation: "discard_import"; preparation_id: string }
  | { operation: "export"; destination_path: string }
  | { operation: "reconnect_vst3"; instance_id: PluginInstanceId; installation_id: string };

export interface DawProjectReceipt {
  preparation_id: string | null;
  destination_path: string | null;
  report: {
    name: string;
    tracks: number;
    clips: number;
    automation_lanes: number;
    vst3_devices: number;
    issues: { object: string; feature: string; detail: string }[];
  };
}

export interface ImportMediaArgs {
  paths: string[];
  start_beat: number;
  target_track_id?: TrackId;
}

export type ExportFormat = "wav24" | "wav32_float" | "flac";
export interface ExportAudioArgs {
  path: string;
  format: ExportFormat;
  sample_rate: number;
  target_lufs: number | null;
  stems: boolean;
  range: BeatRange | null;
}

export interface ExportAudioResult {
  path: string;
  stems: string[];
  telemetry: AudioTelemetry;
  target_lufs?: number;
  peak_limited?: boolean;
  normalization_gain_db: number;
  render_ms: number;
}

export interface TrackIssue {
  track_id?: TrackId;
  code: string;
  label: string;
  message: string;
}

export interface DecodedStateResponse {
  revision: number;
  active_branch: string;
  branches: string[];
  state: ProjectState;
  can_undo: boolean;
  can_redo: boolean;
  pdc_samples: number;
  track_issues?: TrackIssue[];
  project_version?: ProjectVersion | null;
}

export interface DecodedCommandReply extends DecodedStateResponse {
  warnings?: string[];
  diffs: StateDiffEvent[];
}

export type LiveParamCommand =
  | { type: "set_track_volume"; track_id: TrackId; volume_db: number }
  | { type: "set_track_pan"; track_id: TrackId; pan: number }
  | { type: "set_master_volume"; volume_db: number }
  | { type: "set_eq"; node_id: DspNodeId; params: EqParams }
  | { type: "set_compressor"; node_id: DspNodeId; params: CompressorParams }
  | { type: "set_limiter"; node_id: DspNodeId; ceiling_db: number; release_ms: number }
  | { type: "set_reverb"; node_id: DspNodeId; params: ReverbParams }
  | { type: "clear_track"; track_id: TrackId }
  | { type: "clear_master" }
  | { type: "clear_dsp"; node_id: DspNodeId }
  | { type: "clear_all" };

export interface PluginHydrationStatus {
  completed: number;
  total: number;
  active_plugin?: string | null;
}

export type StatePatch =
  | { kind: "full_snapshot"; state: ProjectState }
  | { kind: "runtime_status"; plugin_hydration?: PluginHydrationStatus | null }
  | { kind: "track_mixer"; track_id: TrackId; mixer: MixerChannel }
  | { kind: "track_meta"; track_id: TrackId; name: string; color: string; color_mode?: TrackColorMode }
  | { kind: "track_dsp"; track_id: TrackId; dsp_chain: DspSlot[] }
  | { kind: "master_bus"; master: MasterBus }
  | { kind: "clip_upsert"; track_id: TrackId; clip: Clip }
  | { kind: "clip_remove"; track_id: TrackId; clip_id: ClipId }
  | { kind: "clip_transfer"; from_track_id: TrackId; to_track_id: TrackId; clip: Clip }
  | { kind: "global"; global: GlobalContext }
  | { kind: "automation"; automation: AutomationLane[] };

export interface DecodedPatchReply extends Omit<DecodedCommandReply, "state"> {
  patch: StatePatch;
}

export interface TrackMetaView {
  id: TrackId;
  name: string;
  color: string;
  color_mode?: TrackColorMode;
  kind: TrackKind;
  source: SoundSource;
  profile_id: string | null;
  input?: TrackInput | null;
  sends: SendRoute[];
}

export type ProjectLoadStage =
  | { type: "reading_project" | "waiting_for_engine" | "compiling_playback" | "preparing_media" | "activating_project" }
  | { type: "restoring_history" | "preparing_plugins"; completed: number; total: number };

export interface ProjectLoadProgress {
  elapsed_ms: number;
  stage: ProjectLoadStage;
}

export interface DecodedRenderReply {
  telemetry: AudioTelemetry;
  wav_path: string | null;
  render_ms: number;
  excerpt_tempo_changed?: boolean;
}

export interface DaemonStatus {
  starting?: boolean;
  startup?: { project?: string | null; progress: ProjectLoadProgress } | null;
  elapsed_seconds?: number;
  restart_available?: boolean;
  skipped_plugins?: string[];
  connected: boolean;
  addr: string;
  version: string;
  pid: number;
  audio_device: string;
  headless: boolean;
  sample_rate: number;
  buffer_frames?: number;
  spawned_by_desktop: boolean;
  error: string | null;
}

export interface TrackMeterPayload {
  track_id: string;
  peak_l: number;
  peak_r: number;
  rms_l: number;
  rms_r: number;
  lufs_m: number;
  gain_reduction_db: number;
}

export interface TelemetryPayload {
  playhead_beat: number;
  playhead_sec: number;
  is_playing: boolean;
  loop_enabled: boolean;
  metronome_enabled: boolean;
  master_peak_l: number;
  master_peak_r: number;
  master_rms_l: number;
  master_rms_r: number;
  master_lufs_m: number;
  stereo_correlation: number;
  cpu_load: number;
  xrun_count: number;
  fft_bands_db: number[];
  stereo_scope_lr?: number[];
  tracks: TrackMeterPayload[];
}

export interface StateUpdatePayload {
  revision: number;
  active_branch: string;
  branches: string[];
  diffs: StateDiffEvent[];
  state: ProjectState | null;
  patch?: StatePatch;
  can_undo: boolean;
  can_redo: boolean;
  pdc_samples: number;
  track_issues?: TrackIssue[];
  summary: string;
  project_version?: ProjectVersion | null;
  call_id?: string;
}

export interface TransportReplyPayload {
  is_playing: boolean;
  playhead_beat: number;
  loop_enabled: boolean;
  metronome_enabled: boolean;
}

export const PRESET_DEFAULTS: Record<NativeSynthPreset, NativeSynthConfig> = {
  electric_piano: {
    preset: "electric_piano",
    attack_ms: 4,
    decay_ms: 420,
    sustain: 0.32,
    release_ms: 260,
    cutoff_hz: 6200,
    resonance: 0.15,
    detune_cents: 4,
    brightness: 0.62,
  },
  warm_pad: {
    preset: "warm_pad",
    attack_ms: 240,
    decay_ms: 600,
    sustain: 0.78,
    release_ms: 680,
    cutoff_hz: 2400,
    resonance: 0.25,
    detune_cents: 12,
    brightness: 0.45,
  },
  pluck_bass: {
    preset: "pluck_bass",
    attack_ms: 2,
    decay_ms: 260,
    sustain: 0.25,
    release_ms: 140,
    cutoff_hz: 1800,
    resonance: 0.3,
    detune_cents: 2,
    brightness: 0.58,
  },
  soft_jazz_kit: {
    preset: "soft_jazz_kit",
    attack_ms: 1,
    decay_ms: 240,
    sustain: 0,
    release_ms: 110,
    cutoff_hz: 9300,
    resonance: 0.15,
    detune_cents: 0,
    brightness: 0.43,
  },
  acoustic_guitar: {
    preset: "acoustic_guitar",
    attack_ms: 3,
    decay_ms: 560,
    sustain: 0.32,
    release_ms: 270,
    cutoff_hz: 5500,
    resonance: 0.28,
    detune_cents: 1.8,
    brightness: 0.63,
  },
  drum_kit: {
    preset: "drum_kit",
    attack_ms: 1,
    decay_ms: 180,
    sustain: 0.0,
    release_ms: 80,
    cutoff_hz: 12000,
    resonance: 0.1,
    detune_cents: 0,
    brightness: 0.7,
  },
  upright_bass: {
    preset: "upright_bass",
    attack_ms: 6,
    decay_ms: 360,
    sustain: 0.28,
    release_ms: 180,
    cutoff_hz: 950,
    resonance: 0.22,
    detune_cents: 1.5,
    brightness: 0.42,
  },
  hammond_organ: {
    preset: "hammond_organ",
    attack_ms: 3,
    decay_ms: 140,
    sustain: 0.88,
    release_ms: 95,
    cutoff_hz: 5200,
    resonance: 0.12,
    detune_cents: 6,
    brightness: 0.65,
  },
  jazz_brass: {
    preset: "jazz_brass",
    attack_ms: 38,
    decay_ms: 280,
    sustain: 0.74,
    release_ms: 190,
    cutoff_hz: 3600,
    resonance: 0.22,
    detune_cents: 7,
    brightness: 0.62,
  },
  blues_guitar: {
    preset: "blues_guitar",
    attack_ms: 3,
    decay_ms: 480,
    sustain: 0.36,
    release_ms: 210,
    cutoff_hz: 3200,
    resonance: 0.18,
    detune_cents: 3,
    brightness: 0.64,
  },
  acoustic_piano: {
    preset: "acoustic_piano",
    attack_ms: 3,
    decay_ms: 2100,
    sustain: 0.04,
    release_ms: 520,
    cutoff_hz: 4600,
    resonance: 0.08,
    detune_cents: 1.4,
    brightness: 0.55,
  },
  felt_piano: {
    preset: "felt_piano",
    attack_ms: 5.5,
    decay_ms: 1850,
    sustain: 0.035,
    release_ms: 610,
    cutoff_hz: 2750,
    resonance: 0.065,
    detune_cents: 1.1,
    brightness: 0.32,
  },
  solo_cello: {
    preset: "solo_cello",
    attack_ms: 68,
    decay_ms: 260,
    sustain: 0.84,
    release_ms: 240,
    cutoff_hz: 2100,
    resonance: 0.24,
    detune_cents: 3.5,
    brightness: 0.54,
  },
  concert_flute: {
    preset: "concert_flute",
    attack_ms: 52,
    decay_ms: 180,
    sustain: 0.86,
    release_ms: 190,
    cutoff_hz: 4800,
    resonance: 0.14,
    detune_cents: 1.8,
    brightness: 0.62,
  },
  solo_violin: {
    preset: "solo_violin",
    attack_ms: 58,
    decay_ms: 220,
    sustain: 0.85,
    release_ms: 220,
    cutoff_hz: 3800,
    resonance: 0.22,
    detune_cents: 4,
    brightness: 0.64,
  },
  orchestral_strings: {
    preset: "orchestral_strings",
    attack_ms: 210,
    decay_ms: 520,
    sustain: 0.86,
    release_ms: 620,
    cutoff_hz: 2900,
    resonance: 0.16,
    detune_cents: 10.5,
    brightness: 0.48,
  },
};

export const PRESET_LABELS: Record<NativeSynthPreset, string> = {
  electric_piano: "EPiano",
  warm_pad: "WarmPad",
  pluck_bass: "Electric Bass",
  drum_kit: "Studio Acoustic Kit",
  soft_jazz_kit: "Soft Jazz Kit",
  acoustic_guitar: "Acoustic Guitar",
  upright_bass: "UprightBass",
  hammond_organ: "HammondB3",
  jazz_brass: "JazzBrass",
  blues_guitar: "Blues Electric Guitar",
  acoustic_piano: "Studio Grand",
  felt_piano: "Felt Piano",
  solo_cello: "SoloCello",
  concert_flute: "Flute",
  solo_violin: "SoloViolin",
  orchestral_strings: "Strings",
};

export function isDrumPreset(preset: NativeSynthPreset) {
  return preset === "drum_kit" || preset === "soft_jazz_kit";
}

export const GM_DRUM_NAMES: Record<number, string> = {
  35: "Kick2",
  36: "Kick",
  37: "Rim",
  38: "Snare",
  39: "Clap",
  40: "Snare2",
  41: "LTom",
  42: "CHat",
  43: "FTom",
  44: "PedHat",
  45: "MTom",
  46: "OHat",
  47: "MidTom",
  48: "HTom",
  49: "Crash",
  50: "HighTom",
  51: "Ride",
  52: "China",
  53: "RideBell",
  54: "Tamb",
  55: "Splash",
  56: "Cowbell",
  57: "Crash2",
  58: "Vibra",
  59: "Ride2",
};

export function newUuid(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (ch) => {
    const r = (Math.random() * 16) | 0;
    const v = ch === "x" ? r : (r & 0x3) | 0x8;
    return v.toString(16);
  });
}

export const PITCH_CLASS_NAMES = [
  "C",
  "C#",
  "D",
  "Eb",
  "E",
  "F",
  "F#",
  "G",
  "Ab",
  "A",
  "Bb",
  "B",
];

export function midiToNoteName(pitch: number): string {
  const pc = PITCH_CLASS_NAMES[((pitch % 12) + 12) % 12];
  const octave = Math.floor(pitch / 12) - 1;
  return `${pc}${octave}`;
}

function normalizeVst3Config(cfg: Vst3PluginConfig): Vst3PluginConfig {
  return {
    ...cfg,
    vendor: cfg.vendor ?? "",
    reported_latency_samples: cfg.reported_latency_samples ?? 0,
    state_blob: cfg.state_blob ?? null,
  };
}

export function normalizeSoundSource(src: SoundSource): SoundSource {
  if (src.type === "external_vst3") {
    return {
      ...normalizeVst3Config(src),
      type: "external_vst3",
    };
  }
  return src;
}

export function normalizeDspChain(chain?: DspSlot[]): DspSlot[] {
  return (chain ?? []).map((slot) =>
    slot.kind.type === "external_vst3"
      ? {
          ...slot,
          kind: {
            ...normalizeVst3Config(slot.kind),
            type: "external_vst3" as const,
          },
        }
      : slot
  );
}

export function normalizeClip(clip: Clip): Clip {
  if (clip.content.type === "symbolic") {
    return {
      ...clip,
      content: {
        ...clip.content,
        notes: (clip.content.notes ?? []).map((n) => ({
          ...n,
          articulation: n.articulation ?? "normal",
          humanize_offset_ms: n.humanize_offset_ms ?? 0,
        })),
        expression_lanes: clip.content.expression_lanes ?? [],
      },
    };
  }
  return clip;
}

/**
 * Hydrates fields omitted by Rust `#[serde(default, skip_serializing_if = ...)]`
 * back to the full TypeScript `ProjectState` contract.
 */
export function normalizeProjectState(raw: ProjectState): ProjectState {
  return {
    ...raw,
    global: {
      ...raw.global,
      tempo_map: raw.global?.tempo_map ?? [],
      time_signatures: raw.global?.time_signatures ?? [],
      sections: raw.global?.sections ?? [],
      chord_track: (raw.global?.chord_track ?? []).map((c) => ({
        ...c,
        bass_pitch_class: c.bass_pitch_class ?? null,
      })),
      loop_region: raw.global?.loop_region ?? null,
      project_end_beat: raw.global?.project_end_beat ?? null,
    },
    master: {
      ...raw.master,
      dsp_chain: normalizeDspChain(raw.master?.dsp_chain),
    },
    tracks: (raw.tracks ?? []).map((t) => ({
      ...t,
      profile_id: t.profile_id ?? null,
      sends: t.sends ?? [],
      dsp_chain: normalizeDspChain(t.dsp_chain),
      source: normalizeSoundSource(t.source),
      clips: (t.clips ?? []).map(normalizeClip),
    })),
    constraints: raw.constraints ?? [],
  };
}

export interface ProjectSettings {
  revision: number;
  export: Pick<ExportAudioArgs, "format" | "stems" | "sample_rate">;
  view: { scroll_beat: number; scroll_y: number; arrangement_zoom: number | null; track_header_width?: number | null; track_height?: number | null; track_heights?: Record<string, number>; overview_height?: number | null; piano_roll_zoom: number | null; collapsed_tracks: string[] };
}
export interface ProjectSaveStatus {
  instance_id: string;
  sequence: number;
  dirty: boolean;
}

export interface ActiveProject {
  instance_id: string;
  root: string;
  name: string;
  settings: ProjectSettings;
  dirty: boolean;
}
export interface WorkspaceSnapshot {
  active: ActiveProject | null;
  startup_error: string | null;
}
export interface SaveAsOptions {
  excludeSessions: boolean;
  includeExports: boolean;
}
