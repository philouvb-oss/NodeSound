//! Where decoded sound goes, from the times that the file gives.
//!
//! Sound may be missing in a file: a recorder that was muted, packets lost on
//! the way. What follows has to stay at its time.

/// How far sound may be from its time, in seconds. Files round their times, and
/// recorders do not keep them exactly.
const TOLERANCE: f64 = 0.1;
/// The same in pieces, as some decoders give the first ones late, and the most
/// that this can be.
const PIECES: f64 = 2.5;
const MOST: f64 = 0.25;
/// The longest silence that is believed.
const LONGEST: f64 = 3_600.0;
/// More sound than this given twice is another one, whose times start again.
const TWICE: f64 = 1.0;

/// What to do with a piece of sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    /// It goes after what is there.
    Append,
    /// Its time may be wrong: the next one will tell. It is to be kept aside.
    Hold,
    /// The one kept aside goes in first, this many seconds later than the end of
    /// what is there, or earlier if negative. Then ask again about this one.
    Release(f64),
}

pub struct Timeline {
    /// The time in the file of the start of the sound.
    origin: Option<f64>,
    /// When the file says that the sound starts.
    start: Option<f64>,
    /// How long the file says it is.
    length: f64,
    held: Option<Held>,
}

struct Held {
    late: f64,
    end: f64,
    seconds: f64,
}

impl Timeline {
    pub fn new(start: Option<f64>, length: Option<f64>) -> Self {
        Self {
            origin: None,
            start,
            length: length.unwrap_or(f64::INFINITY),
            held: None,
        }
    }

    /// Tells where the next piece goes: it starts at `time` in the file, if this
    /// is known, and lasts `seconds`. `there` is the length of the sound so far,
    /// without the piece kept aside.
    pub fn next(&mut self, time: Option<f64>, seconds: f64, there: f64) -> Step {
        let tolerance = (PIECES * seconds).clamp(TOLERANCE, MOST);
        let late = time.map(|time| {
            let origin = *self.origin.get_or_insert_with(|| {
                // Decoders may leave out a little of the start.
                self.start
                    .filter(|start| time > start + tolerance)
                    .unwrap_or(time)
            });
            time - origin - there
        });
        if let Some(held) = self.held.take() {
            // This one confirms the time of the one before by not going back.
            let confirmed = time.zip(late).is_some_and(|(time, late)| {
                // Once the one before is there.
                let late = late - held.seconds;
                late.abs() > tolerance
                    && late.signum() == held.late.signum()
                    && time > held.end - tolerance
            });
            let shift = if confirmed { held.late } else { 0.0 };
            return Step::Release(self.believed(shift, there));
        }
        match time.zip(late) {
            Some((time, late)) if late.abs() > tolerance => {
                let end = time + seconds;
                self.held = Some(Held { late, end, seconds });
                Step::Hold
            }
            _ => Step::Append,
        }
    }

    /// `shift` if it can be true. Else the times go on from there.
    fn believed(&mut self, shift: f64, there: f64) -> f64 {
        let known = if shift > 0.0 {
            shift <= LONGEST && there + shift <= self.length + TWICE
        } else {
            -shift <= TWICE
        };
        if known {
            return shift;
        }
        if let Some(origin) = &mut self.origin {
            *origin += shift;
        }
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long the pieces are.
    const PIECE: f64 = 0.04;

    /// Where the pieces with these times end up.
    fn places(start: Option<f64>, times: &[f64]) -> Vec<f64> {
        let mut timeline = Timeline::new(start, Some(9.0));
        let (mut there, mut places) = (0.0, Vec::new());
        let mut held = false;
        for &time in times {
            loop {
                match timeline.next(Some(time), PIECE, there) {
                    Step::Append => {
                        places.push(there);
                        there += PIECE;
                        break;
                    }
                    Step::Hold => {
                        held = true;
                        break;
                    }
                    Step::Release(shift) => {
                        assert!(std::mem::take(&mut held));
                        places.push(there + shift);
                        there += shift + PIECE;
                    }
                }
            }
        }
        if held {
            places.push(there);
        }
        let round = |place: &f64| (place * 100.0).round() / 100.0;
        places.iter().map(round).collect()
    }

    #[test]
    fn sound_stays_at_its_time() {
        // Whatever the time of the start.
        assert_eq!(places(None, &[5.0, 5.04, 5.08]), [0.0, 0.04, 0.08]);
        // Times that are rounded or uneven change nothing.
        assert_eq!(places(None, &[0.0, 0.1, 0.05]), [0.0, 0.04, 0.08]);
        // Missing sound, also around a single piece.
        assert_eq!(places(None, &[0.0, 1.0, 1.04]), [0.0, 1.0, 1.04]);
        assert_eq!(places(None, &[0.0, 1.0, 3.0, 3.04]), [0.0, 1.0, 3.0, 3.04]);
        // Small losses add up.
        let lost: Vec<f64> = (0..20).map(|n| f64::from(n) * 0.06).collect();
        let last = *places(None, &lost).last().unwrap();
        assert!((last - 19.0 * 0.06).abs() <= TOLERANCE, "{last}");
        // From the start on.
        assert_eq!(places(Some(1.0), &[2.0, 2.04]), [1.0, 1.04]);
        // Given twice.
        let twice = [0.0, 0.04, 0.08, 0.12, 0.0, 0.04, 0.08];
        assert_eq!(
            places(None, &twice),
            [0.0, 0.04, 0.08, 0.12, 0.0, 0.04, 0.08]
        );
    }

    #[test]
    fn wrong_times_are_not_believed() {
        // A single one.
        assert_eq!(places(None, &[0.0, 5.0, 0.08]), [0.0, 0.04, 0.08]);
        // After the end of the file.
        assert_eq!(places(None, &[0.0, 50.0, 50.04]), [0.0, 0.04, 0.08]);
        // Times that start again, as when files are put together.
        let again = [0.0, 2.0, 2.04, 0.0, 0.04, 0.08];
        assert_eq!(places(None, &again), [0.0, 2.0, 2.04, 2.08, 2.12, 2.16]);
        // No times at all.
        let mut timeline = Timeline::new(None, None);
        assert_eq!(timeline.next(None, PIECE, 0.0), Step::Append);
        assert_eq!(timeline.next(None, PIECE, 9.0), Step::Append);
    }
}
