use crate::blobs::{BLOBS_DIR, BlobStore, blob_filename};
use crate::error::StateError;
use crate::validation::validate_project;
use humhum_schema::{
    CURRENT_SCHEMA_VERSION, Clip, ClipContent, ClipId, CrossTrackConstraint, DspSlot,
    GlobalContext, MasterBus, MixerChannel, ProjectState, SoundSource, SymbolicClip, Track,
    TrackId, TrackKind,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub use humhum_paths::ENTRY as MANIFEST_FILE;
pub const TRACKS_DIR: &str = "tracks";
pub const CLIPS_DIR: &str = "clips";
/// Reserved for project-local audio media assets (WAV/FLAC).
pub const MEDIA_DIR: &str = "media";
/// Project scratch data is excluded from persistent snapshots.
pub const TEMP_DIR: &str = ".temp";

#[derive(Debug, Serialize, Deserialize)]
enum ProjectFormat {
    #[serde(rename = "humhum")]
    Humhum,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectManifest {
    format: ProjectFormat,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    audio_routes: Vec<humhum_schema::routing::AudioRoute>,
    schema_version: u32,
    id: Uuid,
    name: String,
    global: GlobalContext,
    master: MasterBus,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    constraints: Vec<CrossTrackConstraint>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    automation: Vec<humhum_schema::automation::AutomationLane>,
    track_order: Vec<TrackId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    take_groups: Vec<TakeGroupFile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    frozen_outputs: Vec<FrozenOutputFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct FrozenOutputFile {
    track_id: TrackId,
    instance_id: Option<humhum_schema::PluginInstanceId>,
    bus_index: u16,
    frames: u64,
    sample_rate: u32,
    stale: bool,
    clip_id: ClipId,
}

#[derive(Debug, Serialize, Deserialize)]
struct TakeGroupFile {
    id: ClipId,
    track_id: TrackId,
    take_ids: Vec<ClipId>,
    comp: Vec<humhum_schema::takes::CompSegment>,
}

#[derive(Debug, Serialize, Deserialize)]
struct ClipRef {
    id: ClipId,
    name: String,
    start_beat: f64,
    duration_beats: f64,
}

#[derive(Debug, Serialize, Deserialize)]
struct TrackFile {
    id: TrackId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    input: Option<humhum_schema::device::TrackInput>,
    name: String,
    color: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    color_mode: Option<humhum_schema::TrackColorMode>,
    kind: TrackKind,
    source: SoundSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_id: Option<String>,
    mixer: MixerChannel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sends: Vec<humhum_schema::SendRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    dsp_chain: Vec<DspSlot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    clips: Vec<ClipRef>,
}

/// Save a `ProjectState` and its referenced `.bin` blobs as a directory-based project bundle:
/// - `project.humhum`: global context, master bus, constraints, and `track_order`
/// - `tracks/<track_id>.json`: track config and lightweight clip index
/// - `clips/<clip_id>.json`: clip payload with compact note/expression formatting
/// - `blobs/<sha256>.bin`: content-addressed non-media binary blobs
/// - `media/`, `.temp/`: reserved asset & scratch directories
pub fn save_project_dir(
    project: &ProjectState,
    blobs: &BlobStore,
    dir: &Path,
) -> Result<(), StateError> {
    let prune = !dir.join("history").join("index.json").is_file();
    save_project_dir_with_options(project, blobs, dir, prune)
}

pub(crate) fn save_project_dir_with_options(
    project: &ProjectState,
    blobs: &BlobStore,
    dir: &Path,
    prune_unreferenced_blobs: bool,
) -> Result<(), StateError> {
    validate_project(project)?;

    if dir.exists() && !dir.is_dir() {
        return Err(StateError::Validation(format!(
            "project path '{}' exists and is not a directory",
            dir.display()
        )));
    }

    let tracks_dir = dir.join(TRACKS_DIR);
    let clips_dir = dir.join(CLIPS_DIR);
    let blobs_dir = dir.join(BLOBS_DIR);
    let media_dir = dir.join(MEDIA_DIR);

    std::fs::create_dir_all(dir)?;
    for folder in [TRACKS_DIR,CLIPS_DIR,BLOBS_DIR,MEDIA_DIR,TEMP_DIR] {
        humhum_paths::ensure_directory(dir,folder)?;
    }

    let referenced = project.referenced_blobs();
    blobs.persist_blobs(dir, &referenced)?;
    let media_files = export_media(project, blobs, &media_dir)?;

    let manifest = ProjectManifest {
        format: ProjectFormat::Humhum,
        audio_routes: project.audio_routes.clone(),
        frozen_outputs: project.frozen_outputs.iter().map(|p| FrozenOutputFile { track_id:p.track_id, instance_id:p.instance_id,
            bus_index:p.bus_index, frames:p.frames, sample_rate:p.sample_rate, stale:p.stale, clip_id:p.clip.id }).collect(),
        schema_version: CURRENT_SCHEMA_VERSION,
        id: project.id,
        name: project.name.clone(),
        global: project.global.clone(),
        master: project.master.clone(),
        constraints: project.constraints.clone(),
        automation: project.automation.clone(),
        take_groups: project.take_groups.iter().map(|group| TakeGroupFile { id: group.id, track_id: group.track_id,
            comp: group.comp.clone(), take_ids: group.takes.iter().map(|take| take.id).collect() }).collect(),
        track_order: project.tracks.iter().map(|t| t.id).collect(),
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)
        .map_err(|e| StateError::Serialization(e.to_string()))?;
    write_if_changed(&dir.join(MANIFEST_FILE), &manifest_json)?;

    let mut active_track_files = HashSet::with_capacity(project.tracks.len());
    let mut active_clip_files = HashSet::new();

    for track in &project.tracks {
        let track_filename = format!("{}.json", track.id);
        active_track_files.insert(track_filename.clone());

        let clip_refs: Vec<ClipRef> = track
            .clips
            .iter()
            .map(|c| ClipRef {
                id: c.id,
                name: c.name.clone(),
                start_beat: c.start_beat,
                duration_beats: c.duration_beats,
            })
            .collect();

        let mut source_for_disk = track.source.clone();
        if let SoundSource::Sampler(s)=&mut source_for_disk {
            for zone in &mut s.zones {
                if let Some(relative)=media_files.get(&zone.file_path) {zone.file_path.clone_from(relative);}
            }
        }

        let track_file = TrackFile {
            id: track.id,
            input: track.input,
            name: track.name.clone(),
            color: track.color.clone(),
            color_mode: track.color_mode,
            kind: track.kind,
            source: source_for_disk,
            profile_id: track.profile_id.clone(),
            mixer: track.mixer.clone(),
            sends: track.sends.clone(),
            dsp_chain: track.dsp_chain.clone(),
            clips: clip_refs,
        };
        let track_json = serde_json::to_string_pretty(&track_file)
            .map_err(|e| StateError::Serialization(e.to_string()))?;
        write_if_changed(&tracks_dir.join(&track_filename), &track_json)?;

    }

    for clip in project.all_clips() {
            let clip_filename = format!("{}.json", clip.id);
            active_clip_files.insert(clip_filename.clone());
            let mut disk_clip = clip.clone();
            if let ClipContent::Audio(audio) = &mut disk_clip.content
                && let Some(relative) = media_files.get(&audio.file_path)
            {
                audio.file_path.clone_from(relative);
            }
            let clip_json = format_clip_json(&disk_clip)?;
            write_if_changed(&clips_dir.join(&clip_filename), &clip_json)?;
    }

    remove_orphan_files_with_ext(&tracks_dir, &active_track_files, "json")?;
    remove_orphan_files_with_ext(&clips_dir, &active_clip_files, "json")?;
    if prune_unreferenced_blobs {
        let keep_files = referenced
            .iter()
            .map(|hash| blob_filename(hash))
            .collect::<Result<HashSet<_>, _>>()?;
        remove_orphan_files_with_ext(&blobs_dir, &keep_files, "bin")?;
    }

    blobs.attach_root(dir.to_path_buf());
    Ok(())
}

pub fn manifest_id(dir: &Path) -> Result<Uuid, StateError> {
    Ok(read_manifest(dir)?.id)
}

fn read_manifest(dir: &Path) -> Result<ProjectManifest, StateError> {
    if !dir.is_dir() {
        return Err(StateError::Validation(format!(
            "project path '{}' is not a directory (expected a directory bundle containing {MANIFEST_FILE})",
            dir.display()
        )));
    }

    let manifest_path = humhum_paths::resolve_under(dir, MANIFEST_FILE)?;
    let manifest_raw = std::fs::read_to_string(&manifest_path)?;
    let manifest: ProjectManifest = serde_json::from_str(&manifest_raw)
        .map_err(|e| StateError::Serialization(format!("failed to parse {MANIFEST_FILE}: {e}")))?;

    if manifest.schema_version != CURRENT_SCHEMA_VERSION {
        return Err(StateError::Validation(format!(
            "unsupported project schema_version {} (expected {CURRENT_SCHEMA_VERSION})",
            manifest.schema_version
        )));
    }

    Ok(manifest)
}

/// Load a directory-based project bundle back into an in-memory `ProjectState` and lazy `BlobStore`.
pub fn load_project_dir(dir: &Path) -> Result<(ProjectState, BlobStore), StateError> {
    let manifest = read_manifest(dir)?;
    let tracks_dir = dir.join(TRACKS_DIR);
    let clips_dir = dir.join(CLIPS_DIR);

    let master = manifest.master;

    let mut tracks = Vec::with_capacity(manifest.track_order.len());
    for track_id in &manifest.track_order {
        let track_path = tracks_dir.join(format!("{track_id}.json"));
        humhum_paths::reject_link(&track_path)?;
        let track_raw = std::fs::read_to_string(&track_path)?;
        let mut track_file: TrackFile = serde_json::from_str(&track_raw).map_err(|e| {
            StateError::Serialization(format!(
                "failed to parse track file '{}': {e}",
                track_path.display()
            ))
        })?;
        if track_file.id != *track_id {
            return Err(StateError::Validation(format!(
                "track file '{}' contains mismatched id {}",
                track_path.display(),
                track_file.id
            )));
        }

        if let SoundSource::Sampler(s)=&mut track_file.source {
            for zone in &mut s.zones {resolve_media_path(dir,&zone.file_path)?;}
        }

        let mut clips = Vec::with_capacity(track_file.clips.len());
        for clip_ref in &track_file.clips {
            clips.push(load_clip(dir, &clips_dir, clip_ref.id)?);
        }

        tracks.push(Track {
            id: track_file.id,
            input: track_file.input,
            name: track_file.name,
            color: track_file.color,
            color_mode: track_file.color_mode,
            kind: track_file.kind,
            source: track_file.source,
            profile_id: track_file.profile_id,
            mixer: track_file.mixer,
            sends: track_file.sends,
            dsp_chain: track_file.dsp_chain,
            clips,
        });
    }

    let take_groups = manifest.take_groups.into_iter().map(|group| {
        let takes = group.take_ids.into_iter().map(|id| load_clip(dir, &clips_dir, id)).collect::<Result<Vec<_>, _>>()?;
        Ok::<_, StateError>(humhum_schema::takes::TakeGroup { id: group.id, track_id: group.track_id, takes, comp: group.comp })
    }).collect::<Result<Vec<_>, _>>()?;
    let project = ProjectState {
        frozen_outputs: manifest.frozen_outputs.into_iter().map(|p| {
            let clip = load_clip(dir, &clips_dir, p.clip_id)?;
            Ok::<_,StateError>(humhum_schema::freeze::FrozenOutput { track_id:p.track_id, instance_id:p.instance_id,
                bus_index:p.bus_index, frames:p.frames, sample_rate:p.sample_rate, stale:p.stale, clip })
        }).collect::<Result<Vec<_>,_>>()?,
        take_groups,
        audio_routes: manifest.audio_routes,
        schema_version: manifest.schema_version,
        id: manifest.id,
        name: manifest.name,
        global: manifest.global,
        master,
        tracks,
        constraints: manifest.constraints,
        automation: manifest.automation,
    };

    validate_project(&project)?;
    let blobs = BlobStore::with_root(dir.to_path_buf());
    blobs.verify_all_exist(&project.referenced_blobs())?;
    Ok((project, blobs))
}

fn load_clip(dir: &Path, clips_dir: &Path, id: ClipId) -> Result<Clip, StateError> {
            let clip_path = clips_dir.join(format!("{}.json", id));
            humhum_paths::reject_link(&clip_path)?;
            let clip_raw = std::fs::read_to_string(&clip_path)?;
            let mut clip: Clip = serde_json::from_str(&clip_raw).map_err(|e| {
                StateError::Serialization(format!(
                    "failed to parse clip file '{}': {e}",
                    clip_path.display()
                ))
            })?;
            if clip.id != id {
                return Err(StateError::Validation(format!(
                    "clip file '{}' contains mismatched id {}",
                    clip_path.display(),
                    clip.id
                )));
            }
            if let ClipContent::Audio(audio) = &mut clip.content {
                resolve_media_path(dir,&audio.file_path)?;
            }
    Ok(clip)
}

fn resolve_media_path(dir:&Path,file_path:&str)->Result<(),StateError> {
    let file=humhum_paths::ProjectPaths::at(dir)?.media_file(file_path)?;
    std::fs::metadata(file)?;
    Ok(())
}

pub(crate) fn media_source(blobs:&BlobStore,file:&str)->Result<PathBuf,StateError>{
    match &blobs.source {
        Some(root)=>Ok(humhum_paths::ProjectPaths::at(root)?.media_file(file)?),
        None=>{
            // The first publication of a DAW import has only host-owned staging files.
            let source=Path::new(file);
            humhum_paths::require_absolute(source)?;
            Ok(source.to_owned())
        }
    }
}

fn export_media(project: &ProjectState, blobs:&BlobStore, media_dir: &Path) -> Result<HashMap<String, String>, StateError> {
    let mut paths = HashMap::new();
    for (id,_,file_path) in project.audio_media() {
        if paths.contains_key(file_path) {
            continue;
        }
        let source = media_source(blobs,file_path)?.canonicalize()?;
        let extension = source.extension().and_then(std::ffi::OsStr::to_str).unwrap_or("wav").to_ascii_lowercase();
        if !matches!(extension.as_str(), "wav" | "flac") {
            return Err(StateError::Validation(format!("unsupported media format '{extension}'")));
        }
        let asset_id = source.file_stem().and_then(std::ffi::OsStr::to_str)
            .and_then(|stem| Uuid::parse_str(stem).ok())
            .map_or_else(|| id.to_string(), |id| id.to_string());
        let mut name = format!("{asset_id}.{extension}");
        let mut destination = humhum_paths::resolve_under(media_dir, &name)?;
        if destination.exists() && destination.canonicalize()? != source {
            use sha2::{Digest,Sha256};
            let digest = |path: &Path| -> Result<_, std::io::Error> {
                let mut hash=Sha256::new();
                std::io::copy(&mut std::fs::File::open(path)?,&mut hash)?;
                Ok(hash.finalize())
            };
            let next=digest(&source)?;
            if next!=digest(&destination)? {
                // A remapped zone keeps its ID. Preserve the previous file for readers of the older snapshot.
                let mut bytes=[0;16];
                bytes.copy_from_slice(&next[..16]);
                name=format!("{}.{extension}",Uuid::from_bytes(bytes));
                destination=humhum_paths::resolve_under(media_dir, &name)?;
                if destination.exists() && digest(&destination)?!=next {
                    return Err(StateError::Validation("media content ID collision".into()));
                }
            }
        }
        if destination.canonicalize().ok().as_ref() != Some(&source) && !destination.exists() {
            let temporary = media_dir.join(format!(".{}.tmp", Uuid::new_v4()));
            let copied = humhum_paths::copy_independent(&source, &temporary).and_then(|_| std::fs::rename(&temporary, &destination));
            if copied.is_err() {
                let _ = std::fs::remove_file(&temporary);
            }
            copied?;
        }
        paths.insert(file_path.to_owned(), format!("{MEDIA_DIR}/{name}"));
    }
    Ok(paths)
}
/// Write file only when contents actually differ so unchanged tracks/clips keep stable mtimes.
fn write_if_changed(path: &Path, content: &str) -> Result<(), StateError> {
    if let Ok(existing) = std::fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    humhum_paths::write_bytes(path, content.as_bytes())?;
    Ok(())
}

fn remove_orphan_files_with_ext(
    dir: &Path,
    keep: &HashSet<String>,
    ext: &str,
) -> Result<(), StateError> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some(ext) {
            continue;
        }
        if let Some(name) = path.file_name().and_then(|s| s.to_str())
            && !keep.contains(name)
        {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}

/// Format a Clip as valid JSON with readable metadata and compact single-line notes/expression chunks.
fn format_clip_json(clip: &Clip) -> Result<String, StateError> {
    match &clip.content {
        ClipContent::Audio(_) => serde_json::to_string_pretty(clip)
            .map_err(|e| StateError::Serialization(e.to_string())),
        ClipContent::Symbolic(sym) if sym.vocal.is_none() && sym.midi_events.is_empty() => format_symbolic_clip_json(clip, sym),
        ClipContent::Symbolic(_) => serde_json::to_string_pretty(clip)
            .map_err(|e| StateError::Serialization(e.to_string())),
    }
}

fn format_symbolic_clip_json(clip: &Clip, sym: &SymbolicClip) -> Result<String, StateError> {
    let mut out = String::with_capacity(256 + sym.notes.len() * 96);
    let id_json =
        serde_json::to_string(&clip.id).map_err(|e| StateError::Serialization(e.to_string()))?;
    let name_json =
        serde_json::to_string(&clip.name).map_err(|e| StateError::Serialization(e.to_string()))?;
    let start_json = serde_json::to_string(&clip.start_beat)
        .map_err(|e| StateError::Serialization(e.to_string()))?;
    let dur_json = serde_json::to_string(&clip.duration_beats)
        .map_err(|e| StateError::Serialization(e.to_string()))?;

    let _ = writeln!(out, "{{");
    let _ = writeln!(out, "  \"id\": {id_json},");
    let _ = writeln!(out, "  \"name\": {name_json},");
    let _ = writeln!(out, "  \"start_beat\": {start_json},");
    let _ = writeln!(out, "  \"duration_beats\": {dur_json},");
    if clip.muted {
        let _ = writeln!(out, "  \"muted\": true,");
    }
    let _ = writeln!(out, "  \"content\": {{");

    let has_notes = !sym.notes.is_empty();
    let has_lanes = !sym.expression_lanes.is_empty();

    if has_notes || has_lanes {
        let _ = writeln!(out, "    \"type\": \"symbolic\",");
    } else {
        let _ = writeln!(out, "    \"type\": \"symbolic\"");
    }

    if has_notes {
        let _ = writeln!(out, "    \"notes\": [");
        for (idx, note) in sym.notes.iter().enumerate() {
            let line = serde_json::to_string(note)
                .map_err(|e| StateError::Serialization(e.to_string()))?;
            let comma = if idx + 1 < sym.notes.len() { "," } else { "" };
            let _ = writeln!(out, "      {line}{comma}");
        }
        if has_lanes {
            let _ = writeln!(out, "    ],");
        } else {
            let _ = writeln!(out, "    ]");
        }
    }

    if has_lanes {
        let _ = writeln!(out, "    \"expression_lanes\": [");
        for (lane_idx, lane) in sym.expression_lanes.iter().enumerate() {
            let kind_json = serde_json::to_string(&lane.kind)
                .map_err(|e| StateError::Serialization(e.to_string()))?;
            let _ = writeln!(out, "      {{");
            let _ = writeln!(out, "        \"kind\": {kind_json},");
            if lane.points.is_empty() {
                let _ = writeln!(out, "        \"points\": []");
            } else {
                let _ = writeln!(out, "        \"points\": [");
                for (chunk_idx, chunk) in lane.points.chunks(4).enumerate() {
                    let mut chunk_str = String::new();
                    for (pt_idx, pt) in chunk.iter().enumerate() {
                        if pt_idx > 0 {
                            chunk_str.push_str(", ");
                        }
                        let pt_json = serde_json::to_string(pt)
                            .map_err(|e| StateError::Serialization(e.to_string()))?;
                        chunk_str.push_str(&pt_json);
                    }
                    let is_last_chunk = (chunk_idx + 1) * 4 >= lane.points.len();
                    let comma = if is_last_chunk { "" } else { "," };
                    let _ = writeln!(out, "          {chunk_str}{comma}");
                }
                let _ = writeln!(out, "        ]");
            }
            let lane_comma = if lane_idx + 1 < sym.expression_lanes.len() {
                ","
            } else {
                ""
            };
            let _ = writeln!(out, "      }}{lane_comma}");
        }
        let _ = writeln!(out, "    ]");
    }

    let _ = writeln!(out, "  }}");
    let _ = write!(out, "}}");
    Ok(out)
}
