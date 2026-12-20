use super::{
    check_extension, db_to_amplitude, internal, invalid, issue, make_report, output_parent,
    valid_class_id,
};
use humhum_state::BlobStore;
use humhum_schema::automation::{AutomationInterpolation, AutomationLane, AutomationTarget};
use humhum_schema::dawproject::{DawProjectIssue, DawProjectReport};
use humhum_schema::device::{AudioInput, TrackInput};
use humhum_schema::{
    Clip, ClipContent, DspKind, DspSlot, OutputTarget, PluginInstanceId, ProjectState, SoundSource,
    Track, TrackKind, Vst3PluginConfig,
};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::Path;
use tonic::Status;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const MASTER_TRACK: &str = "track_master";
const MASTER_CHANNEL: &str = "channel_master";

pub(crate) fn export(
    project: &ProjectState,
    blobs: &BlobStore,
    destination: &Path,
    scratch: &Path,
) -> Result<DawProjectReport, Status> {
    check_extension(destination, "dawproject")?;
    let parent = output_parent(destination)?;
    let staging = tempfile::NamedTempFile::new_in(parent).map_err(internal)?;
    let mut converter = Exporter {
        scratch,
        blobs,
        archive: ZipWriter::new(staging.reopen().map_err(internal)?),
        tempo: humhum_compiler::CompiledTempoMap::build(project.global.sample_rate, &project.global.tempo_map).map_err(internal)?,
        media: HashMap::new(),
        targets: HashSet::new(),
        issues: Vec::new(),
    };
    let projection=humhum_music::diff::editable(project);
    if let Some(model)=&project.global.composition {
        issue(&mut converter.issues,&project.name,"composition",format!("{:?} rendered as editable notes. Program code and editing relationships stay in the source project.",model.model));
    }
    for constraint in &project.constraints {
        issue(&mut converter.issues,constraint.id().to_string(),"constraint","Realized pitches and generated events exported as editable notes. Constraint rules omitted.");
    }
    let xml = converter.project_xml(&projection)?;
    converter.write_xml("project.xml", &xml)?;
    converter.write_xml(
        "metadata.xml",
        &format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<MetaData><Title>{}</Title></MetaData>\n",
            escape(&project.name)
        ),
    )?;
    let Exporter {
        archive, issues, ..
    } = converter;
    archive
        .finish()
        .map_err(internal)?
        .sync_all()
        .map_err(internal)?;
    staging
        .persist(destination)
        .map_err(|error| internal(error.error))?;
    Ok(make_report(project, issues))
}

struct Media {
    path: String,
    channels: u32,
    rate: u32,
    duration: f64,
}

struct Exporter<'a> {
    scratch:&'a Path,
    blobs: &'a BlobStore,
    tempo: humhum_compiler::CompiledTempoMap,
    archive: ZipWriter<File>,
    media: HashMap<String, Media>,
    targets: HashSet<String>,
    issues: Vec<DawProjectIssue>,
}

impl Exporter<'_> {
    fn write_xml(&mut self, name: &str, content: &str) -> Result<(), Status> {
        self.archive
            .start_file(
                name,
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
            )
            .map_err(internal)?;
        self.archive.write_all(content.as_bytes()).map_err(internal)
    }

    fn project_xml(&mut self, project: &ProjectState) -> Result<String, Status> {
        let mut xml = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<Project version=\"1.0\">\n<Application name=\"HumHum\" version=\"{}\"/>\n<Transport>\n",
            env!("CARGO_PKG_VERSION"),
        );
        let tempo = project
            .global
            .tempo_map
            .first()
            .ok_or_else(|| invalid("project has no tempo"))?;
        let meter = project
            .global
            .time_signatures
            .first()
            .ok_or_else(|| invalid("project has no meter"))?;
        let _ = writeln!(
            xml,
            "<Tempo id=\"transport_tempo\" name=\"Tempo\" unit=\"bpm\" value=\"{}\"/><TimeSignature id=\"transport_meter\" numerator=\"{}\" denominator=\"{}\"/>",
            tempo.bpm, meter.numerator, meter.denominator
        );
        xml.push_str("</Transport>\n<Structure>\n");
        let mut parameters = HashMap::<PluginInstanceId, BTreeMap<u32, f32>>::new();
        for lane in &project.automation {
            if let AutomationTarget::Vst3Parameter {
                instance_id,
                param_id,
            } = lane.target
            {
                parameters.entry(instance_id).or_default().insert(
                    param_id,
                    lane.points.first().map_or(0.0, |point| point.value),
                );
            }
        }
        let bus_targets: HashSet<_> = project
            .tracks
            .iter()
            .flat_map(|track| track.sends.iter().map(|send| send.target_bus))
            .collect();
        for track in &project.tracks {
            if let Some(input) = &track.input {
                let assignment = match input {
                    TrackInput::Midi { channel: Some(channel) } => format!("MIDI channel {channel}"),
                    TrackInput::Midi { channel: None } => "all MIDI channels".to_string(),
                    TrackInput::Audio { channels: AudioInput::Device } => "device audio inputs".to_string(),
                    TrackInput::Audio { channels: AudioInput::Mono { channel } } => format!("mono audio channel {channel}"),
                    TrackInput::Audio { channels: AudioInput::Stereo { left, right } } => format!("stereo audio channels {left} and {right}"),
                };
                issue(
                    &mut self.issues, format!("{} ({})", track.name, track.id), "track_input",
                    format!("Local recording input assignment omitted: {assignment}"),
                );
            }
            let (content, role) = match track.kind {
                TrackKind::Instrument => ("notes", "regular"),
                TrackKind::Audio => ("audio", "regular"),
                TrackKind::Bus if bus_targets.contains(&track.id) => ("audio", "effect"),
                TrackKind::Bus => ("audio", "submix"),
            };
            let destination = match track.mixer.output_target {
                OutputTarget::Master => MASTER_CHANNEL.to_owned(),
                OutputTarget::Bus { bus_id } => format!("channel_{bus_id}"),
            };
            let id = track.id;
            let name = escape(&track.name);
            let _ = writeln!(
                xml,
                "<Track id=\"track_{id}\" name=\"{name}\" color=\"{}\" contentType=\"{content}\" loaded=\"true\">",
                escape(&track.color)
            );
            let _ = writeln!(
                xml,
                "<Channel id=\"channel_{id}\" audioChannels=\"2\" role=\"{role}\" destination=\"{destination}\" solo=\"{}\">",
                track.mixer.solo
            );
            let source_device = match &track.source {
                SoundSource::ExternalVst3(config) => Some(config),
                SoundSource::NativeSynth(_) | SoundSource::Vocal(_) | SoundSource::Sampler(_) => {
                    issue(
                        &mut self.issues,
                        &track.name,
                        "source",
                        "HumHum sound source omitted. Note content is included",
                    );
                    None
                }
                _ => None,
            };
            self.devices(
                &mut xml,
                project.global.sample_rate,
                &track.name,
                source_device,
                &track.dsp_chain,
                &parameters,
            )?;
            let _ = writeln!(
                xml,
                "<Mute value=\"{}\"/><Pan id=\"pan_{id}\" unit=\"normalized\" min=\"0\" max=\"1\" value=\"{}\"/>",
                track.mixer.mute,
                (track.mixer.pan + 1.0) * 0.5
            );
            self.targets.insert(format!("pan_{id}"));
            if !track.sends.is_empty() {
                xml.push_str("<Sends>\n");
                for send in &track.sends {
                    let bus = send.target_bus;
                    let send_type = if send.pre_fader { "pre" } else { "post" };
                    let target = format!("send_{id}_{bus}");
                    let _ = writeln!(
                        xml,
                        "<Send destination=\"channel_{bus}\" type=\"{send_type}\"><Volume id=\"{target}\" unit=\"linear\" min=\"0\" max=\"4\" value=\"{}\"/></Send>",
                        db_to_amplitude(send.gain_db)
                    );
                    self.targets.insert(target);
                }
                xml.push_str("</Sends>\n");
            }
            let _ = writeln!(
                xml,
                "<Volume id=\"volume_{id}\" unit=\"linear\" min=\"0\" max=\"4\" value=\"{}\"/></Channel></Track>",
                db_to_amplitude(track.mixer.volume_db)
            );
            self.targets.insert(format!("volume_{id}"));
        }
        let _ = writeln!(
            xml,
            "<Track id=\"{MASTER_TRACK}\" name=\"Master\" contentType=\"audio\"><Channel id=\"{MASTER_CHANNEL}\" audioChannels=\"2\" role=\"master\">"
        );
        self.devices(
            &mut xml,
            project.global.sample_rate,
            "Master",
            None,
            &project.master.dsp_chain,
            &parameters,
        )?;
        let _ = writeln!(
            xml,
            "<Volume unit=\"linear\" min=\"0\" max=\"4\" value=\"{}\"/></Channel></Track></Structure>",
            db_to_amplitude(project.master.volume_db)
        );
        xml.push_str("<Arrangement>\n<Lanes timeUnit=\"beats\">\n");
        for track in &project.tracks {
            let _ = writeln!(xml, "<Lanes track=\"track_{}\">", track.id);
            xml.push_str("<Clips>\n");
            for clip in &track.clips {
                self.clip(&mut xml, track, clip)?;
            }
            xml.push_str("</Clips>\n");
            for lane in project
                .automation
                .iter()
                .filter(|lane| lane.track_id == Some(track.id))
            {
                self.automation(&mut xml, lane, &track.name, Some(track));
            }
            xml.push_str("</Lanes>\n");
        }
        let _ = writeln!(xml, "<Lanes track=\"{MASTER_TRACK}\">");
        for lane in project
            .automation
            .iter()
            .filter(|lane| lane.track_id.is_none())
        {
            self.automation(&mut xml, lane, "Master", None);
        }
        xml.push_str("</Lanes></Lanes>\n");
        if !project.global.sections.is_empty() || !project.global.chord_track.is_empty() {
            xml.push_str("<Markers timeUnit=\"beats\">\n");
            for section in &project.global.sections {
                let _ = writeln!(
                    xml,
                    "<Marker name=\"{}\" color=\"{}\" time=\"{}\"/>",
                    escape(&section.name),
                    escape(&section.color),
                    section.start_beat
                );
                issue(
                    &mut self.issues,
                    &section.name,
                    "section_duration",
                    "Section start exported as an arrangement marker. Duration omitted",
                );
            }
            for chord in &project.global.chord_track{
                let _=writeln!(xml,"<Marker name=\"Chord · {}\" time=\"{}\"/>",escape(&chord.label),chord.start_beat);
            }
            xml.push_str("</Markers>\n");
        }
        xml.push_str("<TempoAutomation timeUnit=\"beats\" unit=\"bpm\"><Target parameter=\"transport_tempo\"/>\n");
        for point in &project.global.tempo_map {
            let _ = writeln!(
                xml,
                "<RealPoint time=\"{}\" value=\"{}\" interpolation=\"hold\"/>",
                point.beat, point.bpm
            );
        }
        xml.push_str("</TempoAutomation>\n<TimeSignatureAutomation timeUnit=\"beats\"><Target parameter=\"transport_meter\"/>\n");
        for point in &project.global.time_signatures {
            let _ = writeln!(
                xml,
                "<TimeSignaturePoint time=\"{}\" numerator=\"{}\" denominator=\"{}\"/>",
                point.beat, point.numerator, point.denominator
            );
        }
        xml.push_str("</TimeSignatureAutomation>\n</Arrangement>\n</Project>\n");
        for chord in &project.global.chord_track {
            issue(
                &mut self.issues,
                format!("{} at beat {}", chord.label, chord.start_beat),
                "chord",
                "Chord label and start exported as a marker. Harmonic function and duration omitted",
            );
        }
        for port in &project.frozen_outputs {
            issue(&mut self.issues,format!("{} output {}",port.track_id,port.bus_index),"frozen_output",
                "The archive contains the editable source track. Portable frozen WAVs and freeze state are preserved in native HumHum projects.");
        }
        for route in &project.audio_routes {
            issue(&mut self.issues, route.key(), "audio_route", "Plugin bus or physical cue route omitted");
        }
        if project.global.loop_region.is_some() {
            issue(
                &mut self.issues,
                &project.name,
                "transport_loop",
                "Project transport loop omitted",
            );
        }
        if project.global.key_signature != Default::default() {
            issue(
                &mut self.issues,
                &project.name,
                "key_signature",
                "HumHum key signature omitted",
            );
        }
        Ok(xml)
    }

    fn devices(
        &mut self,
        xml: &mut String,
        sample_rate: u32,
        owner: &str,
        source: Option<&Vst3PluginConfig>,
        chain: &[DspSlot],
        parameters: &HashMap<PluginInstanceId, BTreeMap<u32, f32>>,
    ) -> Result<(), Status> {
        if source.is_none() && chain.is_empty() {
            return Ok(());
        }
        xml.push_str("<Devices>\n");
        if let Some(config) = source {
            self.device(
                xml,
                owner,
                config,
                !config.installation_id.is_empty(),
                sample_rate,
                parameters,
            )?;
        }
        for slot in chain {
            if let DspKind::ExternalVst3(config) = &slot.kind {
                self.device(xml, owner, config, slot.enabled, sample_rate, parameters)?;
            } else {
                issue(
                    &mut self.issues,
                    format!("{owner} / {}", slot.id),
                    "native_effect",
                    "HumHum DSP device omitted",
                );
            }
        }
        xml.push_str("</Devices>\n");
        Ok(())
    }

    fn device(
        &mut self,
        xml: &mut String,
        owner: &str,
        config: &Vst3PluginConfig,
        enabled: bool,
        sample_rate: u32,
        parameters: &HashMap<PluginInstanceId, BTreeMap<u32, f32>>,
    ) -> Result<(), Status> {
        if let Some(selection) = &config.instrument_selection {
            issue(
                &mut self.issues,
                format!("{owner} / {} ({})", config.plugin_name, config.instance_id),
                "instrument_selection",
                format!("Host library selection '{}' and its local identifier are omitted. Plugin playback state is carried separately by a VST3 preset when available.", selection.name),
            );
        }
        let (class_id, preset) =
            match crate::vst3_manager::interchange_preset(config, self.blobs, sample_rate,self.scratch) {
            Ok(result) => result,
            Err(error) => {
                issue(
                    &mut self.issues,
                    &config.plugin_name,
                    "vst3_state",
                    format!("Preset not available: {error}"),
                );
                let Some(id) = &config.class_id else {
                    return Ok(());
                };
                (id.clone(), None)
            }
        };
        if !valid_class_id(&class_id) {
            issue(
                &mut self.issues,
                &config.plugin_name,
                "vst3_class_id",
                "Device omitted because it does not have a valid VST3 ClassID",
            );
            return Ok(());
        }
        let cid = class_id.to_ascii_uppercase();
        let role = if config.is_instrument {
            "instrument"
        } else {
            "audioFX"
        };
        let id = config.instance_id;
        let _ = writeln!(
            xml,
            "<Vst3Plugin id=\"device_{id}\" deviceID=\"{cid}\" deviceName=\"{}\" deviceVendor=\"{}\" deviceRole=\"{role}\" loaded=\"true\">",
            escape(&config.plugin_name),
            escape(&config.vendor)
        );
        if let Some(values) = parameters.get(&id) {
            xml.push_str("<Parameters>\n");
            for (&param_id, &value) in values {
                let target = plugin_parameter_id(id, param_id);
                let _ = writeln!(
                    xml,
                    "<RealParameter id=\"{target}\" parameterID=\"{}\" value=\"{value}\" min=\"0\" max=\"1\" unit=\"normalized\"/>",
                    param_id as i32
                );
                self.targets.insert(target);
            }
            xml.push_str("</Parameters>\n");
        }
        let _ = writeln!(xml, "<Enabled value=\"{enabled}\"/>");
        if let Some(bytes) = preset {
            let path = format!("plugins/{id}.vstpreset");
            self.archive
                .start_file(&path, SimpleFileOptions::default())
                .map_err(internal)?;
            self.archive.write_all(&bytes).map_err(internal)?;
            let _ = writeln!(xml, "<State path=\"{path}\"/>");
        }
        xml.push_str("</Vst3Plugin>\n");
        Ok(())
    }

    fn clip(&mut self, xml: &mut String, track: &Track, clip: &Clip) -> Result<(), Status> {
        let name = escape(&clip.name);
        let active = !clip.muted;
        let time = clip.start_beat;
        let duration = clip.duration_beats;
        let label = format!("{} / {} ({})", track.name, clip.name, clip.id);
        match &clip.content {
            ClipContent::Symbolic(notes) => {
                if !notes.midi_events.is_empty() {
                    issue(&mut self.issues, &label, "midi_events",
                        "Discrete MIDI channel events omitted. Standard MIDI export preserves these events");
                }
                let _ = writeln!(
                    xml,
                    "<Clip name=\"{name}\" time=\"{time}\" duration=\"{duration}\" contentTimeUnit=\"beats\" playStart=\"0\" enable=\"{active}\"><Notes>"
                );
                if !notes.expression_lanes.is_empty() || notes.vocal.is_some() {
                    issue(
                        &mut self.issues,
                        &label,
                        "expression",
                        "HumHum clip expression or vocal lyrics omitted",
                    );
                }
                for note in &notes.notes {
                    if !note.articulation.is_normal()
                        || note.performance.is_some()
                        || note.humanize_offset_ms != 0.0
                    {
                        issue(
                            &mut self.issues,
                            format!("{label} / {}", note.id),
                            "note_performance",
                            "HumHum-specific articulation, performance or humanization omitted",
                        );
                    }
                    let _ = writeln!(
                        xml,
                        "<Note time=\"{}\" duration=\"{}\" channel=\"{}\" key=\"{}\" vel=\"{}\"/>",
                        note.start_beat, note.duration_beats, note.channel - 1, note.pitch, note.velocity
                    );
                }
                xml.push_str("</Notes></Clip>\n");
            }
            ClipContent::Audio(audio) => {
                if !self.media.contains_key(&audio.file_path) {
                    let file = Path::new(&audio.file_path);
                    let channels = humhum_audio::assets::audio_file_info(file);
                    let (channels, rate, asset_duration) = match channels {
                        Ok(info) => info,
                        Err(error) => {
                            issue(
                                &mut self.issues,
                                &label,
                                "media_file",
                                format!("Audio clip omitted: {error}"),
                            );
                            return Ok(());
                        }
                    };
                    let extension = file
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .unwrap_or("wav")
                        .to_ascii_lowercase();
                    let path = format!("audio/{}.{extension}", clip.id);
                    let mut input = File::open(file).map_err(internal)?;
                    let options = SimpleFileOptions::default().large_file(
                        input.metadata().map_err(internal)?.len() >= u64::from(u32::MAX),
                    );
                    self.archive.start_file(&path, options).map_err(internal)?;
                    io::copy(&mut input, &mut self.archive).map_err(internal)?;
                    self.media.insert(
                        audio.file_path.clone(),
                        Media {
                            path,
                            channels,
                            rate,
                            duration: asset_duration,
                        },
                    );
                }
                let media = self
                    .media
                    .get(&audio.file_path)
                    .ok_or_else(|| internal("embedded media entry is missing"))?;
                if audio.gain_db != 0.0 {
                    issue(
                        &mut self.issues,
                        &label,
                        "clip_gain",
                        "Clip gain omitted. XML 1.0 has no dedicated clip gain field",
                    );
                }
                let (time, duration, trim) = if let Some(window) = audio.source_window {
                    let visible = self.tempo.beat_to_seconds(time + duration) - self.tempo.beat_to_seconds(time);
                    let fade_leading = window.fade_in_elapsed_sec.unwrap_or(window.leading_sec);
                    let _ = writeln!(xml,
                        "<Clip name=\"{name}\" time=\"{time}\" duration=\"{duration}\" contentTimeUnit=\"seconds\" playStart=\"{}\" enable=\"{active}\"><Clips timeUnit=\"seconds\">",
                        fade_leading);
                    (0.0, visible + fade_leading + window.trailing_sec,
                        if window.fade_in_elapsed_sec.is_some() { audio.trim_start_sec - fade_leading } else { window.original_trim_sec })
                } else {
                    (time, duration, audio.trim_start_sec)
                };
                let _ = writeln!(
                    xml,
                    "<Clip name=\"{name}\" time=\"{time}\" duration=\"{duration}\" contentTimeUnit=\"seconds\" playStart=\"{}\" fadeTimeUnit=\"seconds\" fadeInTime=\"{}\" fadeOutTime=\"{}\" enable=\"{active}\">",
                    trim,
                    audio.fade_in_ms * 0.001,
                    audio.fade_out_ms * 0.001
                );
                let _ = writeln!(
                    xml,
                    "<Audio timeUnit=\"seconds\" channels=\"{}\" sampleRate=\"{}\" duration=\"{}\"><File path=\"{}\"/></Audio></Clip>",
                    media.channels,
                    media.rate,
                    media.duration,
                    escape(&media.path)
                );
                if audio.source_window.is_some() {
                    xml.push_str("</Clips></Clip>\n");
                }
            }
        }
        Ok(())
    }

    fn automation(
        &mut self,
        xml: &mut String,
        lane: &AutomationLane,
        owner: &str,
        track: Option<&Track>,
    ) {
        let (parameter, unit) = match (lane.target, track) {
            (AutomationTarget::Volume, Some(track)) => (format!("volume_{}", track.id), "decibel"),
            (AutomationTarget::Pan, Some(track)) => (format!("pan_{}", track.id), "normalized"),
            (AutomationTarget::ReverbSend { bus_id }, Some(track)) => {
                (format!("send_{}_{bus_id}", track.id), "decibel")
            }
            (
                AutomationTarget::Vst3Parameter {
                    instance_id,
                    param_id,
                },
                _,
            ) => (plugin_parameter_id(instance_id, param_id), "normalized"),
            _ => {
                issue(
                    &mut self.issues,
                    owner,
                    "automation",
                    format!("HumHum {:?} lane omitted", lane.target),
                );
                return;
            }
        };
        if !self.targets.contains(&parameter) {
            issue(
                &mut self.issues,
                owner,
                "automation_target",
                format!("Unresolved automation target {parameter} omitted"),
            );
            return;
        }
        let _ = writeln!(
            xml,
            "<Points timeUnit=\"beats\" unit=\"{unit}\"><Target parameter=\"{parameter}\"/>"
        );
        for point in &lane.points {
            let value = if matches!(lane.target, AutomationTarget::Pan) {
                (point.value + 1.0) * 0.5
            } else {
                point.value
            };
            let mode = if point.interpolation == AutomationInterpolation::Hold {
                "hold"
            } else {
                "linear"
            };
            let _ = writeln!(
                xml,
                "<RealPoint time=\"{}\" value=\"{value}\" interpolation=\"{mode}\"/>",
                point.beat
            );
        }
        xml.push_str("</Points>\n");
    }
}

fn plugin_parameter_id(instance_id: PluginInstanceId, param_id: u32) -> String {
    format!("parameter_{instance_id}_{param_id}")
}

fn escape(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\n' => output.push_str("&#xA;"),
            '\r' => output.push_str("&#xD;"),
            '\t' => output.push_str("&#x9;"),
            '\u{0}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => output.push('\u{FFFD}'),
            _ => output.push(ch),
        }
    }
    output
}
