use super::{
    PreparedImport, amplitude_to_db, check_extension, internal, invalid, issue, make_report,
    valid_class_id,
};
use humhum_state::BlobStore;
use humhum_compiler::CompiledTempoMap;
use humhum_schema::automation::{
    AutomationInterpolation, AutomationLane, AutomationPoint, AutomationTarget,
};
use humhum_schema::dawproject::DawProjectIssue;
use humhum_schema::project::Vst3PluginConfig;
use humhum_schema::{
    AudioClip, Clip, ClipContent, ClipId, DspKind, DspNodeId, DspSlot, MixerChannel, NoteId,
    OutputTarget, PluginInstanceId, ProjectState, SemanticNote, SendRoute, SoundSource,
    SymbolicClip, TempoPoint, TimeSignaturePoint, Track, TrackId, TrackKind, Vst3PluginDescriptor,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use tonic::Status;
use zip::ZipArchive;

const MAX_XML_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PRESET_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MEDIA_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_TREE_DEPTH: usize = 32;

pub(crate) fn preflight(
    path: &Path,
    catalog: &[Vst3PluginDescriptor],
    temp: &Path,
) -> Result<PreparedImport, Status> {
    check_extension(path, "dawproject")?;
    let mut archive = ZipArchive::new(File::open(path).map_err(invalid)?).map_err(invalid)?;
    let text = String::from_utf8(read_entry(&mut archive, "project.xml", MAX_XML_BYTES)?)
        .map_err(invalid)?;
    let xml = parse_xml(&text)?;
    let root = xml.root_element();
    if !root.has_tag_name("Project") || root.attribute("version") != Some("1.0") {
        return Err(invalid("only DAWproject Project version 1.0 is supported"));
    }
    let mut issues = Vec::new();
    let title = read_title(&mut archive, &mut issues)?;
    let directory = humhum_paths::scratch(temp).map_err(internal)?;
    let media_directory = directory.path().join(humhum_state::MEDIA_DIR);
    std::fs::create_dir(&media_directory).map_err(internal)?;
    let mut reader = Importer {
        archive,
        catalog,
        blobs: BlobStore::new(),
        media_directory,
        media: HashMap::new(),
        media_bytes: 0,
        sources: HashMap::new(),
        targets: HashMap::new(),
        lanes: HashSet::new(),
        issues,
    };
    let mut project = ProjectState::new(title.unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }));
    let tempo = import_transport(root, &mut project, &mut reader.issues)?;
    reader.read_structure(child(root, "Structure"), &mut project)?;
    humhum_state::color_imported_tracks(&mut project.tracks);
    if let Some(arrangement) = child(root, "Arrangement") {
        if let Some(lanes) = child(arrangement, "Lanes") {
            reader.read_lanes(lanes, None, TimeUnit::Beats, &tempo, &mut project, 0)?;
        }
        if let Some(markers) = child(arrangement, "Markers") {
            for marker in children(markers, "Marker") {
                issue(
                    &mut reader.issues,
                    label(marker),
                    "marker",
                    "Arrangement marker has no matching point marker in HumHum",
                );
            }
        }
    }
    if let Some(scenes) = child(root, "Scenes") {
        for scene in children(scenes, "Scene") {
            issue(
                &mut reader.issues,
                label(scene),
                "scene",
                "Clip launcher scene omitted",
            );
        }
    }
    humhum_state::save_project_dir(&project, &reader.blobs, directory.path()).map_err(invalid)?;
    let report = make_report(&project, reader.issues);
    Ok(PreparedImport { directory, report })
}

fn parse_xml(text: &str) -> Result<Document<'_>, Status> {
    Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 1_000_000,
            ..Default::default()
        },
    )
    .map_err(invalid)
}

fn read_entry(archive: &mut ZipArchive<File>, name: &str, limit: u64) -> Result<Vec<u8>, Status> {
    let mut entry = archive
        .by_name(name)
        .map_err(|error| invalid(format!("{name}: {error}")))?;
    if !entry.is_file() || entry.size() > limit {
        return Err(invalid(format!(
            "{name} is not a file or exceeds the supported size"
        )));
    }
    let mut bytes = Vec::new();
    (&mut entry)
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(invalid)?;
    if bytes.len() as u64 > limit {
        return Err(invalid(format!("{name} exceeds the supported size")));
    }
    Ok(bytes)
}

fn read_title(
    archive: &mut ZipArchive<File>,
    issues: &mut Vec<DawProjectIssue>,
) -> Result<Option<String>, Status> {
    if archive.index_for_name("metadata.xml").is_none() {
        return Ok(None);
    }
    let bytes = read_entry(archive, "metadata.xml", MAX_XML_BYTES)?;
    let text = std::str::from_utf8(&bytes).map_err(invalid)?;
    let xml = parse_xml(text)?;
    let root = xml.root_element();
    for field in root
        .children()
        .filter(Node::is_element)
        .filter(|node| !node.has_tag_name("Title"))
    {
        if field.text().is_some_and(|value| !value.trim().is_empty()) {
            issue(issues, field.tag_name().name(), "metadata", "Field omitted");
        }
    }
    Ok(child(root, "Title")
        .and_then(|node| node.text())
        .filter(|name| !name.trim().is_empty())
        .map(str::to_owned))
}

type Xml<'a, 'input> = Node<'a, 'input>;

fn child<'a, 'input>(node: Xml<'a, 'input>, tag: &str) -> Option<Xml<'a, 'input>> {
    node.children().find(|item| item.has_tag_name(tag))
}

fn children<'a, 'input>(
    node: Xml<'a, 'input>,
    tag: &'static str,
) -> impl Iterator<Item = Xml<'a, 'input>> {
    node.children().filter(move |item| item.has_tag_name(tag))
}

fn label<'a>(node: Xml<'a, '_>) -> &'a str {
    node.attribute("name")
        .or_else(|| node.attribute("id"))
        .unwrap_or(node.tag_name().name())
}

fn number(node: Xml<'_, '_>, attribute: &str) -> Option<f64> {
    node.attribute(attribute)?
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn enabled(node: Xml<'_, '_>, attribute: &str, default: bool) -> bool {
    match node.attribute(attribute) {
        Some("true" | "1") => true,
        Some("false" | "0") => false,
        _ => default,
    }
}

fn volume(node: Xml<'_, '_>, value: f32) -> f32 {
    match node.attribute("unit") {
        Some("decibel") => value,
        Some("percent") => amplitude_to_db(value * 0.01),
        _ => amplitude_to_db(value),
    }
}

fn pan(node: Xml<'_, '_>, value: f32) -> f32 {
    if node.attribute("unit") == Some("percent") {
        (value * 0.02 - 1.0).clamp(-1.0, 1.0)
    } else {
        (value * 2.0 - 1.0).clamp(-1.0, 1.0)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum TimeUnit {
    Beats,
    Seconds,
}

impl TimeUnit {
    fn read(node: Xml<'_, '_>, attribute: &str, inherited: Self) -> Self {
        match node.attribute(attribute) {
            Some("beats") => Self::Beats,
            Some("seconds") => Self::Seconds,
            _ => inherited,
        }
    }

    fn beat(self, position: f64, tempo: &CompiledTempoMap) -> f64 {
        match self {
            Self::Beats => position,
            Self::Seconds => tempo.seconds_to_beat(position),
        }
    }

    fn at_beat(self, position: f64, tempo: &CompiledTempoMap) -> f64 {
        match self {
            Self::Beats => position,
            Self::Seconds => tempo.beat_to_seconds(position),
        }
    }
}

fn import_transport(
    root: Xml<'_, '_>,
    project: &mut ProjectState,
    issues: &mut Vec<DawProjectIssue>,
) -> Result<CompiledTempoMap, Status> {
    let transport = child(root, "Transport");
    let arrangement = child(root, "Arrangement");
    let initial_bpm = transport
        .and_then(|node| child(node, "Tempo"))
        .and_then(|node| number(node, "value"))
        .unwrap_or(120.0);
    project.global.tempo_map = vec![TempoPoint {
        beat: 0.0,
        bpm: initial_bpm.clamp(20.0, 300.0),
    }];
    if !(20.0..=300.0).contains(&initial_bpm) {
        issue(
            issues,
            "Transport",
            "tempo",
            format!("{initial_bpm} BPM clamped to HumHum's 20–300 BPM range"),
        );
    }
    if let Some(points) = arrangement.and_then(|node| child(node, "TempoAutomation")) {
        let mut nodes: Vec<_> = children(points, "RealPoint")
            .filter_map(|node| Some((number(node, "time")?, number(node, "value")?, node)))
            .collect();
        nodes.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut previous = (0.0, 0.0, project.global.tempo_map[0].bpm);
        for (time, bpm, node) in nodes {
            if time < 0.0 {
                issue(issues, label(node), "tempo", "Negative time point omitted");
                continue;
            }
            let beat = if TimeUnit::read(points, "timeUnit", TimeUnit::Beats) == TimeUnit::Seconds {
                previous.1 + (time - previous.0) * previous.2 / 60.0
            } else {
                time
            };
            if !(20.0..=300.0).contains(&bpm) {
                issue(
                    issues,
                    format!("Tempo at {time}"),
                    "tempo",
                    format!("{bpm} BPM clamped to HumHum's 20–300 BPM range"),
                );
            }
            if node.attribute("interpolation") == Some("linear") {
                issue(
                    issues,
                    format!("Tempo at {time}"),
                    "tempo_ramp",
                    "Linear tempo ramp converted to a step",
                );
            }
            let bpm = bpm.clamp(20.0, 300.0);
            let point = TempoPoint { beat, bpm };
            if let Some(last) = project
                .global
                .tempo_map
                .last_mut()
                .filter(|last| last.beat == beat)
            {
                *last = point;
            } else {
                project.global.tempo_map.push(point);
            }
            previous = (time, beat, bpm);
        }
    }
    let tempo = CompiledTempoMap::build(project.global.sample_rate, &project.global.tempo_map)
        .map_err(invalid)?;
    if let Some(signature) = transport.and_then(|node| child(node, "TimeSignature")) {
        if let Some(point) = meter(signature, 0.0) {
            project.global.time_signatures = vec![point];
        } else {
            issue(
                issues,
                "Transport",
                "meter",
                "Invalid or unsupported initial time signature",
            );
        }
    }
    if let Some(points) = arrangement.and_then(|node| child(node, "TimeSignatureAutomation")) {
        let unit = TimeUnit::read(points, "timeUnit", TimeUnit::Beats);
        for node in children(points, "TimeSignaturePoint") {
            if let Some(point) = number(node, "time")
                .filter(|value| *value >= 0.0)
                .and_then(|time| meter(node, unit.beat(time, &tempo)))
            {
                project
                    .global
                    .time_signatures
                    .retain(|prev| prev.beat != point.beat);
                project.global.time_signatures.push(point);
            } else {
                issue(
                    issues,
                    label(node),
                    "meter",
                    "Invalid or unsupported time signature point omitted",
                );
            }
        }
        project
            .global
            .time_signatures
            .sort_by(|left, right| left.beat.total_cmp(&right.beat));
    }
    Ok(tempo)
}

fn meter(node: Xml<'_, '_>, beat: f64) -> Option<TimeSignaturePoint> {
    let numerator = node.attribute("numerator")?.parse::<u8>().ok()?;
    let denominator = node.attribute("denominator")?.parse::<u8>().ok()?;
    (numerator > 0 && denominator.is_power_of_two()).then_some(TimeSignaturePoint {
        beat,
        numerator,
        denominator,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Destination {
    Master,
    Track(TrackId, TrackKind),
}

#[derive(Clone, Copy)]
enum ValueUnit {
    GainLinear,
    GainDecibels,
    GainPercent,
    PanNormalized,
    PanPercent,
    Identity,
}

impl ValueUnit {
    fn gain(parameter: Xml<'_, '_>) -> Self {
        match parameter.attribute("unit") {
            Some("decibel") => Self::GainDecibels,
            Some("percent") => Self::GainPercent,
            _ => Self::GainLinear,
        }
    }

    fn pan(parameter: Xml<'_, '_>) -> Self {
        if parameter.attribute("unit") == Some("percent") {
            Self::PanPercent
        } else {
            Self::PanNormalized
        }
    }

    fn apply(self, value: f32) -> f32 {
        match self {
            Self::GainLinear => amplitude_to_db(value),
            Self::GainPercent => amplitude_to_db(value * 0.01),
            Self::PanNormalized => (value * 2.0 - 1.0).clamp(-1.0, 1.0),
            Self::PanPercent => (value * 0.02 - 1.0).clamp(-1.0, 1.0),
            Self::GainDecibels | Self::Identity => value,
        }
    }
}

#[derive(Clone, Copy)]
struct Binding {
    track_id: Option<TrackId>,
    target: AutomationTarget,
    unit: ValueUnit,
}

struct Importer<'a> {
    archive: ZipArchive<File>,
    catalog: &'a [Vst3PluginDescriptor],
    blobs: BlobStore,
    media_directory: PathBuf,
    media: HashMap<String, String>,
    media_bytes: u64,
    sources: HashMap<String, Destination>,
    targets: HashMap<String, Binding>,
    lanes: HashSet<(Option<TrackId>, AutomationTarget)>,
    issues: Vec<DawProjectIssue>,
}

fn channel_of<'a, 'input>(node: Xml<'a, 'input>) -> Option<Xml<'a, 'input>> {
    if node.has_tag_name("Channel") {
        Some(node)
    } else {
        child(node, "Channel")
    }
}

fn collect_tracks<'a, 'input>(
    node: Xml<'a, 'input>,
    parent: Option<&'a str>,
    depth: usize,
    tracks: &mut Vec<(Xml<'a, 'input>, Option<&'a str>)>,
) -> Result<(), Status> {
    if depth >= MAX_TREE_DEPTH {
        return Err(invalid("DAWproject track hierarchy is too deep"));
    }
    for entry in node
        .children()
        .filter(|item| item.has_tag_name("Track") || (depth == 0 && item.has_tag_name("Channel")))
    {
        tracks.push((entry, parent));
        let route = channel_of(entry)
            .and_then(|channel| channel.attribute("id"))
            .or_else(|| entry.attribute("id"))
            .or(parent);
        if entry.has_tag_name("Track") {
            collect_tracks(entry, route, depth + 1, tracks)?;
        }
    }
    Ok(())
}

impl Importer<'_> {
    fn read_structure(
        &mut self,
        structure: Option<Xml<'_, '_>>,
        project: &mut ProjectState,
    ) -> Result<(), Status> {
        let Some(structure) = structure else {
            return Ok(());
        };
        let mut ordered = Vec::new();
        collect_tracks(structure, None, 0, &mut ordered)?;
        let mut mapping = Vec::with_capacity(ordered.len());
        let mut master_seen = false;
        for (node, parent) in ordered {
            let channel = channel_of(node);
            let role = channel
                .and_then(|channel| channel.attribute("role"))
                .unwrap_or("regular");
            let content = node.attribute("contentType").unwrap_or("");
            let contains = |kind| content.split_ascii_whitespace().any(|item| item == kind);
            let is_group = children(node, "Track").next().is_some();
            let destination = match role {
                "master" if !master_seen => {
                    master_seen = true;
                    Destination::Master
                }
                "master" | "vca" => {
                    issue(
                        &mut self.issues,
                        label(node),
                        "channel",
                        format!("Unsupported {role} channel omitted"),
                    );
                    continue;
                }
                _ => {
                    let kind = if matches!(role, "effect" | "submix")
                        || is_group
                        || node.has_tag_name("Channel")
                    {
                        TrackKind::Bus
                    } else if contains("audio") {
                        if contains("notes") {
                            issue(
                                &mut self.issues,
                                label(node),
                                "mixed_track",
                                "Audio and notes are retained; HumHum plays one source type per track",
                            );
                        }
                        TrackKind::Audio
                    } else {
                        TrackKind::Instrument
                    };
                    Destination::Track(TrackId::new(), kind)
                }
            };
            for id in [
                node.attribute("id"),
                channel.and_then(|channel| channel.attribute("id")),
            ]
            .into_iter()
            .flatten()
            {
                if let Some(previous) = self.sources.insert(id.to_owned(), destination)
                    && previous != destination
                {
                    return Err(invalid(format!("duplicate DAWproject object ID {id}")));
                }
            }
            mapping.push((node, channel, parent, destination));
        }

        for (node, channel, parent, destination) in mapping {
            let devices = channel.and_then(|node| child(node, "Devices"));
            let mut chain = Vec::new();
            let mut instrument = None;
            let scope = match destination {
                Destination::Track(id, _) => Some(id),
                Destination::Master => None,
            };
            if let Some(devices) = devices {
                for device in devices.children().filter(Node::is_element) {
                    let role = device.attribute("deviceRole").unwrap_or("audioFX");
                    let name = device.attribute("deviceName").unwrap_or(label(device));
                    if !device.has_tag_name("Vst3Plugin")
                        || !matches!(role, "instrument" | "audioFX")
                    {
                        issue(
                            &mut self.issues,
                            name,
                            "device",
                            format!("{} ({role}) omitted", device.tag_name().name()),
                        );
                        continue;
                    }
                    let active =
                        child(device, "Enabled").is_none_or(|entry| enabled(entry, "value", true));
                    let is_instrument = role == "instrument";
                    if is_instrument
                        && (!matches!(destination, Destination::Track(_, TrackKind::Instrument))
                            || instrument.is_some())
                    {
                        issue(
                            &mut self.issues,
                            name,
                            "device",
                            "Additional or out-of-scope instrument omitted",
                        );
                        continue;
                    }
                    let Some(mut config) = self.read_plugin(device, is_instrument, name)? else {
                        continue;
                    };
                    if is_instrument && !active {
                        // Source-level bypass is represented by keeping the device pending until it is reconnected.
                        config.installation_id.clear();
                        issue(
                            &mut self.issues,
                            name,
                            "disabled_instrument",
                            "Instrument retained as inactive and can be reconnected",
                        );
                    }
                    let instance = config.instance_id;
                    if is_instrument {
                        instrument = Some(config);
                    } else {
                        chain.push(DspSlot {
                            id: DspNodeId::new(),
                            enabled: active,
                            kind: DspKind::ExternalVst3(config),
                        });
                    }
                    if let Some(params) = child(device, "Parameters") {
                        for parameter in params.children().filter(Node::is_element) {
                            let Some(param_id) = parameter
                                .attribute("parameterID")
                                .and_then(|id| id.parse::<i32>().ok())
                                .map(|id| id as u32)
                            else {
                                continue;
                            };
                            self.bind(
                                parameter,
                                scope,
                                AutomationTarget::Vst3Parameter {
                                    instance_id: instance,
                                    param_id,
                                },
                                ValueUnit::Identity,
                            );
                        }
                    }
                }
            }
            match destination {
                Destination::Master => {
                    project.master.dsp_chain = chain;
                    if let Some(channel) = channel {
                        project.master.volume_db = child(channel, "Volume")
                            .and_then(|node| Some(volume(node, number(node, "value")? as f32)))
                            .unwrap_or_default();
                        if child(channel, "Pan")
                            .and_then(|node| Some(pan(node, number(node, "value")? as f32)))
                            .is_some_and(|value| value != 0.0)
                            || child(channel, "Mute")
                                .is_some_and(|mute| enabled(mute, "value", false))
                        {
                            issue(
                                &mut self.issues,
                                label(node),
                                "master_mixer",
                                "Master mute or pan has no matching HumHum control",
                            );
                        }
                    }
                }
                Destination::Track(id, kind) => {
                    let mut track = Track {
                        id,
                        input: None,
                        name: node.attribute("name").unwrap_or("Track").to_owned(),
                        color: node.attribute("color").unwrap_or_default().to_owned(),
                        color_mode: None,
                        kind,
                        source: match (instrument, kind) {
                            (Some(plugin), _) => SoundSource::ExternalVst3(plugin),
                            (None, TrackKind::Audio) => SoundSource::AudioPlayer,
                            _ => SoundSource::None,
                        },
                        profile_id: None,
                        mixer: MixerChannel::default(),
                        sends: Vec::new(),
                        dsp_chain: chain,
                        clips: Vec::new(),
                    };
                    if let Some(channel) = channel {
                        self.channel(channel, parent, &mut track);
                    }
                    project.tracks.push(track);
                }
            }
        }
        Ok(())
    }

    fn bind(
        &mut self,
        element: Xml<'_, '_>,
        track_id: Option<TrackId>,
        target: AutomationTarget,
        unit: ValueUnit,
    ) {
        if let Some(id) = element.attribute("id") {
            self.targets.insert(
                id.to_owned(),
                Binding {
                    track_id,
                    target,
                    unit,
                },
            );
        }
    }

    fn channel(&mut self, channel: Xml<'_, '_>, parent: Option<&str>, track: &mut Track) {
        if let Some(id) = channel.attribute("destination").or(parent) {
            match self.sources.get(id) {
                Some(Destination::Track(bus, TrackKind::Bus)) if *bus != track.id => {
                    track.mixer.output_target = OutputTarget::Bus { bus_id: *bus }
                }
                Some(Destination::Master) => {}
                _ => issue(
                    &mut self.issues,
                    &track.name,
                    "output",
                    format!("Destination {id} replaced by master bus"),
                ),
            }
        }
        track.mixer.solo = enabled(channel, "solo", false);
        track.mixer.mute = child(channel, "Mute").is_some_and(|node| enabled(node, "value", false));
        if let Some(parameter) = child(channel, "Volume") {
            if let Some(value) = number(parameter, "value") {
                track.mixer.volume_db = volume(parameter, value as f32);
            }
            self.bind(
                parameter,
                Some(track.id),
                AutomationTarget::Volume,
                ValueUnit::gain(parameter),
            );
        }
        if let Some(parameter) = child(channel, "Pan") {
            if let Some(value) = number(parameter, "value") {
                track.mixer.pan = pan(parameter, value as f32);
            }
            self.bind(
                parameter,
                Some(track.id),
                AutomationTarget::Pan,
                ValueUnit::pan(parameter),
            );
        }
        if let Some(sends) = child(channel, "Sends") {
            for send in children(sends, "Send") {
                let destination = send
                    .attribute("destination")
                    .and_then(|id| self.sources.get(id));
                let Some(Destination::Track(bus, TrackKind::Bus)) = destination
                    .copied()
                    .filter(|target| *target != Destination::Track(track.id, track.kind))
                else {
                    issue(
                        &mut self.issues,
                        format!("{} / {}", track.name, label(send)),
                        "send",
                        "Send destination is unavailable or is not a bus",
                    );
                    continue;
                };
                if child(send, "Enable").is_some_and(|node| !enabled(node, "value", true)) {
                    issue(
                        &mut self.issues,
                        format!("{} / {}", track.name, label(send)),
                        "send",
                        "Disabled send omitted",
                    );
                    continue;
                }
                if track.sends.iter().any(|route| route.target_bus == bus) {
                    issue(
                        &mut self.issues,
                        format!("{} / {}", track.name, label(send)),
                        "send",
                        "Additional send to the same bus omitted",
                    );
                    continue;
                }
                let Some(parameter) = child(send, "Volume") else {
                    continue;
                };
                if child(send, "Pan")
                    .and_then(|node| Some(pan(node, number(node, "value")? as f32)))
                    .is_some_and(|value| value != 0.0)
                {
                    issue(
                        &mut self.issues,
                        format!("{} / {}", track.name, label(send)),
                        "send_pan",
                        "Send pan omitted",
                    );
                }
                track.sends.push(SendRoute {
                    target_bus: bus,
                    gain_db: number(parameter, "value")
                        .map_or(0.0, |value| volume(parameter, value as f32)),
                    pre_fader: send.attribute("type") == Some("pre"),
                });
                self.bind(
                    parameter,
                    Some(track.id),
                    AutomationTarget::ReverbSend { bus_id: bus },
                    ValueUnit::gain(parameter),
                );
            }
        }
    }

    fn read_plugin(
        &mut self,
        node: Xml<'_, '_>,
        is_instrument: bool,
        name: &str,
    ) -> Result<Option<Vst3PluginConfig>, Status> {
        let Some(class_id) = node
            .attribute("deviceID")
            .filter(|id| valid_class_id(id))
            .map(str::to_ascii_uppercase)
        else {
            issue(
                &mut self.issues,
                name,
                "vst3_class_id",
                "VST3 device omitted because its ClassID was missing or invalid",
            );
            return Ok(None);
        };
        let vendor = node.attribute("deviceVendor").unwrap_or_default();
        let preset = match child(node, "State") {
            Some(state) if enabled(state, "external", false) => {
                issue(
                    &mut self.issues,
                    name,
                    "vst3_state",
                    "External preset reference omitted",
                );
                None
            }
            Some(state) => {
                let path = state.attribute("path").unwrap_or_default();
                match read_entry(&mut self.archive, path, MAX_PRESET_BYTES) {
                    Ok(bytes) if preset_matches(&bytes, &class_id) => {
                        Some(self.blobs.put(bytes).map_err(invalid)?)
                    }
                    Ok(_) => {
                        issue(
                            &mut self.issues,
                            name,
                            "vst3_state",
                            "Preset does not have a matching VST3 ClassID",
                        );
                        None
                    }
                    Err(error) => {
                        issue(&mut self.issues, name, "vst3_state", error.message());
                        None
                    }
                }
            }
            None => None,
        };
        let mut compatible = self.catalog.iter().filter(|entry| {
            entry
                .class_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(&class_id))
                && entry.installation_id.is_some()
                && entry.is_instrument == is_instrument
                && Path::new(&entry.path).exists()
        });
        let found = compatible.next().filter(|_| compatible.next().is_none());
        if found.is_none() {
            issue(
                &mut self.issues,
                name,
                "vst3_installation",
                format!(
                    "ClassID {class_id} retained. Choose a matching installation after scanning VST3 plug-ins"
                ),
            );
        }
        let mut config = Vst3PluginConfig {
            instance_id: PluginInstanceId::new(),
            plugin_id: found.map_or_else(|| class_id.clone(), |entry| entry.plugin_id.clone()),
            installation_id: found.and_then(|entry|entry.installation_id.clone()).unwrap_or_default(),
            plugin_path: found.map_or_else(String::new, |entry| entry.path.clone()),
            class_id: Some(
                found
                    .and_then(|entry| entry.class_id.clone())
                    .unwrap_or(class_id),
            ),
            plugin_name: name.to_owned(),
            vendor: vendor.to_owned(),
            is_instrument,
            reported_latency_samples: 0,
            state_blob: preset,
            instrument_selection: None,
        };
        if found.is_some() {
            match crate::vst3_manager::validate_interchange_plugin(&config, &self.blobs, &self.media_directory) {
                Ok(latency_samples) => config.reported_latency_samples = latency_samples,
                Err(error) => {
                    config.plugin_path.clear();
                    config.installation_id.clear();
                    issue(
                        &mut self.issues,
                        name,
                        "vst3_restore",
                        format!("Device retained for reconnection: {error}"),
                    );
                }
            }
        }
        config.plugin_path.clear();
        Ok(Some(config))
    }

    fn read_lanes(
        &mut self,
        node: Xml<'_, '_>,
        inherited_track: Option<Destination>,
        inherited_unit: TimeUnit,
        tempo: &CompiledTempoMap,
        project: &mut ProjectState,
        depth: usize,
    ) -> Result<(), Status> {
        if depth >= MAX_TREE_DEPTH {
            return Err(invalid("DAWproject lane hierarchy is too deep"));
        }
        let track = match node.attribute("track") {
            Some(id) => self.sources.get(id).copied(),
            None => inherited_track,
        };
        let unit = TimeUnit::read(node, "timeUnit", inherited_unit);
        for lane in node.children().filter(Node::is_element) {
            match lane.tag_name().name() {
                "Lanes" => self.read_lanes(lane, track, unit, tempo, project, depth + 1)?,
                "Points" => self.read_automation(lane, unit, tempo, project),
                "Clips" => {
                    let destination = lane
                        .attribute("track")
                        .and_then(|id| self.sources.get(id).copied())
                        .or(track);
                    let Some(Destination::Track(track_id, kind)) = destination else {
                        for clip in children(lane, "Clip") {
                            issue(
                                &mut self.issues,
                                label(clip),
                                "clip_track",
                                "Clip has no corresponding arrangement track",
                            );
                        }
                        continue;
                    };
                    let Some(track) = project.tracks.iter_mut().find(|track| track.id == track_id)
                    else {
                        continue;
                    };
                    let unit = TimeUnit::read(lane, "timeUnit", unit);
                    for clip in children(lane, "Clip") {
                        if kind == TrackKind::Bus {
                            issue(
                                &mut self.issues,
                                label(clip),
                                "clip_track",
                                "Bus tracks have no clip playback source",
                            );
                            continue;
                        }
                        let Some(time) = number(clip, "time") else {
                            issue(
                                &mut self.issues,
                                label(clip),
                                "clip_timing",
                                "Clip is missing a finite start time",
                            );
                            continue;
                        };
                        let Some(duration) = number(clip, "duration").filter(|value| *value > 0.0)
                        else {
                            issue(
                                &mut self.issues,
                                label(clip),
                                "clip_timing",
                                "Clip has no positive finite duration",
                            );
                            continue;
                        };
                        let start = unit.beat(time.max(0.0), tempo);
                        let end = unit.beat(time + duration, tempo);
                        if time < 0.0 {
                            issue(
                                &mut self.issues,
                                label(clip),
                                "clip_timing",
                                "Part before project start omitted",
                            );
                        }
                        if end > start {
                            let bounds = ClipBounds {
                                start,
                                end,
                                leading: time.min(0.0).abs(),
                                trailing: 0.0,
                                inherited_unit: unit,
                                muted: false,
                                fade_in: 0.0,
                                fade_out: 0.0,
                            };
                            self.read_clip(clip, bounds, tempo, &mut track.clips, 0)?;
                        }
                    }
                }
                _ => issue(
                    &mut self.issues,
                    label(lane),
                    "arrangement_lane",
                    format!("{} lane omitted", lane.tag_name().name()),
                ),
            }
        }
        Ok(())
    }

    fn read_automation(
        &mut self,
        node: Xml<'_, '_>,
        inherited_unit: TimeUnit,
        tempo: &CompiledTempoMap,
        project: &mut ProjectState,
    ) {
        let unit = TimeUnit::read(node, "timeUnit", inherited_unit);
        let target_id = child(node, "Target").and_then(|target| target.attribute("parameter"));
        let Some(binding) = target_id
            .and_then(|target| self.targets.get(target))
            .copied()
        else {
            if node.children().filter(Node::is_element).count() > 1 {
                issue(
                    &mut self.issues,
                    target_id.unwrap_or(label(node)),
                    "automation_target",
                    "Automation target has no matching HumHum parameter",
                );
            }
            return;
        };
        let is_vst3 = matches!(binding.target, AutomationTarget::Vst3Parameter { .. });
        let automation_unit = if is_vst3 {
            binding.unit
        } else {
            match binding.target {
                AutomationTarget::Pan if node.attribute("unit").is_some() => ValueUnit::pan(node),
                AutomationTarget::Volume | AutomationTarget::ReverbSend { .. }
                    if node.attribute("unit").is_some() =>
                {
                    ValueUnit::gain(node)
                }
                _ => binding.unit,
            }
        };
        let bounds = match binding.target {
            AutomationTarget::Pan => -1.0..=1.0,
            AutomationTarget::Vst3Parameter { .. } => 0.0..=1.0,
            _ => -90.0..=12.0,
        };
        let mut points = Vec::new();
        for point in node
            .children()
            .filter(Node::is_element)
            .filter(|node| !node.has_tag_name("Target"))
        {
            let Some(time) = number(point, "time").filter(|time| *time >= 0.0) else {
                issue(
                    &mut self.issues,
                    target_id.unwrap_or(label(node)),
                    "automation_time",
                    "Point without a nonnegative finite time omitted",
                );
                continue;
            };
            let (value, mut interpolation) = match point.tag_name().name() {
                "RealPoint" => (number(point, "value"), AutomationInterpolation::Linear),
                "BoolPoint" if is_vst3 => (
                    Some(f64::from(enabled(point, "value", false))),
                    AutomationInterpolation::Hold,
                ),
                _ => (None, AutomationInterpolation::Hold),
            };
            let Some(value) = value else {
                issue(
                    &mut self.issues,
                    target_id.unwrap_or(label(node)),
                    "automation_point",
                    format!("Unsupported {} at {time}", point.tag_name().name()),
                );
                continue;
            };
            if point.attribute("interpolation") == Some("hold") {
                interpolation = AutomationInterpolation::Hold;
            }
            let value = automation_unit.apply(value as f32);
            if !bounds.contains(&value) {
                issue(
                    &mut self.issues,
                    target_id.unwrap_or(label(node)),
                    "automation_range",
                    format!("Value {value} at {time} clamped to HumHum parameter range"),
                );
            }
            points.push(AutomationPoint {
                beat: unit.beat(time, tempo),
                value: value.clamp(*bounds.start(), *bounds.end()),
                interpolation,
            });
        }
        if points.is_empty() {
            return;
        }
        let identifier = target_id.unwrap_or(label(node));
        if !self.lanes.insert((binding.track_id, binding.target)) {
            issue(
                &mut self.issues,
                identifier,
                "automation_lane",
                "Additional lane for the same parameter omitted",
            );
            return;
        }
        points.sort_by(|left, right| left.beat.total_cmp(&right.beat));
        points.dedup_by(|next, prior| {
            if next.beat != prior.beat {
                return false;
            }
            *prior = *next;
            true
        });
        if points.len() > 8192 {
            issue(
                &mut self.issues,
                identifier,
                "automation_lane",
                format!(
                    "{} points after HumHum's 8192-point limit omitted",
                    points.len() - 8192
                ),
            );
            points.truncate(8192);
        }
        project.automation.push(AutomationLane {
            track_id: binding.track_id,
            target: binding.target,
            points,
        });
    }

    fn read_clip(
        &mut self,
        node: Xml<'_, '_>,
        bounds: ClipBounds,
        tempo: &CompiledTempoMap,
        clips: &mut Vec<Clip>,
        depth: usize,
    ) -> Result<(), Status> {
        if depth >= MAX_TREE_DEPTH {
            return Err(invalid("DAWproject clip hierarchy is too deep"));
        }
        if node.attribute("reference").is_some() {
            issue(
                &mut self.issues,
                label(node),
                "clip_reference",
                "Linked clip reference omitted",
            );
        }
        let name = node
            .ancestors()
            .filter(|ancestor| ancestor.has_tag_name("Clip"))
            .find_map(|ancestor| ancestor.attribute("name"))
            .unwrap_or("Clip");
        let mut bounds = bounds;
        bounds.muted |= !enabled(node, "enable", true);
        let content_unit = TimeUnit::read(node, "contentTimeUnit", bounds.inherited_unit);
        let content_duration =
            content_unit.at_beat(bounds.end, tempo) - content_unit.at_beat(bounds.start, tempo);
        let leading = match (bounds.inherited_unit, content_unit) {
            (from, to) if from == to => bounds.leading,
            (TimeUnit::Beats, _) => {
                bounds.leading * 60.0 / tempo.bpm_at_sample(tempo.beat_to_sample(bounds.start))
            }
            _ => bounds.leading * tempo.bpm_at_sample(tempo.beat_to_sample(bounds.start)) / 60.0,
        };
        let content_start = number(node, "playStart").unwrap_or(0.0) + leading;
        let content_end = number(node, "playStop")
            .map_or(content_start + content_duration, |stop| {
                (content_start + content_duration).min(stop)
            });
        let fade_unit = TimeUnit::read(node, "fadeTimeUnit", bounds.inherited_unit);
        if let Some(fade) = number(node, "fadeInTime") {
            bounds.fade_in = bounds
                .fade_in
                .max(fade_seconds(fade_unit, bounds.start, fade, tempo));
        }
        if let Some(fade) = number(node, "fadeOutTime") {
            bounds.fade_out = bounds
                .fade_out
                .max(fade_seconds(fade_unit, bounds.end, -fade, tempo));
        }
        let windows = clip_windows(node, content_start, content_end, &mut self.issues);
        let Some(content) = node.children().find(Node::is_element) else {
            return Ok(());
        };
        match content.tag_name().name() {
            "Notes" => {
                let notes_unit = TimeUnit::read(content, "timeUnit", content_unit);
                let mut notes = Vec::new();
                for note in children(content, "Note") {
                    let channel = note.attribute("channel").unwrap_or("0").parse::<u8>().ok().filter(|ch| *ch < 16);
                    if note.children().any(|child| child.is_element()) || channel.is_none() {
                        issue(
                            &mut self.issues,
                            format!("{name} / note at {}", note.attribute("time").unwrap_or("?")),
                            "note_expression",
                            "Per-note expression or invalid MIDI channel omitted",
                        );
                    }
                    let numbers = number(note, "time").zip(number(note, "duration")).zip(
                        note.attribute("key")
                            .and_then(|key| key.parse::<u8>().ok())
                            .filter(|key| *key <= 127),
                    );
                    let Some(((start, duration), pitch)) = numbers else {
                        issue(
                            &mut self.issues,
                            name,
                            "note",
                            "Note with invalid position, duration or key omitted",
                        );
                        continue;
                    };
                    let origin = notes_unit.at_beat(bounds.start, tempo);
                    let to_content = |value: f64| {
                        if notes_unit == content_unit {
                            value
                        } else {
                            content_unit.at_beat(notes_unit.beat(origin + value, tempo), tempo)
                                - content_unit.at_beat(bounds.start, tempo)
                        }
                    };
                    let first = to_content(start);
                    let last = to_content(start + duration);
                    for window in &windows {
                        let Some((play_first, play_last)) = window.intersection(first, last) else {
                            continue;
                        };
                        let start_beat = content_unit.beat(
                            content_unit.at_beat(bounds.start, tempo) + play_first,
                            tempo,
                        ) - bounds.start;
                        let end_beat = content_unit
                            .beat(content_unit.at_beat(bounds.start, tempo) + play_last, tempo)
                            - bounds.start;
                        notes.push(SemanticNote {
                            channel: channel.unwrap_or(0) + 1,
                            id: NoteId::new(),
                            pitch,
                            start_beat: start_beat.max(0.0),
                            duration_beats: end_beat - start_beat,
                            velocity: number(note, "vel").unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                            articulation: humhum_schema::Articulation::Normal,
                            humanize_offset_ms: 0.0,
                            performance: None,
                        });
                        if notes.len() >= 1_000_000 {
                            return Err(invalid(format!("too many repeated notes in {name}")));
                        }
                    }
                }
                clips.push(Clip {
                    id: ClipId::new(),
                    name: name.into(),
                    start_beat: bounds.start,
                    duration_beats: bounds.end - bounds.start,
                    muted: bounds.muted,
                    content: ClipContent::Symbolic(SymbolicClip {
                        drummer: None,
                        midi_events: Vec::new(),
                        vocal: None,
                        notes,
                        expression_lanes: Vec::new(),
                    }),
                });
            }
            "Audio" | "Warps" => {
                let audio = if content.has_tag_name("Audio") {
                    Some(content)
                } else {
                    child(content, "Audio")
                };
                let Some(audio) = audio else {
                    issue(
                        &mut self.issues,
                        name,
                        "warp",
                        "Warped timeline has no directly referenced audio",
                    );
                    return Ok(());
                };
                let file = child(audio, "File")
                    .ok_or_else(|| invalid(format!("{name}: audio has no file reference")))?;
                let Some(path) = self.copy_media(file, name)? else {
                    return Ok(());
                };
                let warp_points: Vec<_> = if content.has_tag_name("Warps") {
                    children(content, "Warp")
                        .filter_map(|warp| number(warp, "time").zip(number(warp, "contentTime")))
                        .collect()
                } else {
                    Vec::new()
                };
                let origin = content_unit.at_beat(bounds.start, tempo);
                for window in &windows {
                    let start = content_unit.beat(origin + window.offset, tempo);
                    let end = content_unit
                        .beat(origin + window.offset + window.end - window.start, tempo);
                    if start >= end {
                        continue;
                    }
                    let played_seconds = tempo.beat_to_seconds(end) - tempo.beat_to_seconds(start);
                    let to_seconds = |time: f64| {
                        warp_content_time(time, &warp_points).unwrap_or_else(
                            || match content_unit {
                                TimeUnit::Seconds => time,
                                TimeUnit::Beats => {
                                    tempo.beat_to_seconds(start + time)
                                        - tempo.beat_to_seconds(start)
                                }
                            },
                        )
                    };
                    let trim = to_seconds(window.start).max(0.0);
                    let source_window = if warp_points.is_empty() && (bounds.leading > 0.0 || bounds.trailing > 0.0) {
                        let fade_leading = fade_seconds(bounds.inherited_unit, bounds.start, -bounds.leading, tempo);
                        let leading_sec = fade_leading.min(trim);
                        let trailing_sec = fade_seconds(bounds.inherited_unit, bounds.end, bounds.trailing, tempo);
                        Some(humhum_schema::project::AudioSourceWindow {
                            original_trim_sec: trim - leading_sec,
                            leading_sec,
                            trailing_sec,
                            fade_in_elapsed_sec: (fade_leading != leading_sec).then_some(fade_leading),
                        })
                    } else { None };
                    if !warp_points.is_empty()
                        && (to_seconds(window.end) - trim - played_seconds).abs() > 0.0001
                    {
                        issue(
                            &mut self.issues,
                            name,
                            "time_stretch",
                            "Warped event placement and source offset retained. Audio plays at original speed",
                        );
                    }
                    clips.push(Clip {
                        id: ClipId::new(),
                        name: name.into(),
                        start_beat: start,
                        duration_beats: end - start,
                        muted: bounds.muted,
                        content: ClipContent::Audio(AudioClip {
                            generation: None,
                            warp: None,
                            file_path: path.clone(),
                            trim_start_sec: trim,
                            source_window,
                            gain_db: 0.0,
                            fade_in_ms: if window.offset == 0.0 {
                                (bounds.fade_in * 1000.0) as f32
                            } else {
                                0.0
                            },
                            fade_out_ms: if (window.offset + window.end
                                - window.start
                                - content_duration)
                                .abs()
                                < 1e-8
                            {
                                (bounds.fade_out * 1000.0) as f32
                            } else {
                                0.0
                            },
                        }),
                    });
                }
            }
            "Clips" => {
                let unit = TimeUnit::read(content, "timeUnit", content_unit);
                let origin = content_unit.at_beat(bounds.start, tempo);
                for nested in children(content, "Clip") {
                    let Some((time, duration)) =
                        number(nested, "time").zip(number(nested, "duration"))
                    else {
                        issue(
                            &mut self.issues,
                            label(nested),
                            "clip_timing",
                            "Nested clip without explicit start and duration omitted",
                        );
                        continue;
                    };
                    let to_content = |value| {
                        if unit == content_unit {
                            value
                        } else {
                            content_unit.at_beat(
                                unit.beat(unit.at_beat(bounds.start, tempo) + value, tempo),
                                tempo,
                            ) - origin
                        }
                    };
                    let nested_start = to_content(time);
                    let nested_end = to_content(time + duration);
                    for window in &windows {
                        let Some((offset, end_offset)) =
                            window.intersection(nested_start, nested_end)
                        else {
                            continue;
                        };
                        let start = content_unit.beat(origin + offset, tempo);
                        let end = content_unit.beat(origin + end_offset, tempo);
                        let leading = window.start.max(nested_start) - nested_start;
                        let trailing = nested_end - window.end.min(nested_end);
                        let trailing = if content_unit == unit {
                            trailing
                        } else {
                            unit.at_beat(content_unit.beat(origin + end_offset + trailing, tempo), tempo)
                                - unit.at_beat(end, tempo)
                        };
                        let leading = if content_unit == unit {
                            leading
                        } else {
                            unit.at_beat(content_unit.beat(origin + leading, tempo), tempo)
                                - unit.at_beat(bounds.start, tempo)
                        };
                        let sub = ClipBounds {
                            start,
                            end,
                            leading,
                            trailing,
                            inherited_unit: unit,
                            muted: bounds.muted,
                            fade_in: if offset == 0.0 { bounds.fade_in } else { 0.0 },
                            fade_out: if (end_offset - content_duration).abs() < 1e-8 {
                                bounds.fade_out
                            } else {
                                0.0
                            },
                        };
                        self.read_clip(nested, sub, tempo, clips, depth + 1)?;
                    }
                }
            }
            "Lanes" => {
                if let Some(audio_expression) = child(content, "Points") {
                    issue(
                        &mut self.issues,
                        label(audio_expression),
                        "clip_expression",
                        "Clip-level automation omitted",
                    );
                }
                issue(
                    &mut self.issues,
                    name,
                    "clip_content",
                    "Multi-lane clip omitted",
                );
            }
            other => issue(
                &mut self.issues,
                name,
                "clip_content",
                format!("Clip content type {other} omitted"),
            ),
        }
        if clips.len() > 100_000 {
            return Err(invalid(
                "too many arrangement clips after expanding nested events",
            ));
        }
        Ok(())
    }

    fn copy_media(&mut self, reference: Xml<'_, '_>, name: &str) -> Result<Option<String>, Status> {
        let source = reference
            .attribute("path")
            .filter(|path| !path.is_empty())
            .ok_or_else(|| invalid(format!("{name}: audio file reference has no path")))?;
        if enabled(reference, "external", false) {
            issue(
                &mut self.issues,
                name,
                "external_media",
                format!("External link {source} must be embedded to import"),
            );
            return Ok(None);
        }
        if let Some(existing) = self.media.get(source) {
            return Ok(Some(existing.clone()));
        }
        let extension = Path::new(source)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(extension.as_str(), "wav" | "flac") {
            issue(
                &mut self.issues,
                name,
                "media_format",
                format!("Embedded audio {source} is not a supported WAV or FLAC file"),
            );
            return Ok(None);
        }
        let path = self
            .extract_media(source, &extension)
            .map_err(|error| invalid(format!("{name}: {source}: {error}")))?;
        self.media.insert(source.to_owned(), path.clone());
        Ok(Some(path))
    }

    fn extract_media(
        &mut self,
        source: &str,
        extension: &str,
    ) -> Result<String, Box<dyn std::error::Error>> {
        // Archive names are lookup keys only. The extracted file always has a generated local name.
        let mut entry = self.archive.by_name(source)?;
        let remaining = MAX_MEDIA_BYTES - self.media_bytes;
        if !entry.is_file() || entry.size() > remaining {
            return Err("embedded audio exceeds the remaining import size limit".into());
        }
        let path = self
            .media_directory
            .join(format!("{}.{extension}", uuid::Uuid::new_v4()));
        let mut output = File::create_new(&path)?;
        let result = io::copy(&mut (&mut entry).take(remaining + 1), &mut output);
        drop(output);
        match result {
            Ok(bytes) if bytes <= remaining => self.media_bytes += bytes,
            other => {
                let _ = std::fs::remove_file(path);
                return Err(other
                    .err()
                    .map_or_else(|| "embedded audio exceeds import limit".into(), Into::into));
            }
        }
        Ok(path.to_string_lossy().into_owned())
    }
}

#[derive(Clone, Copy)]
struct ClipBounds {
    start: f64,
    end: f64,
    leading: f64,
    trailing: f64,
    inherited_unit: TimeUnit,
    muted: bool,
    fade_in: f64,
    fade_out: f64,
}

fn fade_seconds(unit: TimeUnit, anchor: f64, length: f64, tempo: &CompiledTempoMap) -> f64 {
    match unit {
        TimeUnit::Seconds => length.abs(),
        TimeUnit::Beats => {
            (tempo.beat_to_seconds(anchor + length) - tempo.beat_to_seconds(anchor)).abs()
        }
    }
}

#[derive(Clone, Copy)]
struct PlayWindow {
    start: f64,
    end: f64,
    offset: f64,
}

impl PlayWindow {
    fn intersection(self, first: f64, last: f64) -> Option<(f64, f64)> {
        let first = self.start.max(first);
        let last = self.end.min(last);
        (last > first).then_some((
            self.offset + first - self.start,
            self.offset + last - self.start,
        ))
    }
}

fn clip_windows(
    node: Xml<'_, '_>,
    start: f64,
    end: f64,
    issues: &mut Vec<DawProjectIssue>,
) -> Vec<PlayWindow> {
    if start >= end {
        return Vec::new();
    }
    let Some((loop_start, loop_end)) = number(node, "loopStart")
        .zip(number(node, "loopEnd"))
        .filter(|(start, end)| end > start)
    else {
        return vec![PlayWindow {
            start,
            end,
            offset: 0.0,
        }];
    };
    let span = loop_end - loop_start;
    let mut cursor = if start >= loop_end {
        loop_start + (start - loop_start).rem_euclid(span)
    } else {
        start
    };
    let mut remaining = end - start;
    let mut offset = 0.0;
    let mut windows = Vec::new();
    while remaining > 1e-9 && windows.len() < 4096 {
        let count = remaining.min(loop_end - cursor);
        windows.push(PlayWindow {
            start: cursor,
            end: cursor + count,
            offset,
        });
        remaining -= count;
        offset += count;
        cursor = loop_start;
    }
    if remaining > 1e-9 {
        issue(
            issues,
            label(node),
            "clip_loop",
            "Clip repetitions beyond 4096 iterations omitted",
        );
    }
    windows
}

fn warp_content_time(time: f64, points: &[(f64, f64)]) -> Option<f64> {
    let &(first_beat, first_value) = points.first()?;
    let index = points.partition_point(|(pos, _)| *pos <= time);
    if points.len() == 1 {
        return Some(first_value + time - first_beat);
    }
    let index = index.saturating_sub(1).min(points.len() - 2);
    let (a, av) = points[index];
    let (b, bv) = points[index + 1];
    if a >= b {
        return Some(av);
    }
    Some(av + (time - a) * (bv - av) / (b - a))
}

fn preset_matches(bytes: &[u8], class_id: &str) -> bool {
    bytes.starts_with(b"VST3")
        && bytes.len() >= 48
        && std::str::from_utf8(&bytes[8..40]).is_ok_and(|id| id.eq_ignore_ascii_case(class_id))
}
