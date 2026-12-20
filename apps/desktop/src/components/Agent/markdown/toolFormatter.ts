import { tr, type MessageKey } from "../../../i18n/index.ts";
import { PRESET_LABELS, type NativeSynthPreset, type VocalRenderSummary } from "../../../types/schema.ts";
import type { Trace } from "../agentStore";
import { actionLabel, listeningLabel } from "../receipt.ts";

export type ToolCategory =
  | "read"
  | "search"
  | "edit"
  | "notes"
  | "mix"
  | "plugin"
  | "vocal"
  | "history"
  | "audio"
  | "chart"
  | "system";

interface ToolSpecMeta {
  category: ToolCategory;
  active: MessageKey;
  past: MessageKey;
  noun: MessageKey;
}

const TOOL_CATALOG: Record<string, ToolSpecMeta> = {
  execute_script: { category:"system",active: "tools.runScriptActive",past: "tools.runScriptDone",noun: "common.script" },
  inspect_api: { category:"read",active: "tools.apiActive",past: "tools.apiDone",noun: "tools.api" },
  memory: { category:"read",active: "tools.memoryActive",past: "tools.memoryDone",noun: "tools.memory" },
  library: { category:"read",active: "tools.libraryActive",past: "tools.libraryDone",noun: "tools.library" },
  inspect_composition: { category: "read", active: "tools.inspectCompositionActive", past: "tools.inspectCompositionDone", noun: "actions.inspectComposition" },
  edit_composition: { category: "edit", active: "tools.compositionActive", past: "tools.compositionDone", noun: "actions.composition" },
  run_generator: { category: "notes", active: "tools.generateActive", past: "tools.generateDone", noun: "actions.generate" },
  compare_audio: { category: "audio", active: "tools.compareAudioActive", past: "tools.compareAudioDone", noun: "actions.compareAudio" },
  get_workspace: { category: "read", active: "tools.workspaceActive", past: "tools.workspaceDone", noun: "actions.workspace" },
  probe_instrument: { category: "plugin", active: "tools.probeActive", past: "tools.probeDone", noun: "actions.probe" },
  read_vocal_audio: { category: "vocal", active: "tools.vocalAudioActive", past: "tools.vocalAudioDone", noun: "actions.vocalAudio" },
  vocal_status: { category: "vocal", active: "tools.vocalStatusActive", past: "tools.vocalStatusDone", noun: "actions.vocalStatus" },
  // 1. 读取当前工程
  get_project_overview: { category: "read", active: "tools.overviewActive", past: "tools.overviewDone", noun: "tools.overview" },
  get_track: { category: "read", active: "tools.trackActive", past: "tools.trackDone", noun: "tools.track" },
  get_clip: { category: "read", active: "tools.clipActive", past: "tools.clipDone", noun: "tools.clip" },
  query_notes: { category: "read", active: "tools.notesActive", past: "tools.notesDone", noun: "common.note" },

  // 2. 工程结构与事务 (6)
  set_global_context: { category: "edit", active: "tools.globalsActive", past: "tools.globalsDone", noun: "tools.globals" },
  edit_chords: { category: "edit", active: "tools.chordsActive", past: "tools.chordsDone", noun: "common.chord" },
  add_track: { category: "edit", active: "tools.addTrackActive", past: "tools.addTrackDone", noun: "common.track" },
  edit_constraint: { category: "edit", active: "tools.constraintActive", past: "tools.constraintDone", noun: "tools.constraint" },
  edit_arrangement: { category: "edit", active: "tools.arrangeActive", past: "tools.arrangeDone", noun: "tools.arrange" },
  apply_project_edits: { category: "edit", active: "tools.projectActive", past: "tools.projectDone", noun: "tools.project" },

  // 3. 音符与演奏 (7)
  write_notes: { category: "notes", active: "tools.writeNotesActive", past: "tools.writeNotesDone", noun: "common.note" },
  patch_notes: { category: "notes", active: "tools.patchNotesActive", past: "tools.patchNotesDone", noun: "common.note" },
  replace_notes: { category: "notes", active: "tools.replaceNotesActive", past: "tools.replaceNotesDone", noun: "common.note" },
  delete_notes: { category: "notes", active: "tools.deleteNotesActive", past: "tools.deleteNotesDone", noun: "common.note" },
  set_expression_curve: { category: "notes", active: "tools.expressionActive", past: "tools.expressionDone", noun: "tools.expression" },
  list_instrument_profiles: { category: "read", active: "tools.profilesActive", past: "tools.profilesDone", noun: "tools.profiles" },
  set_track_profile: { category: "notes", active: "tools.mapActive", past: "tools.mapDone", noun: "tools.map" },

  // 4. 混音与效果 (5)
  update_mixer: { category: "mix", active: "tools.mixActive", past: "tools.mixDone", noun: "tools.mix" },
  edit_send: { category: "mix", active: "tools.sendsActive", past: "tools.sendsDone", noun: "tools.sends" },
  set_automation_lane: { category: "mix", active: "tools.automationActive", past: "tools.automationDone", noun: "dock.automation" },
  edit_effect_chain: { category: "mix", active: "tools.chainActive", past: "tools.chainDone", noun: "tools.chain" },
  update_effect: { category: "mix", active: "tools.effectActive", past: "tools.effectDone", noun: "common.effect" },

  // 5. 工程历史 (10)
  undo: { category: "history", active: "tools.undoActive", past: "tools.undoDone", noun: "common.undo" },
  redo: { category: "history", active: "tools.redoActive", past: "tools.redoDone", noun: "common.redo" },
  list_project_history: { category: "history", active: "tools.historyActive", past: "tools.historyDone", noun: "tools.history" },
  create_checkpoint: { category: "history", active: "tools.checkpointActive", past: "tools.checkpointDone", noun: "tools.checkpoint" },
  compare_project_versions: { category: "history", active: "tools.compareActive", past: "tools.compareDone", noun: "tools.compare" },
  move_branch_head: { category: "history", active: "tools.moveActive", past: "tools.moveDone", noun: "tools.move" },
  branch_create: { category: "history", active: "tools.branchActive", past: "tools.branchDone", noun: "tools.branch" },
  branch_switch: { category: "history", active: "tools.switchActive", past: "tools.switchDone", noun: "tools.branch" },
  branch_merge: { category: "history", active: "tools.mergeActive", past: "tools.mergeDone", noun: "tools.merge" },
  branch_replace: { category: "history", active: "tools.replaceActive", past: "tools.replaceDone", noun: "tools.replace" },

  // 6. 歌声 (7)
  find_vocal_voices: { category: "vocal", active: "tools.voicesActive", past: "tools.voicesDone", noun: "tools.voices" },
  check_vocal_pronunciation: { category: "vocal", active: "tools.pronunciationActive", past: "tools.pronunciationDone", noun: "tools.pronunciation" },
  check_vocal_score: { category: "vocal", active: "tools.scoreActive", past: "tools.scoreDone", noun: "tools.score" },
  submit_vocal_score: { category: "vocal", active: "tools.submitScoreActive", past: "tools.submitScoreDone", noun: "tools.score" },
  edit_vocal_score: { category: "vocal", active: "tools.editScoreActive", past: "tools.editScoreDone", noun: "tools.score" },
  get_vocal_clip: { category: "vocal", active: "tools.vocalClipActive", past: "tools.vocalClipDone", noun: "tools.vocalClip" },
  render_vocal: { category: "vocal", active: "tools.synthesisActive", past: "tools.synthesisDone", noun: "tools.synthesis" },

  // 7. 插件与乐器目录 (4)
  scan_vst3_plugins: { category: "plugin", active: "tools.scanActive", past: "tools.scanDone", noun: "tools.scan" },
  list_vst3_plugins: { category: "plugin", active: "tools.pluginsActive", past: "tools.pluginsDone", noun: "tools.plugins" },
  search_knowledge: { category: "search", active: "tools.knowledgeActive", past: "tools.knowledgeDone", noun: "tools.knowledge" },
  search_instruments: { category: "search", active: "tools.soundsActive", past: "tools.soundsDone", noun: "common.sound" },
  load_instruments: { category: "plugin", active: "tools.assignBatchActive", past: "tools.assignBatchDone", noun: "common.source" },
  set_track_source: { category: "plugin", active: "tools.assignActive", past: "tools.assignDone", noun: "common.source" },

  // 8. 插件控制与适配器 (7)
  list_vst3_parameters: { category: "plugin", active: "tools.parametersActive", past: "tools.parametersDone", noun: "tools.parameters" },
  set_vst3_parameters: { category: "plugin", active: "tools.batchParamsActive", past: "tools.batchParamsDone", noun: "tools.parameters" },
  set_vst3_parameter: { category: "plugin", active: "tools.paramsActive", past: "tools.paramsDone", noun: "tools.parameters" },
  set_plugin_editor_open: { category: "plugin", active: "tools.windowActive", past: "tools.windowDone", noun: "tools.window" },
  capture_plugin_state: { category: "plugin", active: "tools.stateActive", past: "tools.stateDone", noun: "tools.state" },
  list_adapter_capabilities: { category: "plugin", active: "tools.capabilitiesActive", past: "tools.capabilitiesDone", noun: "tools.capabilities" },
  describe_adapter_capability: { category: "plugin", active: "tools.docsActive", past: "tools.docsDone", noun: "tools.docs" },
  call_adapter_capability: { category: "plugin", active: "tools.invokeActive", past: "tools.invokeDone", noun: "tools.invoke" },

  // 9. 文件与试听
  save_project: { category: "system", active: "tools.saveActive", past: "tools.saveDone", noun: "tools.save" },
  import_media: { category: "audio", active: "tools.importActive", past: "tools.importDone", noun: "common.audioMedia" },
  export_audio: { category: "audio", active: "tools.exportActive", past: "tools.exportDone", noun: "tools.export" },
  render_and_analyze: { category: "audio", active: "tools.analyzeActive", past: "tools.analyzeDone", noun: "shell.render" },
  create_note_candidates: { category: "audio", active: "tools.previewsActive", past: "tools.previewsDone", noun: "tools.previews" },
  read_note_candidates: { category: "read", active: "tools.readPreviewsActive", past: "tools.readPreviewsDone", noun: "tools.readPreviews" },
  ask_user: { category: "system", active: "tools.askActive", past: "tools.askDone", noun: "tools.ask" },

  // 10. 播放与录制 (2)
  transport_control: { category: "system", active: "tools.transportActive", past: "tools.transportDone", noun: "tools.transport" },
  recording_control: { category: "audio", active: "tools.recordActive", past: "tools.recordDone", noun: "tools.record" },

  // 11. 输入与多遍录制 (4)
  list_audio_devices: { category: "system", active: "tools.devicesActive", past: "tools.devicesDone", noun: "tools.devices" },
  set_track_input: { category: "mix", active: "tools.inputActive", past: "tools.inputDone", noun: "tools.input" },
  edit_take_comp: { category: "audio", active: "tools.compActive", past: "tools.compDone", noun: "tools.comp" },
  audition_range: { category: "audio", active: "tools.rangeActive", past: "tools.rangeDone", noun: "tools.range" },

  // 12. 工程与素材交换 (5)
  new_project: { category: "system", active: "tools.newActive", past: "tools.newDone", noun: "common.project" },
  open_project: { category: "system", active: "loading.open", past: "tools.opened", noun: "common.project" },
  dawproject: { category: "system", active: "tools.dawActive", past: "tools.dawDone", noun: "tools.daw" },
  inspect_audio_media: { category: "read", active: "tools.mediaActive", past: "tools.mediaDone", noun: "common.audioMedia" },
  recover_audio_asset: { category: "audio", active: "tools.restoreActive", past: "tools.restoreDone", noun: "tools.restore" },

  // 13. MIDI 文件与通道消息 (2)
  edit_midi_events: { category: "notes", active: "tools.midiActive", past: "tools.midiDone", noun: "tools.midi" },
  export_midi: { category: "notes", active: "tools.exportMidiActive", past: "tools.exportMidiDone", noun: "tools.exportMidi" },

  // 14. 混音路由与冻结 (4)
  get_audio_routing: { category: "mix", active: "tools.routingActive", past: "tools.routingDone", noun: "tools.routing" },
  edit_audio_route: { category: "mix", active: "tools.configureActive", past: "tools.configureDone", noun: "tools.routing" },
  freeze_track: { category: "audio", active: "tools.freezeActive", past: "tools.freezeDone", noun: "common.freeze" },
  automation_gesture: { category: "mix", active: "tools.gestureActive", past: "tools.gestureDone", noun: "tools.gesture" },

  // 15. 桌面专有工具 (12)
  native_search: { category: "search", active: "tools.nativeSearchActive", past: "tools.nativeSearchDone", noun: "models.nativeSearch" },
  find_sources: { category: "search", active: "tools.searchActive", past: "tools.searchDone", noun: "tools.search" },
  list_sources: { category: "read", active: "tools.attachmentsActive", past: "tools.attachmentsDone", noun: "tools.attachments" },
  pin_source: { category: "read", active: "tools.pinActive", past: "tools.pinDone", noun: "tools.pin" },
  unpin_source: { category: "read", active: "tools.unpinActive", past: "tools.unpinDone", noun: "tools.pin" },
  analyze_source: { category: "read", active: "tools.audioTrackActive", past: "tools.audioTrackDone", noun: "tools.audioTrack" },
  transcribe_source: { category: "read", active: "tools.extractActive", past: "tools.extractDone", noun: "tools.extract" },
  inspect_source: { category: "read", active: "tools.directoryActive", past: "tools.directoryDone", noun: "tools.directory" },
  read_source: { category: "read", active: "tools.readActive", past: "tools.readDone", noun: "tools.search" },
  insert_from_reference: { category: "notes", active: "tools.insertActive", past: "tools.insertDone", noun: "tools.insert" },
  audition_vocal: { category: "vocal", active: "tools.vocalPreviewActive", past: "tools.vocalPreviewDone", noun: "tools.vocalPreview" },
  audition_project_version: { category: "history", active: "tools.versionActive", past: "tools.versionDone", noun: "tools.version" },
  listen: { category: "audio", active: "tools.listenActive", past: "tools.listenDone", noun: "models.listening" },
  show_audio_chart: { category: "chart", active: "tools.chartActive", past: "tools.chartDone", noun: "tools.chart" },
  synthesize_speech: { category: "audio", active: "tools.ttsActive", past: "tools.ttsDone", noun: "models.speech" },
  judge_audio: { category:"audio", active: "tools.decisionActive", past: "tools.decisionDone", noun: "models.decision" },
  generate_music_clip: { category: "audio", active: "tools.musicActive", past: "tools.musicDone", noun: "models.music" },
  list_agent_tools: { category: "system", active: "tools.toolsActive", past: "tools.toolsDone", noun: "tools.tools" },
  read_tool_result: { category: "read", active: "tools.receiptsActive", past: "tools.receiptsDone", noun: "tools.receipts" },
};

export function toolSpec(name: string) {
  if (!Object.hasOwn(TOOL_CATALOG, name)) return {
    category: "system" as const,
    active: tr("tools.operationActive"),
    past: tr("tools.operationDone"),
    noun: actionLabel(name) ?? tr("actions.operation"),
  };
  const { category, active, past, noun } = TOOL_CATALOG[name];
  return { category, active: tr(active), past: tr(past), noun: tr(noun) };
}

// The host may send a tool identifier or a generated batch status as the summary.
export function readableSummary(value: unknown, name: string): string | undefined {
  const text = typeof value === "string" ? value.trim().replace(/\s+/g, " ") : "";
  if (!text || text === name || Object.hasOwn(TOOL_CATALOG, text)) return;
  if (/^[a-z][\w-]*[_.][\w.]+$/i.test(text)) return;
  if (/^(?:script|batch(?: edits?)?|project edits?|proposal|修改工程|工程编辑|脚本|批量编辑(?:\s*·\s*\d+\s*项通过校验)?)$/i.test(text)) return;
  if (/^(?:批量)?调节 VST3 参数$/.test(text) && (name === "set_vst3_parameter" || name === "set_vst3_parameters")) return;
  return text;
}

function asObj(val: unknown): Record<string, unknown> | undefined {
  return val && typeof val === "object" && !Array.isArray(val) ? (val as Record<string, unknown>) : undefined;
}

function clipText(text: string, max = 46): string {
  const oneLine = text.replace(/\s+/g, " ").trim();
  return oneLine.length > max ? `${oneLine.slice(0, max - 1)}…` : oneLine;
}

function shortId(val: unknown): string | undefined {
  if (typeof val !== "string" || !val) return undefined;
  return val.length > 14 ? `${val.slice(0, 8)}…` : val;
}

function formatBeatRange(obj: Record<string, unknown>): string | undefined {
  const range = asObj(obj.beat_range) ?? asObj(obj.range);
  const start = typeof obj.start_beat === "number" ? obj.start_beat : typeof range?.start_beat === "number" ? range.start_beat : undefined;
  const end = typeof obj.end_beat === "number" ? obj.end_beat : typeof range?.end_beat === "number" ? range.end_beat : undefined;
  if (start !== undefined && end !== undefined) return tr("common.beatRange", { start, end });
  if (start !== undefined) return tr("tools.fromBeat", { beat: start });
  return undefined;
}

function extractTarget(name: string, input: unknown): string | undefined {
  const obj = asObj(input);
  if (!obj) return undefined;

  if(name==="inspect_api" && typeof obj.query==="string") return clipText(obj.query);
  if((name==="memory"||name==="library") && typeof obj.key==="string")return clipText(obj.key);
  const intent = readableSummary(obj.summary, name) ?? readableSummary(obj.title, name);
  if (intent) return clipText(intent);

  if (name === "native_search" || name === "find_sources" || name === "search_knowledge" || name === "search_instruments" || name === "list_vst3_plugins" || name === "list_agent_tools") {
    const q = obj.query ?? obj.q ?? obj.prefix;
    if (typeof q === "string" && q.trim()) return `"${clipText(q, 36)}"`;
  }
  if (name === "inspect_source" || name === "read_source") {
    const target = obj.url ?? obj.source_id ?? obj.candidate_id;
    const range = typeof obj.range === "string" ? obj.range : typeof obj.view === "string" ? obj.view : undefined;
    if (typeof target === "string" && target.trim()) {
      const cleaned = target.replace(/^https?:\/\//, "");
      return range ? `${clipText(cleaned, 34)} (${range})` : clipText(cleaned, 42);
    }
  }
  if (name === "check_vocal_pronunciation") {
    if (typeof obj.text === "string" && obj.text.trim()) return `"${clipText(obj.text, 34)}"`;
    if (Array.isArray(obj.words) && obj.words.length) return tr("tools.words", { count: obj.words.length });
  }
  if (name === "find_vocal_voices") {
    const parts = [typeof obj.language === "string" ? obj.language : undefined, typeof obj.scope === "string" ? obj.scope : undefined].filter(Boolean);
    if (parts.length) return parts.join(" · ");
  }
  if (name === "branch_switch" || name === "branch_create" || name === "branch_merge" || name === "branch_replace") {
    const b = obj.branch ?? obj.name ?? obj.source_branch;
    if (typeof b === "string" && b.trim()) return b;
  }
  if (name === "create_checkpoint") {
    const label = obj.name ?? obj.label;
    if (typeof label === "string" && label.trim()) return clipText(label, 32);
  }
  if (name === "move_branch_head" || name === "compare_project_versions" || name === "audition_project_version") {
    const ref = obj.target ?? obj.checkpoint ?? obj.commit ?? obj.commit_hash;
    if (typeof ref === "string" && ref.trim()) return clipText(ref, 16);
  }
  if (name === "listen") {
    const samples = Array.isArray(obj.samples) ? tr("tools.samples", { count: obj.samples.length }) : undefined;
    const q = typeof obj.query === "string" ? clipText(obj.query, 28) : undefined;
    return [samples, q].filter(Boolean).join(" · ") || undefined;
  }
  if (name === "synthesize_speech" || name === "generate_music_clip") {
    const txt = obj.text ?? obj.prompt;
    if (typeof txt === "string" && txt.trim()) return `"${clipText(txt, 34)}"`;
  }
  if (name === "read_tool_result") {
    const parts = [shortId(obj.receipt_id), typeof obj.path === "string" ? obj.path : undefined, typeof obj.tool_name === "string" ? obj.tool_name : undefined].filter(Boolean);
    if (parts.length) return parts.join(" ");
  }
  if (name === "set_track_source" || name === "add_track") {
    if (typeof obj.name === "string" && obj.name.trim()) return clipText(obj.name, 28);
  }
  if (name === "apply_project_edits") {
    const steps = Array.isArray(obj.steps) ? tr("status.steps", { count: obj.steps.length }) : Array.isArray(obj.groups) ? tr("precision.groups", { count: obj.groups.length }) : undefined;
    if (steps) return obj.preview ? tr("tools.preview", { steps }) : steps;
  }

  const beatRange = formatBeatRange(obj);
  const entity =
    typeof obj.track_name === "string"
      ? obj.track_name
      : typeof obj.target === "string"
        ? obj.target
        : shortId(obj.clip_id ?? obj.track_id);
  const parts = [entity, beatRange].filter(Boolean);
  if (parts.length) return parts.join(" · ");

  if (typeof obj.type === "string") return actionLabel(obj.type);
  return undefined;
}

function extractResultMeta(name: string, tool: Trace): string | undefined {
  const res = asObj(tool.result);
  if (!res) return undefined;

  if (typeof res.provider==="string" && typeof res.elapsed_ms==="number") {
    const detail=asObj(res.result);
    return [res.provider,typeof detail?.count==="number"?tr("tools.results", { count: detail.count }):"",res.cached?tr("tools.cache"):"",(res.elapsed_ms/1000).toFixed(2)+"s"].filter(Boolean).join(" · ");
  }
  const render = res.render_summary as VocalRenderSummary | undefined;
  if (render) {
    return tr("tools.ready", { ready: render.ready, total: render.total, failed: render.failed ? tr("tools.failed", { total: render.failed }) : "" });
  }
  const pron = res.pronunciation_summary as { total: number; failed: number } | undefined;
  if (pron) {
    return tr("tools.passed", { passed: pron.total - pron.failed, total: pron.total });
  }

  const parts: string[] = [];
  if (typeof res.revision === "number") parts.push(`r${res.revision}`);

  const telemetry = asObj(res.telemetry) ?? res;
  if (typeof telemetry.integrated_lufs === "number") {
    parts.push(`${telemetry.integrated_lufs.toFixed(1)} LUFS`);
  }
  if (Array.isArray(res.candidates)) parts.push(tr("tools.candidates", { count: res.candidates.length }));
  if (Array.isArray(res.voices)) parts.push(tr("tools.singers", { count: res.voices.length }));
  if (Array.isArray(res.notes)) parts.push(tr("tools.noteCount", { count: res.notes.length }));
  if (Array.isArray(res.tracks)) parts.push(tr("tools.trackCount", { count: res.tracks.length }));
  if (Array.isArray(res.tools)) parts.push(tr("tools.toolCount", { count: res.tools.length }));
  if (Array.isArray(res.diffs) && res.diffs.length && !parts.length) parts.push(tr("tools.changes", { count: res.diffs.length }));
  if (typeof res.seconds === "number" && (name === "synthesize_speech" || name === "generate_music_clip" || name === "audition_vocal" || name === "audition_project_version")) {
    parts.push(`${res.seconds.toFixed(1)}s`);
  }

  return parts.length ? parts.join(" · ") : undefined;
}

function extractErrorNote(tool: Trace): string | undefined {
  const res = asObj(tool.result);
  if (!res) return undefined;
  const raw = res.error ?? res.reason ?? (tool.name === "search_instruments" ? res.hint : undefined);
  if (typeof raw !== "string" || !raw.trim()) return undefined;
  // Collapsed rows already ellipsize via CSS. The cause often follows a long path.
  return raw.trim();
}

export interface FormattedToolCall {
  category: ToolCategory;
  activeVerb: string;
  pastVerb: string;
  title: string;
  target?: string;
  meta?: string;
  errorNote?: string;
  statusLabel: string;
}

function sourceTitle(tool: Trace, status: string): string | undefined {
  if (tool.name !== "set_track_source") return undefined;
  const input = asObj(tool.input);
  const source = asObj(input?.source);
  const result = asObj(tool.result);
  const name = (value: unknown) => typeof value === "string" && value.trim() ? value.trim() : undefined;
  const track = name(result?.track_name) ?? tool.sourceLabel?.track ?? name(input?.track_name);
  const target = track ? tr("common.quoted", { text: track }) : tr("tools.thisTrack");
  if (source?.type === "none") {
    if (tool.state === "complete") return tr("tools.clearSource", { track: target });
    if (tool.state === "running") return tr("tools.clearing", { track: target });
    return tr("tools.clearStatus", { status, track: target });
  }
  const plugin = name(result?.plugin_name) ?? name(source?.plugin_name) ?? tool.sourceLabel?.plugin;
  const sound = source?.type === "instrument" ? name(result?.name) ?? tool.sourceLabel?.sound : undefined;
  let selection = plugin && sound && plugin !== sound ? `${plugin} · ${sound}` : plugin ?? sound ?? tr("tools.source");
  if (source?.type === "native_synth") {
    const preset = name(source.preset);
    selection = preset && Object.hasOwn(PRESET_LABELS, preset) ? PRESET_LABELS[preset as NativeSynthPreset] : tr("common.synth");
  } else if (source?.type === "vocal") selection = tr("common.singer");
  else if (source?.type === "audio_player") selection = tr("tools.player");
  if (tool.state === "complete") return tr("tools.assigned", { track: target, selection });
  if (tool.state === "running") return tr("tools.assigning", { track: target, selection });
  const outcome = tool.state === "failed" ? tr("tools.assignFailed") : status;
  return `${outcome} · ${target} → ${selection}`;
}

export function formatToolCall(tool: Trace): FormattedToolCall {
  const spec = toolSpec(tool.name);
  const target = extractTarget(tool.name, tool.input);
  const meta = extractResultMeta(tool.name, tool);
  const errorNote = extractErrorNote(tool);
  const delivery = listeningLabel(tool);

  const statusLabel = {
    pending: tr("agent.waitingConfirmation"),
    running: tool.phase === "queued" ? tr("tools.pending") : tool.phase === "validating" ? tr("tools.validating") : tr("status.running"),
    complete: delivery ?? tr("status.complete"),
    partial: tr("tools.partial"),
    failed: tr("common.failed"),
    denied: tr("agent.rejected"),
    stale: tr("tools.expired"),
    deferred: tr("tools.skipped"),
    cancelled: tr("tools.notCommitted"),
    unconfirmed: delivery ?? tr("status.pending"),
  }[tool.state];

  const summary = delivery ? undefined : readableSummary(tool.summary, tool.name);
  const action = spec.noun;
  let baseVerb: string;
  if (delivery && (tool.state === "complete" || tool.state === "unconfirmed")) baseVerb = delivery;
  else if (tool.state === "complete") baseVerb = spec.past;
  else if (tool.state === "running") baseVerb = spec.active;
  else if (tool.state === "failed") baseVerb = tr("tools.failure", { action });
  else baseVerb = `${spec.noun} · ${statusLabel}`;

  const title = summary
    ? (tool.state === "failed" || tool.state === "partial" ? `${statusLabel} · ` : "") + clipText(summary, 42)
    : target ? `${baseVerb} ${target}` : baseVerb;

  return {
    category: spec.category,
    activeVerb: spec.active,
    pastVerb: delivery ?? spec.past,
    title: sourceTitle(tool, statusLabel) ?? title,
    target,
    meta,
    errorNote,
    statusLabel,
  };
}

export interface StepSummary {
  category: ToolCategory;
  title: string;
  meta?: string;
  runningCount: number;
  failedCount: number;
  pendingCount: number;
  isSingle: boolean;
}

export function summarizeStep(tools: Trace[]): StepSummary {
  if (tools.length === 1) {
    const one = tools[0];
    const formatted = formatToolCall(one);
    return {
      category: formatted.category,
      title: formatted.title,
      meta: formatted.meta,
      runningCount: one.state === "running" ? 1 : 0,
      failedCount: one.state === "failed" || one.state === "partial" ? 1 : 0,
      pendingCount: one.state === "pending" ? 1 : 0,
      isSingle: true,
    };
  }

  let runningCount = 0;
  let failedCount = 0;
  let pendingCount = 0;
  const nouns = new Map<string, number>();
  let latestRevision: number | undefined;
  let primaryCategory: ToolCategory = "system";

  for (const tool of tools) {
    if (tool.state === "running") runningCount++;
    else if (tool.state === "failed" || tool.state === "partial") failedCount++;
    else if (tool.state === "pending") pendingCount++;

    const spec = toolSpec(tool.name);
    if (primaryCategory === "system") primaryCategory = spec.category;
    nouns.set(spec.noun, (nouns.get(spec.noun) ?? 0) + 1);
    const res = asObj(tool.result);
    if (typeof res?.revision === "number") latestRevision = res.revision;
  }

  const allSameName = tools.every((t) => t.name === tools[0]?.name);
  const deliveries = new Set(tools.flatMap(t => listeningLabel(t) ?? []));
  const allComplete = !deliveries.size && tools.every(t => t.state === "complete");
  let title: string;
  if (allSameName && tools[0]) {
    const spec = toolSpec(tools[0].name);
    const verb = runningCount > 0 ? spec.active : allComplete ? spec.past : spec.noun;
    title = `${verb} × ${tools.length}`;
  } else {
    const topNouns = [...nouns.entries()]
      .sort((a, b) => b[1] - a[1])
      .slice(0, 2)
      .map(([noun, count]) => (count > 1 ? `${noun}×${count}` : noun))
      .join(tr("common.listSeparator"));
    title =
      runningCount > 0
        ? tr("tools.runningActions", { count: tools.length, nouns: topNouns })
        : pendingCount > 0
          ? tr("tools.waitingActions", { count: tools.length, nouns: topNouns })
          : allComplete
            ? tr("tools.completed", { count: tools.length, nouns: topNouns })
            : tr("tools.total", { count: tools.length, nouns: topNouns });
  }

  const metaParts: string[] = [...deliveries];
  if (latestRevision !== undefined) metaParts.push(`r${latestRevision}`);
  if (failedCount > 0) metaParts.push(tr("tools.failures", { total: failedCount }));

  return {
    category: primaryCategory,
    title,
    meta: metaParts.length ? metaParts.join(" · ") : undefined,
    runningCount,
    failedCount,
    pendingCount,
    isSingle: false,
  };
}
