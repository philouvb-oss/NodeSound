//! Writes a WAV file that can be read at any time, even if the program stops
//! before its end.

use std::{
    fs::File,
    io::{self, BufWriter, Seek, SeekFrom, Write},
};

const HEADER: usize = 44;
const BYTES: u32 = 3;

/// 24-bit samples.
pub struct Wav {
    file: BufWriter<File>,
    channels: u16,
    sample_rate: u32,
    /// Bytes of sound written.
    length: u64,
    /// Bytes of sound that the header tells about.
    known: u64,
}

impl Wav {
    pub fn new(file: File, channels: u16, sample_rate: u32) -> io::Result<Self> {
        let mut wav = Self {
            file: BufWriter::new(file),
            channels,
            sample_rate,
            length: 0,
            known: 0,
        };
        wav.file.write_all(&wav.header())?;
        wav.file.flush()?;
        Ok(wav)
    }

    fn header(&self) -> [u8; HEADER] {
        let frame = u32::from(self.channels) * BYTES;
        // The format cannot tell more; the players then read to the end.
        let length = u32::try_from(self.length).unwrap_or(u32::MAX - 64);
        let mut header = [0; HEADER];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            header[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        put(b"RIFF");
        // An odd length is followed by one more byte.
        put(&(HEADER as u32 - 8 + length + length % 2).to_le_bytes());
        put(b"WAVEfmt ");
        put(&16u32.to_le_bytes());
        put(&1u16.to_le_bytes());
        put(&self.channels.to_le_bytes());
        put(&self.sample_rate.to_le_bytes());
        put(&(self.sample_rate * frame).to_le_bytes());
        put(&(frame as u16).to_le_bytes());
        put(&(BYTES as u16 * 8).to_le_bytes());
        put(b"data");
        put(&length.to_le_bytes());
        header
    }

    /// Adds interleaved samples, whole frames only.
    pub fn write(&mut self, samples: impl Iterator<Item = f32>) -> io::Result<()> {
        const FULL: f32 = 8_388_607.0;
        for sample in samples {
            let value = (sample.clamp(-1.0, 1.0) * FULL).round() as i32;
            self.file.write_all(&value.to_le_bytes()[..3])?;
            self.length += u64::from(BYTES);
        }
        // Every second, so that a crash loses no more.
        let second = u64::from(self.sample_rate * u32::from(self.channels) * BYTES);
        if self.length - self.known >= second {
            self.update()?;
        }
        Ok(())
    }

    pub fn frames(&self) -> u64 {
        self.length / u64::from(BYTES) / u64::from(self.channels)
    }

    /// Puts what was written on the disk, with a header that tells its length.
    fn update(&mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        let header = self.header();
        self.file.write_all(&header)?;
        self.file
            .seek(SeekFrom::Start(HEADER as u64 + self.length))?;
        self.file.flush()?;
        self.known = self.length;
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.update()?;
        if self.length % 2 == 1 {
            self.file.write_all(&[0])?;
            self.file.flush()?;
        }
        self.file.get_ref().sync_all()
    }
}
