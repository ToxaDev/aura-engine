//! FLAC decoding that also takes 32-bit streams.
//!
//! symphonia's FLAC decoder keeps every sample, the stereo Side channel
//! included, in an `i32`. A 32-bit stream's Side channel (L − R) needs 33
//! bits, and so may its residuals and warm-up samples: those wrap, the
//! predictor runs on wrapped history, and the track plays as loud crackle
//! and hiss over the voice. Here a 32-bit stream is decoded with 64-bit
//! integers throughout; every other FLAC keeps symphonia's decoder.

use symphonia::core::audio::{AsGenericAudioBufferRef, AudioBuffer, AudioMut, AudioSpec, GenericAudioBufferRef};
use symphonia::core::codecs::audio::well_known::CODEC_ID_FLAC;
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions, FinalizeResult};
use symphonia::core::codecs::registry::{RegisterableAudioDecoder, SupportedAudioCodec};
use symphonia::core::codecs::CodecInfo;
use symphonia::core::errors::{decode_error, unsupported_error, Error, Result};
use symphonia::core::packet::PacketRef;
use symphonia::default::codecs::FlacDecoder as NarrowDecoder;

/// The FLAC decoder registered in `player::radio::decode::codecs()`.
pub enum FlacDecoder {
    /// 4–24-bit streams: symphonia's own decoder.
    Narrow(NarrowDecoder),
    /// 32-bit streams.
    Wide(WideDecoder),
}

/// Bits per sample from the STREAMINFO block (the codec's extra data).
fn streaminfo_bits(extra: &[u8]) -> Option<u32> {
    // 2+2 block sizes, 3+3 frame sizes, then 20 bits rate, 3 channels-1, 5 bps-1.
    (extra.len() >= 34).then(|| ((u32::from(extra[12] & 1) << 4) | u32::from(extra[13] >> 4)) + 1)
}

/// Max block size from STREAMINFO.
fn streaminfo_block_max(extra: &[u8]) -> Option<usize> {
    (extra.len() >= 34).then(|| usize::from(u16::from_be_bytes([extra[2], extra[3]])))
}

impl FlacDecoder {
    /// symphonia's decoder, or the wide one for a 32-bit stream.
    pub fn try_new(params: &AudioCodecParameters, opts: &AudioDecoderOptions) -> Result<Self> {
        let bits = params.extra_data.as_deref().and_then(streaminfo_bits).or(params.bits_per_sample);
        if bits == Some(32) {
            Ok(FlacDecoder::Wide(WideDecoder::try_new(params)?))
        } else {
            Ok(FlacDecoder::Narrow(NarrowDecoder::try_new(params, opts)?))
        }
    }
}

impl RegisterableAudioDecoder for FlacDecoder {
    fn try_registry_new(params: &AudioCodecParameters, opts: &AudioDecoderOptions) -> Result<Box<dyn AudioDecoder>> {
        Ok(Box::new(FlacDecoder::try_new(params, opts)?))
    }

    fn supported_codecs() -> &'static [SupportedAudioCodec] {
        NarrowDecoder::supported_codecs()
    }
}

impl AudioDecoder for FlacDecoder {
    fn reset(&mut self) {
        match self {
            FlacDecoder::Narrow(d) => d.reset(),
            FlacDecoder::Wide(_) => {}
        }
    }

    fn codec_info(&self) -> &CodecInfo {
        match self {
            FlacDecoder::Narrow(d) => d.codec_info(),
            FlacDecoder::Wide(_) => &NarrowDecoder::supported_codecs()[0].info,
        }
    }

    fn codec_params(&self) -> &AudioCodecParameters {
        match self {
            FlacDecoder::Narrow(d) => d.codec_params(),
            FlacDecoder::Wide(d) => &d.params,
        }
    }

    fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
        match self {
            FlacDecoder::Narrow(d) => d.decode_ref(packet),
            FlacDecoder::Wide(d) => {
                if let Err(e) = d.decode_frame(packet.data) {
                    d.buf.clear();
                    return Err(e);
                }
                Ok(d.buf.as_generic_audio_buffer_ref())
            }
        }
    }

    fn finalize(&mut self) -> FinalizeResult {
        match self {
            FlacDecoder::Narrow(d) => d.finalize(),
            FlacDecoder::Wide(_) => FinalizeResult::default(),
        }
    }

    fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
        match self {
            FlacDecoder::Narrow(d) => d.last_decoded(),
            FlacDecoder::Wide(d) => d.buf.as_generic_audio_buffer_ref(),
        }
    }
}

/// How a frame's channels are coded.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Assign {
    Independent(usize),
    LeftSide,
    RightSide,
    MidSide,
}

/// A FLAC frame decoder on 64-bit integers.
pub struct WideDecoder {
    params: AudioCodecParameters,
    buf: AudioBuffer<i32>,
    /// One plane per channel; a 33-bit Side fits.
    planes: Vec<Vec<i64>>,
    /// Frames whose stereo was coded with a Side channel (for the tests).
    #[cfg(test)]
    side_frames: usize,
}

impl WideDecoder {
    fn try_new(params: &AudioCodecParameters) -> Result<Self> {
        if params.codec != CODEC_ID_FLAC {
            return unsupported_error("flac: invalid codec");
        }
        let extra = params.extra_data.as_deref().ok_or(Error::Unsupported("flac: missing extra data"))?;
        let block_max = streaminfo_block_max(extra).filter(|&n| n > 0).unwrap_or(65_535);
        let rate = params.sample_rate.ok_or(Error::Unsupported("flac: no sample rate"))?;
        let channels = params.channels.clone().ok_or(Error::Unsupported("flac: no channel layout"))?;
        let n_ch = channels.count();
        let mut params = params.clone();
        params.with_bits_per_sample(32).with_max_frames_per_packet(block_max as u64);
        Ok(WideDecoder {
            params,
            buf: AudioBuffer::new(AudioSpec::new(rate, channels), block_max),
            planes: vec![Vec::new(); n_ch],
            #[cfg(test)]
            side_frames: 0,
        })
    }

    fn decode_frame(&mut self, data: &[u8]) -> Result<()> {
        // Sync code 0b1111_1111_1111_10x, byte aligned.
        let start = data
            .windows(2)
            .position(|w| w[0] == 0xff && (w[1] & 0xfe) == 0xf8)
            .ok_or(Error::DecodeError("flac: no frame sync"))?;
        let mut bs = Bits::new(&data[start..]);
        let (block, assign, bps) = read_header(&mut bs, self.params.bits_per_sample.unwrap_or(32))?;
        let n_ch = self.planes.len();
        let coded_ch = match assign {
            Assign::Independent(c) => c,
            _ => 2,
        };
        if coded_ch != n_ch {
            return decode_error("flac: frame channel count differs from the stream's");
        }
        if block > self.buf.capacity() {
            return decode_error("flac: block larger than the stream's maximum");
        }
        for p in self.planes.iter_mut() {
            p.clear();
            p.resize(block, 0);
        }
        match assign {
            Assign::Independent(_) => {
                for p in self.planes.iter_mut() {
                    read_subframe(&mut bs, bps, p)?;
                }
            }
            Assign::LeftSide | Assign::MidSide => {
                let (a, b) = self.planes.split_at_mut(1);
                read_subframe(&mut bs, bps, &mut a[0])?;
                read_subframe(&mut bs, bps + 1, &mut b[0])?;
            }
            Assign::RightSide => {
                let (a, b) = self.planes.split_at_mut(1);
                read_subframe(&mut bs, bps + 1, &mut a[0])?;
                read_subframe(&mut bs, bps, &mut b[0])?;
            }
        }
        if assign != Assign::Independent(n_ch) {
            #[cfg(test)]
            {
                self.side_frames += 1;
            }
            let (a, b) = self.planes.split_at_mut(1);
            let (p0, p1) = (&mut a[0], &mut b[0]);
            for (x, y) in p0.iter_mut().zip(p1.iter_mut()) {
                match assign {
                    // x = L, y = S → R = L − S
                    Assign::LeftSide => *y = *x - *y,
                    // x = S, y = R → L = R + S
                    Assign::RightSide => *x += *y,
                    // x = M, y = S: L = (2M + (S&1) + S) / 2, R = (2M + (S&1) − S) / 2
                    _ => {
                        let m = (*x << 1) | (*y & 1);
                        let s = *y;
                        *x = (m + s) >> 1;
                        *y = (m - s) >> 1;
                    }
                }
            }
        }

        self.buf.clear();
        self.buf.render_uninit(Some(block));
        let shift = 32 - bps.min(32);
        for (i, p) in self.planes.iter().enumerate() {
            let out = self.buf.plane_mut(i).ok_or(Error::DecodeError("flac: unexpected channel"))?;
            for (o, &v) in out.iter_mut().zip(p.iter()) {
                *o = (v << shift).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
            }
        }
        Ok(())
    }
}

/// An MSB-first bit reader over one frame.
struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Bits { d, pos: 0 }
    }

    /// The next 64 bits from `pos`, zero past the end; the top 57 at least are real.
    fn peek(&self) -> u64 {
        let i = self.pos >> 3;
        let mut b = [0u8; 8];
        let end = (i + 8).min(self.d.len());
        if i < end {
            b[..end - i].copy_from_slice(&self.d[i..end]);
        }
        u64::from_be_bytes(b) << (self.pos & 7)
    }

    /// `n` (≤ 56) bits as an unsigned value.
    fn read(&mut self, n: u32) -> Result<u64> {
        if n == 0 {
            return Ok(0);
        }
        if self.pos + n as usize > self.d.len() * 8 {
            return decode_error("flac: frame ends early");
        }
        let v = self.peek() >> (64 - n);
        self.pos += n as usize;
        Ok(v)
    }

    /// `n` (≤ 56) bits as a two's complement value.
    fn read_signed(&mut self, n: u32) -> Result<i64> {
        if n == 0 {
            return Ok(0);
        }
        let v = self.read(n)?;
        Ok(((v << (64 - n)) as i64) >> (64 - n))
    }

    fn read_bit(&mut self) -> Result<bool> {
        Ok(self.read(1)? == 1)
    }

    /// Zeros before the next one bit (which is consumed).
    fn read_unary(&mut self) -> Result<u64> {
        let mut count = 0u64;
        loop {
            let valid = 64 - (self.pos & 7) as u32;
            let lz = self.peek().leading_zeros();
            if lz < valid {
                if self.pos + lz as usize + 1 > self.d.len() * 8 {
                    return decode_error("flac: frame ends early");
                }
                self.pos += lz as usize + 1;
                return Ok(count + u64::from(lz));
            }
            count += u64::from(valid);
            self.pos += valid as usize;
            if self.pos >= self.d.len() * 8 {
                return decode_error("flac: frame ends early");
            }
        }
    }
}

/// CRC-8 (poly 0x07) of the frame header.
fn crc8(bytes: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bytes {
        crc ^= b;
        for _ in 0..8 {
            crc = if crc & 0x80 != 0 { (crc << 1) ^ 0x07 } else { crc << 1 };
        }
    }
    crc
}

/// The frame header: block size, channel coding and bits per sample.
fn read_header(bs: &mut Bits<'_>, stream_bps: u32) -> Result<(usize, Assign, u32)> {
    let sync = bs.read(16)?;
    let _variable = sync & 1 == 1;
    let desc = bs.read(16)? as u32;
    if desc & 1 == 1 {
        return decode_error("flac: frame header reserved bit set");
    }
    let block_enc = desc >> 12;
    let rate_enc = (desc >> 8) & 0xf;
    let ch_enc = (desc >> 4) & 0xf;
    let bps_enc = (desc >> 1) & 0x7;

    // The UTF-8-like coded frame or sample number.
    let first = bs.read(8)? as u8;
    let extra = match first.leading_ones() {
        0 => 0,
        n @ 2..=7 => n - 1,
        _ => return decode_error("flac: bad frame number"),
    };
    for _ in 0..extra {
        if bs.read(8)? & 0xc0 != 0x80 {
            return decode_error("flac: bad frame number");
        }
    }

    let block = match block_enc {
        0x1 => 192,
        0x2..=0x5 => 576 << (block_enc - 2),
        0x6 => bs.read(8)? as usize + 1,
        0x7 => bs.read(16)? as usize + 1,
        0x8..=0xf => 256 << (block_enc - 8),
        _ => return decode_error("flac: reserved block size"),
    };
    match rate_enc {
        0xc => {
            bs.read(8)?;
        }
        0xd | 0xe => {
            bs.read(16)?;
        }
        0xf => return decode_error("flac: reserved sample rate"),
        _ => {}
    }
    let bps = match bps_enc {
        0 => stream_bps,
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => return decode_error("flac: reserved bits per sample"),
    };
    let assign = match ch_enc {
        0x0..=0x7 => Assign::Independent(ch_enc as usize + 1),
        0x8 => Assign::LeftSide,
        0x9 => Assign::RightSide,
        0xa => Assign::MidSide,
        _ => return decode_error("flac: reserved channel assignment"),
    };
    let header_end = bs.pos / 8;
    let crc = bs.read(8)? as u8;
    if crc != crc8(&bs.d[..header_end]) {
        return decode_error("flac: frame header CRC mismatch");
    }
    Ok((block, assign, bps))
}

fn read_subframe(bs: &mut Bits<'_>, frame_bps: u32, buf: &mut [i64]) -> Result<()> {
    if bs.read_bit()? {
        return decode_error("flac: subframe padding is not 0");
    }
    let kind = bs.read(6)? as u32;
    let wasted = if bs.read_bit()? { bs.read_unary()? as u32 + 1 } else { 0 };
    if wasted >= frame_bps {
        return decode_error("flac: too many wasted bits");
    }
    let bps = frame_bps - wasted;
    match kind {
        0x00 => {
            let v = bs.read_signed(bps)?;
            buf.iter_mut().for_each(|s| *s = v);
        }
        0x01 => {
            for s in buf.iter_mut() {
                *s = bs.read_signed(bps)?;
            }
        }
        0x08..=0x0c => {
            let order = (kind & 7) as usize;
            if order > buf.len() {
                return decode_error("flac: predictor order above block size");
            }
            for s in buf[..order].iter_mut() {
                *s = bs.read_signed(bps)?;
            }
            read_residual(bs, order, buf)?;
            fixed_predict(order, buf);
        }
        0x20..=0x3f => {
            let order = (kind & 0x1f) as usize + 1;
            if order > buf.len() {
                return decode_error("flac: predictor order above block size");
            }
            for s in buf[..order].iter_mut() {
                *s = bs.read_signed(bps)?;
            }
            let precision = bs.read(4)? as u32 + 1;
            if precision > 15 {
                return decode_error("flac: reserved LPC precision");
            }
            let shift = bs.read_signed(5)?;
            if shift < 0 {
                return unsupported_error("flac: negative LPC shift");
            }
            let mut coeffs = [0i64; 32];
            for c in coeffs[..order].iter_mut() {
                *c = bs.read_signed(precision)?;
            }
            read_residual(bs, order, buf)?;
            for i in order..buf.len() {
                let mut acc: i128 = 0;
                for (j, &c) in coeffs[..order].iter().enumerate() {
                    acc += i128::from(c) * i128::from(buf[i - 1 - j]);
                }
                buf[i] += (acc >> shift) as i64;
            }
        }
        _ => return decode_error("flac: reserved subframe type"),
    }
    if wasted > 0 {
        buf.iter_mut().for_each(|s| *s <<= wasted);
    }
    Ok(())
}

fn read_residual(bs: &mut Bits<'_>, order: usize, buf: &mut [i64]) -> Result<()> {
    let param_bits = match bs.read(2)? {
        0 => 4,
        1 => 5,
        _ => return decode_error("flac: reserved residual coding"),
    };
    let part_order = bs.read(4)? as u32;
    let part_len = buf.len() >> part_order;
    if part_len << part_order != buf.len() || order > part_len {
        return decode_error("flac: residual partitions do not fit the block");
    }
    let escape = (1u64 << param_bits) - 1;
    let mut i = order;
    for p in 0..(1usize << part_order) {
        let end = (p + 1) * part_len;
        let k = bs.read(param_bits)?;
        if k == escape {
            let n = bs.read(5)? as u32;
            for s in buf[i..end].iter_mut() {
                *s = bs.read_signed(n)?;
            }
        } else {
            let k = k as u32;
            for s in buf[i..end].iter_mut() {
                let q = bs.read_unary()?;
                if q > (1 << 40) {
                    return decode_error("flac: residual out of range");
                }
                let u = (q << k) | bs.read(k)?;
                *s = ((u >> 1) as i64) ^ -((u & 1) as i64);
            }
        }
        i = end;
    }
    Ok(())
}

fn fixed_predict(order: usize, b: &mut [i64]) {
    for i in order..b.len() {
        b[i] += match order {
            0 => 0,
            1 => b[i - 1],
            2 => 2 * b[i - 1] - b[i - 2],
            3 => 3 * b[i - 1] - 3 * b[i - 2] + b[i - 3],
            _ => 4 * b[i - 1] - 6 * b[i - 2] + 4 * b[i - 3] - b[i - 4],
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use md5::{Digest, Md5};
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;

    /// 0.1 s of 32-bit stereo near full scale, R ≈ −L: its Side needs 33 bits.
    const SIDE32: &[u8] = include_bytes!("testdata/flac32_side.flac");

    /// Decodes a FLAC file; returns STREAMINFO's MD5, the MD5 of the decoded
    /// samples (little-endian, interleaved, at the stream's width), the
    /// number of frames and the decoder used.
    fn decode(bytes: Vec<u8>, ours: bool) -> ([u8; 16], [u8; 16], usize, Option<usize>) {
        let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("flac");
        let mut format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .expect("probe");
        let track = format.default_track(symphonia::core::formats::TrackType::Audio).expect("track").clone();
        let params = track.codec_params.as_ref().and_then(|p| p.audio()).expect("audio").clone();
        let extra = params.extra_data.as_deref().expect("streaminfo");
        let mut md5_expected = [0u8; 16];
        md5_expected.copy_from_slice(&extra[18..34]);
        let bits = streaminfo_bits(extra).unwrap();
        let bytes_per = bits.div_ceil(8) as usize;
        let mut dec = if ours {
            FlacDecoder::try_new(&params, &Default::default()).unwrap()
        } else {
            FlacDecoder::Narrow(NarrowDecoder::try_new(&params, &Default::default()).unwrap())
        };
        let mut md5 = Md5::new();
        let mut frames = 0;
        let mut samples: Vec<i32> = Vec::new();
        while let Ok(Some(packet)) = format.next_packet() {
            let Ok(buf) = dec.decode(&packet) else { continue };
            samples.resize(buf.frames() * buf.num_planes(), 0);
            buf.copy_to_slice_interleaved(&mut samples);
            frames += buf.frames();
            for &s in &samples {
                let v = s >> (32 - bits);
                md5.update(&v.to_le_bytes()[..bytes_per]);
            }
        }
        let side = match &dec {
            FlacDecoder::Wide(w) => Some(w.side_frames),
            FlacDecoder::Narrow(_) => None,
        };
        (md5_expected, md5.finalize().into(), frames, side)
    }

    #[test]
    fn streaminfo_fields() {
        let extra = &SIDE32[8..42];
        assert_eq!(streaminfo_bits(extra), Some(32));
        assert!(streaminfo_block_max(extra).unwrap() >= 4096);
    }

    /// A 32-bit stream decodes bit-exact: the MD5 FLAC keeps of the source matches.
    #[test]
    fn thirty_two_bit_side_stereo_is_bit_exact() {
        let (want, got, frames, side) = decode(SIDE32.to_vec(), true);
        assert_eq!(frames, 4800);
        assert!(side.unwrap() > 0, "the fixture must code its stereo with a Side channel");
        assert_eq!(got, want, "32-bit FLAC must decode to the samples it was made from");
    }

    /// symphonia's own decoder does not (why this module exists).
    #[test]
    fn symphonia_alone_breaks_on_it() {
        let (want, got, _, _) = decode(SIDE32.to_vec(), false);
        assert_ne!(got, want);
    }

    #[test]
    fn crc8_known_value() {
        // CRC-8/SMBUS (poly 0x07, init 0) of "123456789" is 0xF4.
        assert_eq!(crc8(b"123456789"), 0xf4);
    }

    /// A real 32-bit FLAC (set AURA_FLAC32_FILE to its path): its MD5 matches.
    #[test]
    #[ignore]
    fn real_file_is_bit_exact() {
        let path = std::env::var("AURA_FLAC32_FILE").expect("AURA_FLAC32_FILE");
        let (want, got, frames, _) = decode(std::fs::read(path).unwrap(), true);
        assert!(frames > 0);
        assert_eq!(got, want);
    }
}
