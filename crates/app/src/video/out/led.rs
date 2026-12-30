//! A picture sent to an LED matrix: read in the order its pixels are wired, held under its brightness cap with
//! a gamma so dim colours stay dim, then cut into DDP or Art-Net packets.

use super::Frame;
use super::screen::Wiring;

/// DDP's port, as pixel controllers listen on.
pub const DDP_PORT: u16 = 4048;
/// Pixels a DDP packet carries (480 * 3 bytes keeps it under a 1500-byte network frame).
const DDP_PIXELS: usize = 480;
/// Pixels a DMX universe carries.
const UNIVERSE_PIXELS: usize = 170;

/// Where the `i`th wired pixel sits in a `w` by `h` grid.
pub fn place(i: u32, (w, h): (u32, u32), wiring: Wiring) -> (u32, u32) {
    let run = if wiring.columns { h } else { w };
    let (along, which) = (i % run, i / run);
    let along = if wiring.snake && which % 2 == 1 { run - 1 - along } else { along };
    let (mut x, mut y) = if wiring.columns { (which, along) } else { (along, which) };
    if wiring.from_right {
        x = w - 1 - x;
    }
    if wiring.from_foot {
        y = h - 1 - y;
    }
    (x, y)
}

/// The pixels in wired order as RGB into `out`, scaled by `brightness` through a 2.2 gamma.
pub fn wired(img: &Frame, wiring: Wiring, brightness: f32, out: &mut Vec<u8>) {
    out.clear();
    let k = brightness.clamp(0.0, 1.0);
    for i in 0..img.w * img.h {
        let (x, y) = place(i, (img.w, img.h), wiring);
        let c = img.get(x, y);
        out.extend(c[..3].iter().map(|&v| ((f32::from(v) / 255.0).powf(2.2) * k * 255.0).round() as u8));
    }
}

/// The DDP packets for `rgb`: version 1, RGB at 8 bits, to the controller's first display, pushed on the last.
pub fn ddp(rgb: &[u8], seq: u8, packets: &mut Vec<Vec<u8>>) {
    packets.clear();
    let chunks = rgb.chunks(DDP_PIXELS * 3);
    let n = chunks.len();
    for (k, chunk) in chunks.enumerate() {
        let offset = (k * DDP_PIXELS * 3) as u32;
        let last = k + 1 == n;
        let mut p = Vec::with_capacity(10 + chunk.len());
        p.push(0x40 | if last { 0x01 } else { 0 });
        p.push(seq & 0x0F);
        p.push(0x0B);
        p.push(0x01);
        p.extend(offset.to_be_bytes());
        p.extend((chunk.len() as u16).to_be_bytes());
        p.extend(chunk);
        packets.push(p);
    }
}

/// The Art-Net DMX packets for `rgb` from `universe` on, 170 pixels a universe.
pub fn artnet(rgb: &[u8], universe: u16, seq: u8, packets: &mut Vec<Vec<u8>>) {
    packets.clear();
    for (k, chunk) in rgb.chunks(UNIVERSE_PIXELS * 3).enumerate() {
        packets.push(djsugar_light::artnet::dmx(seq, universe + k as u16, chunk));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_snaked_matrix_runs_its_second_row_backwards() {
        let w = Wiring { snake: true, ..Wiring::default() };
        assert_eq!(place(0, (4, 2), w), (0, 0));
        assert_eq!(place(3, (4, 2), w), (3, 0));
        assert_eq!(place(4, (4, 2), w), (3, 1));
        assert_eq!(place(7, (4, 2), w), (0, 1));
    }

    #[test]
    fn a_matrix_wired_from_the_foot_right_starts_in_that_corner() {
        let w = Wiring { from_foot: true, from_right: true, ..Wiring::default() };
        assert_eq!(place(0, (4, 2), w), (3, 1));
    }

    #[test]
    fn column_wiring_runs_down_first() {
        let w = Wiring { columns: true, ..Wiring::default() };
        assert_eq!(place(1, (4, 2), w), (0, 1));
        assert_eq!(place(2, (4, 2), w), (1, 0));
    }

    #[test]
    fn every_wired_pixel_is_read_once() {
        let w = Wiring { snake: true, columns: true, from_foot: true, ..Wiring::default() };
        let mut seen = std::collections::HashSet::new();
        for i in 0..32 * 16 {
            assert!(seen.insert(place(i, (32, 16), w)));
        }
    }

    #[test]
    fn the_brightness_cap_holds_white_down_and_black_stays_black() {
        let mut img = Frame::new(2, 1);
        img.set(0, 0, [255, 255, 255, 255]);
        img.set(1, 0, [0, 0, 0, 255]);
        let mut out = vec![];
        wired(&img, Wiring::default(), 0.5, &mut out);
        assert_eq!(out, vec![128, 128, 128, 0, 0, 0]);
    }

    #[test]
    fn a_big_matrix_goes_in_several_ddp_packets_the_last_pushing() {
        let rgb = vec![7u8; 1000 * 3];
        let mut ps = vec![];
        ddp(&rgb, 3, &mut ps);
        assert_eq!(ps.len(), 3);
        assert_eq!(ps[0][0], 0x40);
        assert_eq!(ps[2][0], 0x41);
        assert_eq!(u32::from_be_bytes([ps[1][4], ps[1][5], ps[1][6], ps[1][7]]), 480 * 3);
        assert_eq!(ps.iter().map(|p| p.len() - 10).sum::<usize>(), 3000);
    }

    #[test]
    fn art_net_fills_one_universe_per_hundred_and_seventy_pixels() {
        let rgb = vec![1u8; 512 * 3];
        let mut ps = vec![];
        artnet(&rgb, 2, 0, &mut ps);
        assert_eq!(ps.len(), 4);
    }
}
