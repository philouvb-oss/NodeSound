//! What goes between the interface and the audio callback. Nothing here needs a
//! device.

use std::{
    collections::VecDeque,
    mem::discriminant,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

use ns_core::{Plan, Transport};
use rtrb::{Consumer, Producer, PushError, RingBuffer};

const COMMANDS: usize = 64;
/// A callback that says nothing for so long while it is needed will not come back.
/// Some wireless devices take a few seconds to start.
const STUCK: Duration = Duration::from_secs(5);

pub enum Command {
    Plan(Box<Plan>),
    Play,
    Pause,
    Stop,
    Seek(u64),
    Region(Option<(u64, u64)>),
}

impl Command {
    /// Whether nothing is left of this one after `next`.
    fn is_replaced_by(&self, next: &Self) -> bool {
        matches!(self, Self::Plan(_) | Self::Seek(_) | Self::Region(_))
            && discriminant(self) == discriminant(next)
    }
}

/// What the callback reports to the interface.
#[derive(Default)]
pub struct Status {
    pub position: AtomicU64,
    pub playing: AtomicBool,
    pub failed: AtomicBool,
    /// How many times the callback ran.
    turns: AtomicU64,
}

/// The side of the interface.
pub struct Link {
    commands: Producer<Command>,
    /// Those that found the queue full, in order.
    waiting: VecDeque<Command>,
    retired: Consumer<Box<Plan>>,
    pub status: Arc<Status>,
    /// The turns of the callback when last looked at, and since when they have not
    /// changed while something is expected.
    turns: u64,
    since: Option<Instant>,
}

/// The side of the callback.
pub struct Driver {
    commands: Consumer<Command>,
    retire: Producer<Box<Plan>>,
    status: Arc<Status>,
    pub transport: Transport,
}

pub fn link(sample_rate: u32) -> (Link, Driver) {
    let (sender, receiver) = RingBuffer::new(COMMANDS);
    // Twice as large, so it cannot fill up before it is emptied: see `flush`.
    let (retire, retired) = RingBuffer::new(2 * COMMANDS);
    let status = Arc::new(Status::default());
    let link = Link {
        commands: sender,
        waiting: VecDeque::new(),
        retired,
        status: status.clone(),
        turns: 0,
        since: None,
    };
    let driver = Driver {
        commands: receiver,
        retire,
        status,
        transport: Transport::new(sample_rate),
    };
    (link, driver)
}

impl Link {
    /// Sends a command, now or once there is room, after those that wait.
    pub fn send(&mut self, command: Command) {
        if let Some(last) = self.waiting.back_mut()
            && last.is_replaced_by(&command)
        {
            *last = command;
        } else {
            self.waiting.push_back(command);
        }
        self.flush();
    }

    fn flush(&mut self) {
        while let Some(command) = self.waiting.pop_front() {
            // Before each one: the callback may use them as fast as they come.
            while self.retired.pop().is_ok() {}
            if let Err(PushError::Full(command)) = self.commands.push(command) {
                self.waiting.push_front(command);
                return;
            }
        }
    }

    /// Frees the plans that the callback no longer uses, sends what waits, and
    /// notices if the callback is stuck.
    pub fn collect(&mut self, now: Instant) {
        while self.retired.pop().is_ok() {}
        self.flush();
        let turns = self.status.turns.load(Relaxed);
        let waited_for = !self.waiting.is_empty()
            || self.commands.slots() < COMMANDS
            || self.status.playing.load(Relaxed);
        if !waited_for {
            self.since = None;
        } else if turns != self.turns || self.since.is_none() {
            self.since = Some(now);
        } else if self
            .since
            .is_some_and(|since| now.saturating_duration_since(since) >= STUCK)
        {
            self.status.failed.store(true, Relaxed);
        }
        self.turns = turns;
    }
}

impl Driver {
    /// Follows the commands and fills interleaved samples.
    pub fn process(&mut self, output: &mut [f32], channels: usize) {
        let transport = &mut self.transport;
        while let Ok(command) = self.commands.pop() {
            match command {
                Command::Plan(plan) => {
                    if let Some(old) = transport.set_plan(plan) {
                        // Cannot be full, see above.
                        let _ = self.retire.push(old);
                    }
                }
                Command::Play => transport.play(),
                Command::Pause => transport.pause(),
                Command::Stop => transport.stop(),
                Command::Seek(position) => transport.seek(position),
                Command::Region(region) => transport.set_region(region),
            }
        }
        transport.process(output, channels);
        if let Some(old) = transport.take_retired() {
            // A plan sent for each one handed back: cannot be full.
            let _ = self.retire.push(old);
        }
        self.status.position.store(transport.position(), Relaxed);
        self.status.playing.store(transport.playing(), Relaxed);
        self.status.turns.fetch_add(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use ns_core::{AudioBuffer, Connection, Graph, Node, NodeKind, Port};

    use super::*;

    const RATE: u32 = 48_000;

    fn plan() -> Box<Plan> {
        let node = |id, kind| Node {
            id,
            kind,
            pos: [0.0; 2],
            disabled: false,
        };
        let file = NodeKind::File {
            path: String::new(),
        };
        let graph = Graph {
            nodes: vec![node(0, file), node(1, NodeKind::Output)],
            connections: vec![Connection {
                from: Port { node: 0, port: 0 },
                to: Port { node: 1, port: 0 },
            }],
            ..Graph::default()
        };
        let silence = Arc::new(AudioBuffer {
            sample_rate: RATE,
            channels: vec![vec![0.0; RATE as usize]],
        });
        let clips = HashMap::from([(0, silence)]);
        Box::new(Plan::new(&graph, &clips, RATE).unwrap())
    }

    fn turn(driver: &mut Driver) {
        driver.process(&mut [0.0; 512], 2);
    }

    #[test]
    fn nothing_is_lost_when_the_queue_is_full() {
        let (mut link, mut driver) = link(RATE);
        link.send(Command::Plan(plan()));
        // None replaces another.
        for _ in 0..2 * COMMANDS {
            link.send(Command::Pause);
            link.send(Command::Play);
        }
        link.send(Command::Stop);
        link.send(Command::Seek(10));
        link.send(Command::Seek(20_000));
        link.send(Command::Play);
        assert!(link.waiting.len() > COMMANDS);
        let now = Instant::now();
        while !link.waiting.is_empty() {
            turn(&mut driver);
            link.collect(now);
        }
        turn(&mut driver);
        assert!(driver.transport.playing());
        let position = driver.transport.position();
        assert!((20_000..21_000).contains(&position), "{position}");
        assert!(!link.status.failed.load(Relaxed));
    }

    #[test]
    fn only_the_last_of_the_same_settings_waits() {
        let (mut link, mut driver) = link(RATE);
        for _ in 0..COMMANDS {
            link.send(Command::Pause);
        }
        for position in 0..1000 {
            link.send(Command::Seek(position));
        }
        for _ in 0..10 {
            link.send(Command::Plan(plan()));
        }
        assert_eq!(link.waiting.len(), 2);
        turn(&mut driver);
        link.collect(Instant::now());
        turn(&mut driver);
        assert_eq!(driver.transport.position(), 999);
    }

    #[test]
    fn a_stuck_callback_is_a_lost_device() {
        let (mut link, mut driver) = link(RATE);
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let failed = |link: &Link| link.status.failed.load(Relaxed);
        // Nothing is asked: it may be silent.
        link.collect(start);
        link.collect(after(60));
        assert!(!failed(&link));
        link.send(Command::Plan(plan()));
        link.collect(after(60));
        // It was slow, and does its work.
        link.collect(after(64));
        turn(&mut driver);
        link.collect(after(66));
        link.collect(after(120));
        assert!(!failed(&link));
        // The interface slept, not the callback.
        link.send(Command::Play);
        turn(&mut driver);
        link.collect(after(130));
        turn(&mut driver);
        link.collect(after(200));
        assert!(!failed(&link));
        // It stops while it plays.
        link.collect(after(204));
        assert!(!failed(&link));
        link.collect(after(205));
        assert!(failed(&link));
    }

    #[test]
    fn a_command_that_nobody_takes_is_noticed() {
        let (mut link, _driver) = link(RATE);
        let start = Instant::now();
        link.send(Command::Pause);
        link.collect(start);
        assert!(!link.status.failed.load(Relaxed));
        link.collect(start + STUCK);
        assert!(link.status.failed.load(Relaxed));
    }
}
