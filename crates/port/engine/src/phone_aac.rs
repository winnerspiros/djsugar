//! AAC the decoder here cannot follow, HE-AAC above all, decoded by the phone's own decoder.

use std::time::Duration;

use ndk::media::media_codec::{
    DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, MediaCodec, MediaCodecDirection,
};
use ndk::media::media_format::MediaFormat;
use symphonia::core::audio::{Audio, AudioBuffer, AudioSpec, Channels, GenericAudioBufferRef, Position};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, FinalizeResult};
use symphonia::core::codecs::CodecInfo;
use symphonia::core::errors::{Error, Result};
use symphonia::core::packet::PacketRef;

const MIME: &str = "audio/mp4a-latm";
const END: u32 = 4;
const INFO: CodecInfo = CodecInfo { short_name: "aac-phone", long_name: "the phone's AAC decoder", profiles: &[] };

pub struct PhoneAac {
    codec: MediaCodec,
    params: AudioCodecParameters,
    rate: u32,
    channels: usize,
    out: AudioBuffer<f32>,
    t: u64,
}

// SAFETY: the codec is only ever used from the one thread that holds the decoder at a time.
unsafe impl Send for PhoneAac {}
unsafe impl Sync for PhoneAac {}

fn stereo(rate: u32) -> AudioBuffer<f32> {
    AudioBuffer::new(AudioSpec::new(rate, Channels::Positioned(Position::FRONT_LEFT | Position::FRONT_RIGHT)), 4096)
}

fn failed(e: impl std::fmt::Display) -> Error {
    Error::Unsupported(Box::leak(format!("the phone's AAC decoder: {e}").into_boxed_str()))
}

impl PhoneAac {
    pub fn new(params: &AudioCodecParameters) -> Result<Self> {
        let rate = params.sample_rate.unwrap_or(44_100);
        let channels = params.channels.as_ref().map_or(2, Channels::count).max(1);
        let codec = MediaCodec::from_decoder_type(MIME).ok_or(Error::Unsupported("the phone has no AAC decoder"))?;
        let mut f = MediaFormat::new();
        f.set_str("mime", MIME);
        f.set_i32("sample-rate", rate as i32);
        f.set_i32("channel-count", channels as i32);
        if let Some(asc) = params.extra_data.as_deref() {
            f.set_buffer("csd-0", asc);
        }
        codec.configure(&f, None, MediaCodecDirection::Decoder).map_err(failed)?;
        codec.start().map_err(failed)?;
        Ok(Self { codec, params: params.clone(), rate, channels, out: stereo(rate), t: 0 })
    }

    /// Takes what the codec has ready into `out`, waiting `wait` for the first of it.
    fn drain(&mut self, mut wait: Duration) -> Result<bool> {
        loop {
            match self.codec.dequeue_output_buffer(wait).map_err(failed)? {
                DequeuedOutputBufferInfoResult::Buffer(b) => {
                    let info = *b.info();
                    let bytes = b.buffer();
                    let start = info.offset().max(0) as usize;
                    let end = (start + info.size().max(0) as usize).min(bytes.len());
                    let samples = bytes[start..end].as_chunks::<2>().0;
                    let frames = samples.len() / self.channels;
                    self.out.grow_capacity(self.out.frames() + frames);
                    for f in samples.chunks_exact(self.channels) {
                        let s = |b: &[u8; 2]| f32::from(i16::from_le_bytes(*b)) / 32768.0;
                        let l = s(&f[0]);
                        let r = f.get(1).map_or(l, s);
                        self.out.render(Some(1), &[l, r]);
                    }
                    let last = info.flags() & END != 0;
                    self.codec.release_output_buffer(b, false).map_err(failed)?;
                    if last {
                        return Ok(true);
                    }
                }
                DequeuedOutputBufferInfoResult::OutputFormatChanged => {
                    let f = self.codec.output_format();
                    self.channels = f.i32("channel-count").map_or(self.channels, |c| c.max(1) as usize);
                    let rate = f.i32("sample-rate").map_or(self.rate, |r| r as u32);
                    if rate != self.rate && self.out.frames() == 0 {
                        self.rate = rate;
                        self.out = stereo(rate);
                    }
                }
                DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
                DequeuedOutputBufferInfoResult::TryAgainLater => return Ok(false),
            }
            wait = Duration::ZERO;
        }
    }
}

impl AudioDecoder for PhoneAac {
    fn reset(&mut self) {
        let _ = self.codec.flush();
        self.out.clear();
    }

    fn codec_info(&self) -> &CodecInfo {
        &INFO
    }

    fn codec_params(&self) -> &AudioCodecParameters {
        &self.params
    }

    fn decode_ref(&mut self, packet: &PacketRef<'_>) -> Result<GenericAudioBufferRef<'_>> {
        self.out.clear();
        let data = packet.data;
        loop {
            match self.codec.dequeue_input_buffer(Duration::from_millis(20)).map_err(failed)? {
                DequeuedInputBufferResult::Buffer(mut b) => {
                    let room = b.buffer_mut();
                    let n = data.len().min(room.len());
                    for (to, from) in room.iter_mut().zip(&data[..n]) {
                        to.write(*from);
                    }
                    self.codec.queue_input_buffer(b, 0, n, self.t, 0).map_err(failed)?;
                    self.t += 1;
                    break;
                }
                // No room until some sound is taken out.
                DequeuedInputBufferResult::TryAgainLater => {
                    self.drain(Duration::from_millis(5))?;
                }
            }
        }
        self.drain(Duration::from_millis(5))?;
        Ok((&self.out).into())
    }

    fn finalize(&mut self) -> FinalizeResult {
        let _ = self.codec.stop();
        FinalizeResult::default()
    }

    fn last_decoded(&self) -> GenericAudioBufferRef<'_> {
        (&self.out).into()
    }
}
