use humhum_schema::{TimeSignaturePoint, media::BarInsertion};

/// Coordinates of an insertion refer to the original score, independent of input order.
/// Starts at the cut follow the music. An end exactly on the cut stays with the left phrase.
#[derive(Clone, Debug, PartialEq)]
pub struct InsertionMap(Vec<(f64, f64)>);

impl InsertionMap {
    pub fn new(meters: &[TimeSignaturePoint], inserts: &[BarInsertion]) -> Result<Self, String> {
        if inserts.is_empty() {
            return Err("Specify at least one insertion".into());
        }
        if meters.first().is_none_or(|m| m.beat != 0.)
            || meters
                .iter()
                .any(|m| !m.beat.is_finite() || m.numerator == 0 || m.denominator == 0)
            || meters.windows(2).any(|w| w[0].beat >= w[1].beat)
        {
            return Err("Invalid meter map".into());
        }
        let mut cuts = inserts
            .iter()
            .map(|i| position(meters, *i))
            .collect::<Result<Vec<_>, _>>()?;
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        if cuts.windows(2).any(|w| w[0].0 == w[1].0) {
            return Err("Combine insertions at the same bar".into());
        }
        Ok(Self(cuts))
    }

    pub fn cuts(&self) -> &[(f64, f64)] {
        &self.0
    }

    pub fn onset(&self, beat: f64) -> f64 {
        beat + self
            .0
            .iter()
            .take_while(|(at, _)| *at <= beat)
            .map(|(_, n)| n)
            .sum::<f64>()
    }

    pub fn end(&self, beat: f64) -> f64 {
        beat + self
            .0
            .iter()
            .take_while(|(at, _)| *at < beat)
            .map(|(_, n)| n)
            .sum::<f64>()
    }

    /// Inserted material has no source coordinate.
    pub fn original(&self, beat: f64) -> Option<f64> {
        let mut source = beat;
        for &(at, n) in &self.0 {
            if source < at {
                break;
            }
            if source < at + n {
                return None;
            }
            source -= n;
        }
        Some(source)
    }
}

fn position(meters: &[TimeSignaturePoint], insert: BarInsertion) -> Result<(f64, f64), String> {
    if insert.count == 0 || insert.at == 0 {
        return Err(String::from("bar and count must be positive"));
    }
    let mut left = f64::from(insert.at - 1);
    for (i, meter) in meters.iter().enumerate() {
        let length = 4.0 * f64::from(meter.numerator) / f64::from(meter.denominator);
        let next = meters.get(i + 1).map_or(f64::INFINITY, |m| m.beat);
        let span = ((next - meter.beat) / length).ceil();
        if left <= span {
            // A meter change at the cut belongs to the following music.
            let beat = (meter.beat + left * length).min(next);
            if left == span && beat != meter.beat + left * length {
                return Err(String::from("Cannot insert at a truncated meter boundary"));
            }
            return Ok((beat, length * f64::from(insert.count)));
        }
        left -= span;
    }
    Err(String::from("Cannot resolve bar in meter map"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn original_coordinates_are_invertible_outside_new_material() {
        let meters = [
            TimeSignaturePoint {
                beat: 0.,
                numerator: 4,
                denominator: 4,
            },
            TimeSignaturePoint {
                beat: 8.,
                numerator: 3,
                denominator: 4,
            },
        ];
        let map = InsertionMap::new(
            &meters,
            &[
                BarInsertion { at: 4, count: 1 },
                BarInsertion { at: 3, count: 2 },
            ],
        )
        .unwrap();
        assert_eq!(map.cuts(), &[(8., 8.), (11., 3.)]);
        assert_eq!(map.end(8.), 8.);
        assert_eq!(map.onset(8.), 16.);
        assert_eq!(map.original(9.), None);
        assert_eq!(map.original(19.), None);
        for beat in [0., 7.75, 8., 10., 11., 11.5, 32.] {
            assert_eq!(map.original(map.onset(beat)), Some(beat));
        }
    }
}
