use humhum_schema::{ProjectState, SemanticNote};

#[derive(Default, Debug, PartialEq)]
pub struct Impact {
    pub tracks: usize,
    pub played: humhum_music::diff::PerformanceDiff,
    pub added: usize,
    pub removed: usize,
    pub pitch: usize,
    pub velocity: usize,
    pub timing: usize,
    pub expression: usize,
    pub lyric_clips: usize,
    pub controllers: usize,
    pub sources: usize,
    pub automation: bool,
    pub routing: bool,
    pub shared: bool,
    pub lost_bindings: usize,
    pub details: Vec<String>,
    pub shared_buses: std::collections::BTreeSet<String>,
}

impl Impact {
    pub(super) fn lost_lyric(&mut self, clip: &str, text: &str, count: usize) {
        if count > 0 && self.details.len() < 6 {
            self.details
                .push(format!("{clip}「{text}」移除或改绑 {count} 音"));
        }
    }

    pub(super) fn removed_note(
        &mut self,
        clip: &str,
        start: f64,
        n: &SemanticNote,
        lost_expression: bool,
    ) {
        self.expression += usize::from(lost_expression);
        if self.details.len() < 6 {
            self.details.push(format!(
                "{clip} 移除 {:.3} 拍 MIDI {}（{}）",
                start + n.start_beat,
                n.pitch,
                n.id
            ));
        }
    }

    pub fn description(&self) -> String {
        let mut fields = vec![format!(
            "影响 {} 轨 · 音高 {} · 力度 {} · 节奏 {} · 新增 {} · 移除 {}",
            self.tracks, self.pitch, self.velocity, self.timing, self.added, self.removed
        )];
        for (label, count) in [
            ("奏法/通道变化或丢失", self.expression),
            ("歌词/音素变化片段", self.lyric_clips),
            ("控制器/表情变化片段", self.controllers),
            ("音源变化", self.sources),
            ("丢失的歌词绑定", self.lost_bindings),
        ] {
            if count > 0 {
                fields.push(format!("{label} {count}"))
            }
        }
        let p = &self.played;
        if *p != Default::default() {
            fields.push(format!(
                "约束展开后 · 音高 {} · 起音 {} · 时值 {} · 力度 {} · 奏法与通道 {} · 新增 {} · 移除 {}",
                p.pitches, p.onsets, p.durations, p.velocities, p.expression, p.added, p.removed
            ));
        }
        if self.routing {
            fields.push("路由变化".into())
        }
        if self.automation {
            fields.push("自动化变化".into())
        }
        if self.shared {
            fields.push("共享处理或尾音可能影响选区外，请带伴奏复听".into())
        }
        if !self.shared_buses.is_empty() {
            fields.push(format!(
                "涉及总线 {}",
                self.shared_buses
                    .iter()
                    .take(6)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        fields.extend(self.details.iter().cloned());
        fields.join(" · ")
    }
}

pub fn impact(before: &ProjectState, after: &ProjectState) -> Impact {
    let mut changes = Impact::default();
    let summary = super::approval::analyze(before, after, Some(&mut changes));
    changes.tracks = summary.track_count;
    changes.added = summary.notes.added;
    changes.removed = summary.notes.removed;
    changes.pitch = summary.notes.pitch;
    changes.velocity = summary.notes.velocity;
    changes.timing = summary.notes.timing;
    changes.expression += summary.notes.expression;
    changes.lyric_clips = summary.lyric_clips;
    changes.controllers = summary.controllers;
    changes.sources = summary.sources + summary.added_tracks + summary.removed_tracks;
    changes.automation = summary.automation;
    changes.routing = summary.routing;
    changes.shared = summary.shared;
    changes.lost_bindings = summary.lost_bindings;
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use humhum_schema::ClipContent;
    #[test]
    fn indirect_pitches_are_reported_separately_from_stored_pitches() {
        let before = crate::create_demo_project();
        let mut after = before.clone();
        after.global.chord_track[0].root_pitch_class = 2;
        let changes = impact(&before, &after);
        assert_eq!(changes.pitch, 0);
        assert!(changes.played.pitches > 0);
        assert!(changes.description().contains("约束展开后"));
    }

    #[test]
    fn measures_actual_lost_and_modified_notes() {
        let original = crate::create_demo_project();
        let mut after = original.clone();
        let ClipContent::Symbolic(s) = &mut after.tracks[0].clips[0].content else {
            panic!()
        };
        s.notes.remove(0);
        s.notes[0].pitch += 1;
        s.notes[0].velocity = 0.42;
        s.notes[0].start_beat += 0.02;
        s.notes.reverse();
        let diff = impact(&original, &after);
        assert_eq!(
            (
                diff.tracks,
                diff.added,
                diff.removed,
                diff.pitch,
                diff.velocity,
                diff.timing
            ),
            (1, 0, 1, 1, 1, 1)
        );
    }
}
