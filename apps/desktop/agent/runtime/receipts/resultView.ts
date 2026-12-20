import { estimateTokens } from "../context/tokens.ts";
import { textWindow } from "../../textWindow.ts";

type Row = Record<string, unknown>;
const record = (x: unknown): x is Row => !!x && typeof x === "object" && !Array.isArray(x);
const row = (x: unknown): Row => record(x) ? x : {};
function omit(x: Row, ...keys: string[]) {
  return Object.fromEntries(Object.entries(x).filter(([k]) => !keys.includes(k)));
}
function pick(x: Row, keys: string[]) {
  return Object.fromEntries(keys.filter(k => Object.hasOwn(x, k)).map(k => [k, x[k]]));
}
const useful = (x: unknown) => x != null;
function compact(value: unknown, key = ""): unknown {
  if (["inputSchema","wait","humhum_approval","schema","arguments","args"].includes(key)) return value;
  if (typeof value === "number" && !Number.isInteger(value)) {
    if (/^(beat|.*_beats?)$/.test(key)) {
      const cleaned = Number(value.toFixed(10));
      return Math.abs(cleaned - value) < 1e-12 && cleaned !== 0 ? cleaned : value;
    }
    if (/^(value|severity)$/.test(key)) return Number(value.toPrecision(7));
    if (/^(velocity|gain_db|pan|volume_db|normalized|.*_(dbfs|dbtp|lufs|lu|hz|sec|ms)|short_term_lufs_max|stereo_correlation|seconds)$/.test(key))
      return Number(value.toFixed(key === "velocity" || key === "normalized" ? 5 : 3));
    return value;
  }
  if (Array.isArray(value)) {
    const items = value.map(item => compact(item, key));
    if (items.length >= 2 && items.every(record)) {
      const columns = [...new Set(items.flatMap(item => Object.keys(item)))];
      if (key === "notes") {
        const order = ["id","start","pitch","duration","velocity","lyric"];
        columns.sort((a,b) => (order.indexOf(a) + 1 || 99) - (order.indexOf(b) + 1 || 99));
      }
      if (columns.length && columns.length <= 24) {
        const table = { columns, rows: items.map(item => columns.map(c => item[c] ?? null)) };
        if (JSON.stringify(table).length < JSON.stringify(items).length) return table;
      }
    }
    return items;
  }
  if (!record(value)) return value;
  return Object.fromEntries(Object.entries(value).filter(([, v]) => useful(v))
    .map(([k, v]) => [k, compact(v, k)]));
}

function editReceipt(data: Row) {
  const out = omit(data, "diffs", "version", "committed_version");
  if (record(out.diagnostics)) {
    const diagnostics = omit(out.diagnostics, "timing_estimate");
    if (diagnostics.failure_count === 0) delete diagnostics.failures;
    if (Array.isArray(diagnostics.unsupported_parameters) && !diagnostics.unsupported_parameters.length)
      delete diagnostics.unsupported_parameters;
    out.diagnostics = diagnostics;
  }
  if (record(out.note_ids) || Array.isArray(out.note_ids)) {
    const entries = Object.entries(out.note_ids);
    if (entries.length > 12) {
      out.note_count = entries.length;
      delete out.note_ids;
    }
  }
  return out;
}

function domainView(tool: string, value: Row, large: boolean, fields?: string[]): Row {
  const out = { ...value };
  for (const key of ["version", "committed_version"]) {
    if (record(out[key]) && out[key].revision != null) {
      out[key] = pick(out[key], ["branch", "revision"]);
    }
  }
  if (tool === "list_instrument_profiles" && Array.isArray(out.result)) {
    out.result = out.result.map(row).map(p => ({ ...pick(p, ["id","name","default_articulation","expression_cc_map"]),
      articulations: Object.keys(row(p.articulations)) }));
  }
  if (tool === "find_vocal_voices" && Array.isArray(out.voices)) {
    const sets: string[] = [];
    out.voices = out.voices.map(row).map(v => {
      const params = JSON.stringify(v.parameters ?? []);
      if (!sets.includes(params)) sets.push(params);
      const dictionaries = Array.isArray(v.languages) ? v.languages.map(row).filter(l => l.has_dictionary).map(l => l.code) : undefined;
      return { ...pick(v,["name","availability","voice","voice_type","capabilities","supported_languages"]), dictionaries, parameter_set: sets.indexOf(params) };
    });
    out.parameter_sets = sets.map(s => JSON.parse(s));
  }
  if (tool === "query_notes" && Array.isArray(out.tracks)) {
    const clips = out.tracks.map(row).flatMap(t => (Array.isArray(t.clips) ? t.clips.map(row) : [])
      .map(c => ({...c,track_id:t.id,track_name:t.name} as Row)));
    out.notes = clips.flatMap(c => (Array.isArray(c.notes) ? c.notes.map(row) : [])
      .map(n => ({...omit(n,"project_start"),clip_id:c.id})));
    out.clips = clips.map(c => omit(c,"notes"));
    out.time = "note.start relative to clip.start";
    delete out.tracks;
  }
  if (tool === "get_track" && !fields) {
    if (Array.isArray(out.automation)) out.automation = out.automation.map(row).map(lane =>
      Array.isArray(lane.points) && lane.points.length > 6 ? { target: lane.target, point_count: lane.points.length } : lane);
    if (record(out.source) && out.source.type === "external_vst3") {
      out.source = pick(out.source, ["type","plugin_name","instance_id","instrument_selection","bypass","plugin_id"]);
    }
  }
  if (tool === "get_vocal_clip") {
    const content = row(out.clip);
    if (record(out.clip)) out.clip = omit(out.clip, "notes", "syllables", "curves", "vibrato");
    if (Array.isArray(content.notes) && fields?.includes("clip")) {
      const syllables = new Map<unknown, unknown>();
      if (Array.isArray(out.phrases)) for (const phrase of out.phrases.map(row)) {
        if (Array.isArray(phrase.syllables)) for (const s of phrase.syllables.map(row)) {
          if (Array.isArray(s.note_ids)) for (const id of s.note_ids) syllables.set(id, s.text);
        }
      }
      out.notes = content.notes.map(note => ({ ...row(note), lyric: syllables.get(row(note).id) }));
    }
    if (Array.isArray(content.notes)) {
      out.note_count = content.notes.length;
      if (out.notes) out.note_path = "/result/clip/notes";
    }
    if (Array.isArray(out.phrases)) out.phrases = out.phrases.map(entry => {
      const phrase = row(entry);
      const syllables = Array.isArray(phrase.syllables) ? phrase.syllables.map(row) : [];
      const measurements = row(phrase.measurements);
      const onsets = Array.isArray(measurements.pronunciations)
        ? measurements.pronunciations.map(row).filter(p => typeof p.vowel_onset_ms === "number")
          .sort((a,b) => Math.abs(Number(b.vowel_onset_ms)) - Math.abs(Number(a.vowel_onset_ms))) : [];
      return { ...omit(phrase, "measurements", "syllables"),
        ...(onsets.length && { max_abs_onset: pick(onsets[0], ["first_note_id","vowel_onset_ms"]) }),
        ...pick(measurements, ["vowel_onset_ms","unsupported_parameters"]),
        ...(!Array.isArray(out.notes) && { lyrics: syllables.map(s => s.text).join("") }) };
    });
  }
  if (tool === "get_project_overview" && Array.isArray(out.tracks)) {
    out.tracks = out.tracks.map(entry => omit(row(entry), "clips", "color"));
    out.track_details = "get_track(track_id) for full source, mixer and clips";
  }
  if (Array.isArray(out.comparisons)) {
    delete out.other_telemetry;
    delete out.wav_sha256;
  }
  if (record(out.score_review) && Array.isArray(out.score_review.issues))
    out.score_review = { ...out.score_review, issues: out.score_review.issues.slice(0, 6) };
  if (record(out.master) && Array.isArray(out.tracks) && (large || estimateTokens(out.tracks)>450) &&
      (out.render_ms!=null || Array.isArray(out.masking))) {
    const tracks=out.tracks.map(row);
    out.track_count=tracks.length;
    const quiet=tracks.filter(t=>typeof t.peak_dbfs==="number" && t.peak_dbfs < -80);
    if (quiet.length>8) out.quiet_track_count=quiet.length;
    else if (quiet.length>2) out.quiet_track_ids=quiet.map(t=>t.id);
    else if (quiet.length) out.quiet_tracks=quiet.map(t=>pick(t,["id","name","peak_dbfs"]));
    if(Array.isArray(out.masking)) out.masking=out.masking.slice(0,3);
    delete out.spectrum;
    delete out.waveform_peaks;
  }
  if (record(out.audio_render)) {
    const audio = omit(out.audio_render, "sample");
    if (audio.name === "Master") delete audio.name;
    if (Array.isArray(audio.stems) && !audio.stems.length) delete audio.stems;
    if (Array.isArray(audio.stems)) audio.stems = audio.stems.map(s => omit(row(s), "sample"));
    out.audio_render = audio;
  }
  if (tool === "submit_vocal_score" || tool === "edit_vocal_score") {
    Object.assign(out, editReceipt(out));
    if (out.note_count) delete out.note_ids;
  }
  if (tool === "apply_project_edits" && Array.isArray(out.steps)) {
    out.step_count = out.steps.length;
    out.steps = out.steps.map((step, i) => ({ step: i + 1, ...editReceipt(row(step)) }))
      .filter(step => Object.keys(step).length > 1);
  }
  if (Array.isArray(out.diffs) && out.committed_version && !out.preview && !out.error) {
    out.diff_count = out.diffs.length;
    delete out.diffs;
  }
  if (Array.isArray(out.diffs) && out.diffs.length > 3) {
    out.diff_count = out.diffs.length;
    out.diffs = out.diffs.slice(0, 3);
  }
  return out;
}

// Keep identifiers, failure details and actual measurements ahead of bulk arrays.
// Truncated tables always point to the unmodified receipt for exact values.
export function resultView(tool: string, raw: Row, receipt: string, budget: number, failures: Row[], large: boolean, fields?: string[]) {
  const domain = domainView(tool, raw, large, fields);
  const projected = row(compact(domain));
  const priority = ["error_code","error","step","step_tool","field","failures","hint","reason","denied","deferred","stale",
    "humhum_approval","revision","committed_version","version","track_id","clip_id","id","name","track_name",
    "complete","summary","capability","timing","next_cursor","next_offset","wait","render_summary","pronunciation_summary","audio_render","master","masking",
    "resources","resource_warning","comparisons","range","score_review","probe","quiet_track_ids","quiet_tracks","render_ms","note_path","clip","start","duration","total_note_count","step_count",
    "diff_count","track_count","note_count","time","clips","track_details","global","tracks","source","steps","phrases","notes","events"];
  const result: Row = { receipt_id: receipt };
  if (failures.length) result.failure_count = failures.length;
  if (Array.isArray(raw.instruments)) result.instrument_count = raw.instruments.length;
  const paths = new Set<string>(["/result"]);
  if (record(raw.master) && Array.isArray(raw.tracks)) paths.add("/result/tracks");
  if (Array.isArray(raw.phrases)) paths.add("/result/phrases");
  if (tool === "query_notes") paths.add("/result/tracks");
  if(tool==="probe_instrument")paths.add("/result/responses");
  if(tool==="vocal_status")paths.add("/result/clips");
  if(record(raw.analysis))paths.add("/result/analysis");
  if(Array.isArray(raw.instruments))paths.add("/result/instruments");
  if (failures.length) paths.add("/failures");
  if (Array.isArray(domain.comparisons)) paths.add("/result/other_telemetry");
  if (record(domain.score_review)) paths.add("/result/score_review");
  const reduced = ["list_instrument_profiles","submit_vocal_score","edit_vocal_score","get_track","find_vocal_voices"].includes(tool);
  let truncated = large || reduced || record(raw.master) || tool === "query_notes" || tool === "get_vocal_clip" || Array.isArray(domain.comparisons) || record(domain.score_review) || "note_path" in domain || "track_details" in domain || "diff_count" in domain
    || Array.isArray(domain.telemetry_paths);
  const room = () => budget - estimateTokens(result) - 80;
  for (const key of new Set([...priority, ...Object.keys(projected)])) {
    if (!Object.hasOwn(projected, key)) continue;
    const part = projected[key];
    const remaining = room();
    if (estimateTokens({ [key]: part }) <= remaining) { result[key] = part; continue; }
    truncated = true;
    if (paths.size < 7 && Object.hasOwn(raw, key)) paths.add("/result/" + key);
    if (typeof part === "string" && ["error","reason","hint"].includes(key)) {
      result[key] = textWindow(part, 0, Math.max(30, Math.min(240, Math.floor(remaining / 2)))).text;
      continue;
    }
    const table = row(part);
    const items = Array.isArray(part) ? part : Array.isArray(table.rows) ? table.rows : undefined;
    if (!items || remaining < 50) continue;
    const slice = (n: number) => ({ total: items.length, ...(table.columns ? { columns: table.columns } : {}), rows: items.slice(0,n) });
    let lo = 0, hi = items.length;
    while (lo < hi) {
      const mid = Math.ceil((lo + hi) / 2);
      if (estimateTokens(slice(mid)) + 6 <= remaining) lo = mid;
      else hi = mid - 1;
    }
    if (lo) result[key] = slice(lo);
  }
  if (truncated) {
    result.summarized = true;
    result.available_paths = [...paths];
  }
  return result;
}
