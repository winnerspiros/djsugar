//! Places sung words: DJ Sugar's own CTC aligner ([`ctc`]) on the phone's NPU, LiteRT's GPU delegate or the CPU,
//! for the words [`route`] finds it can spell ([`roman`]).

pub mod ctc;
pub mod npu;
pub mod roman;
pub mod route;
