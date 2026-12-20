//! Read sorted, sample-stamped MIDI events on stdin. Write interleaved stereo f32le.
use humhum_dsp::{PolySynth, StereoReverb};
use humhum_schema::{NativeSynthConfig, NativeSynthPreset};
use std::io::{self, BufRead, Write};
fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let rate: f32 = args.next().unwrap().parse().unwrap();
    let preset = match args.next().unwrap().as_str() {
        "studio" => NativeSynthPreset::AcousticPiano,
        "felt" => NativeSynthPreset::FeltPiano,
        "bass" => NativeSynthPreset::UprightBass,
        "kit" => NativeSynthPreset::DrumKit,
        "jazz_kit" => NativeSynthPreset::SoftJazzKit,
        "guitar" => NativeSynthPreset::AcousticGuitar,
        "upright" => NativeSynthPreset::UprightBass,
        "electric_bass" => NativeSynthPreset::PluckBass,
        "electric_guitar" => NativeSynthPreset::BluesGuitar,
        "ep" => NativeSynthPreset::ElectricPiano,
        "organ" => NativeSynthPreset::HammondOrgan,
        "brass" => NativeSynthPreset::JazzBrass,
        "cello" => NativeSynthPreset::SoloCello,
        "flute" => NativeSynthPreset::ConcertFlute,
        "violin" => NativeSynthPreset::SoloViolin,
        "strings" => NativeSynthPreset::OrchestralStrings,
        "pad" => NativeSynthPreset::WarmPad,
        _ => panic!("unknown preset"),
    };
    let mut synth = PolySynth::new(rate);
    synth.update_config(&NativeSynthConfig::from_preset(preset));
    let mut room = (args.next().as_deref() == Some("room")).then(|| StereoReverb::new(rate));
    let mut history = Vec::<humhum_schema::NoteId>::new();
    let mut cursor = 0;
    let mut out = io::BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        let line = line?;
        let mut fields = line.split_whitespace();
        let frame: usize = fields.next().unwrap().parse().unwrap();
        assert!(frame >= cursor);
        while cursor < frame {
            let n = (frame - cursor).min(256);
            let mut l = [0.; 256];
            let mut r = l;
            synth.render(&mut l[..n], &mut r[..n]);
            if let Some(reverb) = &mut room {
                reverb.process_in_place(&mut l[..n], &mut r[..n]);
            }
            for (a, b) in l.iter().zip(r).take(n) {
                out.write_all(&a.to_le_bytes())?;
                out.write_all(&b.to_le_bytes())?;
            }
            cursor += n;
        }
        let kind = fields.next().unwrap();
        if kind == "end" {
            break;
        }
        let key: u8 = fields.next().unwrap().parse().unwrap();
        let v: f32 = fields.next().unwrap().parse().unwrap();
        match kind {
            "on" => {
                if let Some(name) = fields.next() {
                    use humhum_schema::Articulation::*;
                    let articulation = match name {
                        "normal" => Normal,
                        "legato" => Legato,
                        "pizzicato" => Pizzicato,
                        "spiccato" => Spiccato,
                        "hammer" => HammerOn,
                        "pull" => PullOff,
                        "slide" => Slide,
                        "mute" => PalmMute,
                        "tap" => LeftHandTap,
                        "harmonic" => NaturalHarmonic,
                        "slap" => StringSlap,
                        "body" => BodyHit,
                        "accent" => Accent,
                        "staccato" => Staccato,
                        other => panic!("unknown technique {other}"),
                    };
                    let string = fields
                        .next()
                        .and_then(|s| s.parse().ok())
                        .filter(|&n| n > 0);
                    let fret = fields.next().and_then(|s| s.parse().ok());
                    let link = fields.next().and_then(|s| s.parse::<usize>().ok());
                    let id = humhum_schema::NoteId::new();
                    synth.set_performance(humhum_dsp::synth::Performance {
                        id: Some(id),
                        articulation,
                        string,
                        fret,
                        transition_from: link.map(|i| history[i]),
                    });
                    history.push(id);
                }
                synth.note_on(key, v);
            }
            "off" => synth.note_off(key),
            "bend" => synth.pitch_bend(1, v as u16),
            "pressure" => synth.pressure(1, None, v as u8),
            "cc" => synth.control_change_on(1, key, v as u8),
            _ => panic!("unknown event"),
        }
    }
    out.flush()
}
