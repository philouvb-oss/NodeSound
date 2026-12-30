//! Recording from a microphone.
//!
//! The audio callback only measures the level and fills a lock-free queue; a
//! thread writes the file.

use std::{
    fs::File,
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
        mpsc::{self, RecvTimeoutError},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use cpal::{
    BufferSize, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::{AudioError, Clock, clock::nanoseconds, wav::Wav};

const BUFFER: u32 = 1024;
/// Seconds of sound held while the disk is busy.
const HELD: usize = 8;
const WAKE: Duration = Duration::from_millis(10);

/// A take over a sound starts this long after it, so that it never starts before
/// the sound does. In nanoseconds.
const MARGIN: i64 = 20_000_000;
/// Comparisons of the two clocks kept, about a minute.
const COMPARED: usize = 6_000;

/// A sound input of the computer.
#[derive(Clone)]
pub struct Microphone {
    /// The same from one time to the next.
    pub id: String,
    pub name: String,
    /// The one chosen in the desktop settings.
    pub preferred: bool,
    device: cpal::Device,
}

/// The inputs, without those that repeat what the computer plays.
pub fn microphones() -> Result<Vec<Microphone>, AudioError> {
    let host = cpal::default_host();
    let id = |device: &cpal::Device| device.id().map(|id| id.to_string()).unwrap_or_default();
    let preferred = host.default_input_device().map(|device| id(&device));
    let found = host.input_devices()?.map(|device| {
        let id = id(&device);
        let name = device.description().map(|d| d.name().to_owned());
        Microphone {
            name: name.unwrap_or_else(|_| id.clone()),
            preferred: preferred.as_ref() == Some(&id),
            id,
            device,
        }
    });
    Ok(found.filter(|m| !m.id.ends_with(".monitor")).collect())
}

/// What the threads report to the interface.
#[derive(Default)]
struct Status {
    /// Highest sample since the last look, as the bits of an `f32`.
    peak: AtomicU32,
    /// When the first frame received was captured.
    clock: Clock,
    /// Samples that found the queue full.
    lost: AtomicU64,
    /// Frames of the take that are in its file.
    frames: AtomicU64,
    /// The take cannot go on: the disk is full, or the take too long.
    ended: AtomicBool,
    /// The device is gone.
    failed: AtomicBool,
}

impl Status {
    /// Called by the audio callback: neither allocates nor locks.
    fn receive(&self, samples: &[f32], queue: &mut Producer<f32>) {
        let peak = samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        // The bits of positive numbers are in the same order.
        self.peak.fetch_max(peak.to_bits(), Relaxed);
        // All or nothing, so that the sides are never swapped.
        if let Ok(chunk) = queue.write_chunk_uninit(samples.len()) {
            chunk.fill_from_iter(samples.iter().copied());
        } else {
            self.lost.fetch_add(samples.len() as u64, Relaxed);
        }
    }
}

/// What plays during a take.
pub struct Over {
    pub clock: Arc<Clock>,
    /// The take starts there, in seconds, once it is heard.
    pub from: f64,
    /// Seconds by which the take is late, that the clocks do not tell.
    pub correction: f64,
}

/// How a take ended.
#[derive(Debug, Default)]
pub struct Take {
    /// Where it starts in what played, in seconds.
    pub at: Option<f64>,
    /// What was heard, without a file.
    pub samples: Vec<f32>,
    pub frames: u64,
    /// Samples missing in it, when the computer was too busy.
    pub lost: u64,
    /// It reached its limit.
    pub full: bool,
    /// Why some of it could not be written.
    pub error: Option<io::Error>,
}

enum Order {
    /// Writes to a file, up to a number of frames. Without a file, keeps the
    /// samples.
    Start(Option<File>, u64, Option<Over>),
    Stop(mpsc::Sender<Take>),
}

enum Target {
    File(Wav),
    /// Interleaved samples, with the number of channels.
    Memory(Vec<f32>, usize),
}

impl Target {
    fn frames(&self) -> u64 {
        match self {
            Self::File(wav) => wav.frames(),
            Self::Memory(samples, channels) => (samples.len() / channels) as u64,
        }
    }

    fn write(&mut self, samples: impl Iterator<Item = f32>) -> io::Result<()> {
        match self {
            Self::File(wav) => return wav.write(samples),
            Self::Memory(kept, _) => kept.extend(samples),
        }
        Ok(())
    }
}

/// Places a take in what plays.
struct Sync {
    over: Over,
    sample_rate: u32,
    /// How long the sound was heard before the microphone gave its first frame,
    /// each time it was looked at.
    seen: Vec<i64>,
    /// First frame of the take, among those of the microphone.
    first: Option<u64>,
}

impl Sync {
    fn new(over: Over, sample_rate: u32) -> Self {
        Self {
            over,
            sample_rate,
            seen: Vec::new(),
            first: None,
        }
    }

    /// Frames to skip among those that follow `frame`. None if the sound is not
    /// heard yet.
    fn skip(&mut self, frame: u64, status: &Status) -> Option<u64> {
        let now = self.over.clock.get().zip(status.clock.get());
        let ahead = now.map(|(heard, captured)| captured - heard);
        if let Some(ahead) = ahead
            && self.seen.len() < COMPARED
        {
            self.seen.push(ahead);
        }
        if self.first.is_some() {
            return Some(0);
        }
        let start = nanoseconds(1, 1) as f64 * (self.over.from + self.over.correction);
        let time = nanoseconds(frame as i64, self.sample_rate) + ahead?;
        let wait = (start as i64 + MARGIN - time).max(0).unsigned_abs();
        let wait = u128::from(wait) * u128::from(self.sample_rate);
        let skip = u64::try_from(wait.div_ceil(1_000_000_000)).ok()?;
        self.first = Some(frame + skip);
        Some(skip)
    }

    /// Where the take starts in what played, in seconds.
    fn at(mut self) -> Option<f64> {
        // The first delays told by the system are less exact.
        let settled = self.seen.len() / 4;
        let seen = &mut self.seen[settled..];
        seen.sort_unstable();
        let ahead = *seen.get(seen.len() / 2)?;
        let time = nanoseconds(self.first? as i64, self.sample_rate) + ahead;
        Some((time as f64 / 1e9 - self.over.correction).max(0.0))
    }
}

struct Writing {
    /// None once it failed.
    target: Option<Target>,
    sync: Option<Sync>,
    /// Frames that come before the take.
    skip: u64,
    limit: u64,
    lost_before: u64,
    take: Take,
}

impl Writing {
    fn fail(&mut self, error: io::Error, status: &Status) {
        self.target = None;
        self.take.error = Some(error);
        status.ended.store(true, Relaxed);
    }

    /// Writes `count` samples, the first of which is in this `frame` of the microphone.
    fn write(
        &mut self,
        samples: impl Iterator<Item = f32>,
        count: usize,
        frame: u64,
        channels: usize,
        status: &Status,
    ) {
        let Some(wav) = &mut self.target else {
            return;
        };
        let ready = (count / channels) as u64;
        if let Some(sync) = &mut self.sync {
            match sync.skip(frame, status) {
                Some(skip) => self.skip += skip,
                None => return,
            }
        }
        let skipped = self.skip.min(ready);
        self.skip -= skipped;
        let samples = samples.skip(skipped as usize * channels);
        let left = self.limit - wav.frames();
        let left = usize::try_from(left).unwrap_or(usize::MAX);
        let result = wav.write(samples.take(left.saturating_mul(channels)));
        self.take.frames = wav.frames();
        status.frames.store(self.take.frames, Relaxed);
        if self.take.frames >= self.limit {
            self.take.full = true;
            status.ended.store(true, Relaxed);
        }
        if let Err(error) = result {
            self.fail(error, status);
        }
    }

    fn finish(mut self, status: &Status) -> Take {
        match self.target.take() {
            Some(Target::File(wav)) => self.take.error = wav.finish().err(),
            Some(Target::Memory(samples, _)) => self.take.samples = samples,
            None => {}
        }
        self.take.at = self.sync.take().and_then(Sync::at);
        self.take.lost = status.lost.load(Relaxed) - self.lost_before;
        self.take
    }
}

/// The thread that empties the queue, into a file or not, until the orders end.
fn work(
    mut queue: Consumer<f32>,
    orders: &mpsc::Receiver<Order>,
    status: &Status,
    channels: u16,
    sample_rate: u32,
) {
    let mut writing: Option<Writing> = None;
    // Frames received so far.
    let mut taken = 0;
    loop {
        let order = orders.recv_timeout(WAKE);
        // What came before the order.
        let ready = queue.slots() - queue.slots() % usize::from(channels);
        if let Ok(chunk) = queue.read_chunk(ready) {
            if let Some(writing) = &mut writing {
                // Those lost were received too.
                let lost = status.lost.load(Relaxed) / u64::from(channels);
                let (one, other) = chunk.as_slices();
                let samples = one.iter().chain(other).copied();
                writing.write(samples, ready, taken + lost, channels.into(), status);
            }
            // Even those that were not used.
            chunk.commit_all();
            taken += (ready / usize::from(channels)) as u64;
        }
        match order {
            Ok(Order::Start(file, limit, over)) => {
                status.frames.store(0, Relaxed);
                status.ended.store(false, Relaxed);
                let mut started = Writing {
                    target: None,
                    sync: over.map(|over| Sync::new(over, sample_rate)),
                    skip: 0,
                    limit,
                    lost_before: status.lost.load(Relaxed),
                    take: Take::default(),
                };
                match file.map(|file| Wav::new(file, channels, sample_rate)) {
                    Some(Ok(wav)) => started.target = Some(Target::File(wav)),
                    Some(Err(error)) => started.fail(error, status),
                    None => {
                        started.target = Some(Target::Memory(Vec::new(), channels.into()));
                    }
                }
                writing = Some(started);
            }
            Ok(Order::Stop(answer)) => {
                let take = writing.take().map(|writing| writing.finish(status));
                // Failing to send only means that nobody waits any more.
                let _ = answer.send(take.unwrap_or_default());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(writing) = writing {
                    writing.finish(status);
                }
                return;
            }
        }
    }
}

/// An open microphone. Dropping it during a take ends the file properly.
pub struct Recorder {
    /// Taken to end the thread.
    orders: Option<mpsc::Sender<Order>>,
    thread: Option<JoinHandle<()>>,
    status: Arc<Status>,
    _stream: Option<cpal::Stream>,
}

impl Recorder {
    /// Opens a microphone: its level can be seen, nothing is recorded yet.
    pub fn new(
        microphone: &Microphone,
        channels: u16,
        sample_rate: u32,
    ) -> Result<Self, AudioError> {
        let (mut recorder, mut queue) = Self::without_device(channels, sample_rate);
        let config = StreamConfig {
            channels,
            sample_rate,
            buffer_size: BufferSize::Fixed(BUFFER),
        };
        let (shared, errors) = (recorder.status.clone(), recorder.status.clone());
        let mut received = 0;
        let stream = microphone.device.build_input_stream(
            config,
            move |samples: &[f32], info| {
                let time = info.timestamp();
                let delay = time.callback.duration_since(time.capture);
                shared.clock.captured(received, sample_rate, delay);
                received += (samples.len() / usize::from(channels)) as i64;
                shared.receive(samples, &mut queue);
            },
            move |error| {
                // The other kinds leave the stream running.
                if matches!(
                    error.kind(),
                    cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated
                ) {
                    errors.failed.store(true, Relaxed);
                }
            },
            None,
        )?;
        stream.play()?;
        recorder._stream = Some(stream);
        Ok(recorder)
    }

    /// The thread, and the queue that feeds it.
    fn without_device(channels: u16, sample_rate: u32) -> (Self, Producer<f32>) {
        let size = HELD * sample_rate as usize * usize::from(channels);
        let (producer, consumer) = RingBuffer::new(size);
        let status = Arc::new(Status::default());
        let (orders, receiver) = mpsc::channel();
        let shared = status.clone();
        let thread =
            thread::spawn(move || work(consumer, &receiver, &shared, channels, sample_rate));
        let recorder = Self {
            orders: Some(orders),
            thread: Some(thread),
            status,
            _stream: None,
        };
        (recorder, producer)
    }

    fn order(&self, order: Order) {
        if let Some(orders) = &self.orders {
            // The thread only ends with this recorder.
            let _ = orders.send(order);
        }
    }

    /// Records into `file`, which is empty, `limit` frames at most. The take may
    /// be placed in what plays: it starts once this is heard.
    pub fn start(&self, file: File, limit: u64, over: Option<Over>) {
        self.status.ended.store(false, Relaxed);
        self.order(Order::Start(Some(file), limit, over));
    }

    /// Keeps what is heard until [`Self::stop`], without a file.
    pub(crate) fn listen(&self, over: Over) {
        self.order(Order::Start(None, u64::MAX, Some(over)));
    }

    /// Ends the take, once its file is complete.
    pub fn stop(&self) -> Take {
        self.end().recv().unwrap_or_default()
    }

    /// The same without waiting: the take comes once its file is complete, if
    /// this recorder is kept until then.
    pub fn end(&self) -> mpsc::Receiver<Take> {
        let (sender, answer) = mpsc::channel();
        self.order(Order::Stop(sender));
        answer
    }

    /// Highest level since the last call, 1 being the most.
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.status.peak.swap(0, Relaxed))
    }

    /// Frames recorded so far.
    pub fn frames(&self) -> u64 {
        self.status.frames.load(Relaxed)
    }

    /// The take cannot go on: [`Self::stop`] tells why.
    pub fn ended(&self) -> bool {
        self.status.ended.load(Relaxed) || self.failed()
    }

    /// The microphone is gone.
    pub fn failed(&self) -> bool {
        self.status.failed.load(Relaxed)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.orders = None;
        if let Some(thread) = self.thread.take() {
            // Nothing is left to tell to anybody.
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, path::PathBuf, process, time::Instant};

    use super::*;

    const RATE: u32 = 48_000;

    fn file(name: &str) -> (PathBuf, File) {
        let path = env::temp_dir().join(format!("nodesound-{}-{name}.wav", process::id()));
        let file = File::create(&path).unwrap();
        (path, file)
    }

    /// The samples of a file, checked against what its header tells.
    fn read(path: &PathBuf) -> Vec<f32> {
        let bytes = fs::read(path).unwrap();
        let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(number(4) as usize, bytes.len() - 8);
        let length = number(40) as usize;
        let sound = bytes[44..44 + length].chunks(3);
        sound
            .map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_607.0)
            .collect()
    }

    fn wait(what: impl Fn() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(10), "stuck");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn records_only_between_start_and_stop() {
        let (recorder, mut queue) = Recorder::without_device(2, RATE);
        let (path, target) = file("take");
        recorder.status.receive(&[0.9; 64], &mut queue);
        wait(|| queue.slots() == queue.buffer().capacity());
        assert_eq!(recorder.peak(), 0.9);
        assert_eq!(recorder.peak(), 0.0);
        recorder.start(target, u64::MAX, None);
        let sound: Vec<f32> = (0..9_000).map(|i| (i as f32 / 9_000.0) - 0.5).collect();
        // The order is taken first.
        thread::sleep(5 * WAKE);
        for block in sound.chunks(1_000) {
            recorder.status.receive(block, &mut queue);
        }
        let take = recorder.stop();
        assert!(take.error.is_none() && take.lost == 0);
        assert_eq!(take.frames, 4_500);
        recorder.status.receive(&[0.9; 64], &mut queue);
        let written = read(&path);
        assert_eq!(written.len(), sound.len());
        let same = written.iter().zip(&sound);
        assert!(same.clone().all(|(a, b)| (a - b).abs() < 1e-6));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_take_can_be_read_before_its_end() {
        let (recorder, mut queue) = Recorder::without_device(1, RATE);
        let (path, target) = file("crash");
        recorder.start(target, u64::MAX, None);
        thread::sleep(5 * WAKE);
        for _ in 0..3 {
            recorder.status.receive(&[0.25; RATE as usize], &mut queue);
        }
        wait(|| recorder.frames() == 3 * u64::from(RATE));
        // As a crash would leave it.
        assert!(read(&path).len() >= 2 * RATE as usize);
        // Dropped without a stop.
        recorder.status.receive(&[0.25; 101], &mut queue);
        drop(recorder);
        let bytes = fs::read(&path).unwrap();
        assert_eq!(bytes.len() % 2, 0);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_take_ends_at_its_limit_and_lost_samples_are_counted() {
        let (recorder, mut queue) = Recorder::without_device(1, RATE);
        let (path, target) = file("limit");
        recorder.start(target, 1_000, None);
        thread::sleep(5 * WAKE);
        recorder.status.receive(&[0.1; 1_500], &mut queue);
        wait(|| recorder.ended());
        // More than the queue can ever hold.
        let much = vec![0.1; HELD * RATE as usize + 1];
        recorder.status.receive(&much, &mut queue);
        let take = recorder.stop();
        assert_eq!((take.frames, take.lost), (1_000, much.len() as u64));
        assert!(take.full);
        assert_eq!(read(&path).len(), 1_000);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_take_over_a_sound_knows_where_it_starts() {
        let (recorder, mut queue) = Recorder::without_device(2, RATE);
        let second = 1_000_000_000;
        // Received before the take.
        recorder.status.receive(&[0.0; 200], &mut queue);
        wait(|| queue.slots() == queue.buffer().capacity());
        let clock = Arc::new(Clock::default());
        recorder.status.clock.set(5 * second);
        recorder.listen(Over {
            clock: clock.clone(),
            from: 2.0,
            correction: 0.05,
        });
        thread::sleep(5 * WAKE);
        // Each frame holds its number. Not kept: nothing plays yet.
        let frames = |range: std::ops::Range<u32>| -> Vec<f32> {
            range.flat_map(|frame| [frame as f32; 2]).collect()
        };
        recorder.status.receive(&frames(100..5_000), &mut queue);
        wait(|| queue.slots() == queue.buffer().capacity());
        // What plays started 3 s before the microphone: 2.05 s of it are past,
        // the take can start at once.
        clock.set(2 * second);
        recorder.status.receive(&frames(5_000..6_000), &mut queue);
        let take = recorder.stop();
        assert!(
            take.samples == frames(5_000..6_000),
            "{} {:?}",
            take.samples.len(),
            take.samples.first()
        );
        let at = 5_000.0 / f64::from(RATE) + 3.0 - 0.05;
        assert!((take.at.unwrap() - at).abs() < 1e-6);

        // Now 1.9 s before: the take waits for the right frame.
        clock.clear();
        recorder.listen(Over {
            clock: clock.clone(),
            from: 2.0,
            correction: 0.05,
        });
        thread::sleep(5 * WAKE);
        clock.set(5 * second - 19 * second / 10);
        recorder.status.receive(&frames(6_000..9_000), &mut queue);
        recorder.status.receive(&frames(9_000..12_000), &mut queue);
        let take = recorder.stop();
        // 2.05 s and the margin, less 1.9 s.
        assert!(
            take.samples == frames(8_160..12_000),
            "{} {:?}",
            take.samples.len(),
            take.samples.first()
        );
        assert!((take.at.unwrap() - 2.02).abs() < 1e-6);

        // Nothing was heard.
        clock.clear();
        recorder.listen(Over {
            clock,
            from: 0.0,
            correction: 0.0,
        });
        recorder.status.receive(&frames(0..100), &mut queue);
        let take = recorder.stop();
        assert!(take.at.is_none() && take.samples.is_empty());
    }

    #[test]
    fn a_file_that_cannot_be_written_ends_the_take() {
        let (recorder, _queue) = Recorder::without_device(1, RATE);
        let (path, target) = file("full");
        drop(target);
        // Opened for reading only.
        recorder.start(File::open(&path).unwrap(), 1_000, None);
        wait(|| recorder.ended());
        assert!(recorder.stop().error.is_some());
        fs::remove_file(path).unwrap();
    }
}
