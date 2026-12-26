//! Draws the music videos' looks (each mix laid half way, and each hit at full) over two
//! frames, and writes each as PNG to the directory given, to judge them by eye:
//! `vj_shots <dir> [a.nv12 b.nv12 width height]`, the frames as raw NV12 (as
//! `ffmpeg -pix_fmt nv12 -f rawvideo` writes them); without them, two drawn ones.

use std::path::Path;

use sugar_ui::{Fonts, Painter, Renderer, VideoFrame, Vj};

const W: u32 = 1280;
const H: u32 = 720;

/// A drawn frame: a sky of `top` over ground of `foot`, a bright disc and dark bars, as NV12.
fn drawn(w: u32, h: u32, top: [f32; 3], foot: [f32; 3]) -> (Vec<u8>, Vec<u8>) {
    let (w, h) = (w as usize, h as usize);
    let mut rgb = vec![[0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            let mut c = [0, 1, 2].map(|k| top[k] + (foot[k] - top[k]) * t);
            let (dx, dy) = (x as f32 - w as f32 * 0.62, y as f32 - h as f32 * 0.4);
            if dx * dx + dy * dy < (h as f32 * 0.18).powi(2) {
                c = [0.95, 0.9, 0.8];
            }
            if (x / 40) % 6 == 0 && y > h / 2 {
                c = [0.05, 0.05, 0.06];
            }
            rgb[y * w + x] = c;
        }
    }
    let ycc = |c: [f32; 3]| {
        let y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        (16.0 + 219.0 * y, 128.0 + 224.0 * (c[2] - y) / 1.8556, 128.0 + 224.0 * (c[0] - y) / 1.5748)
    };
    let luma = rgb.iter().map(|&c| ycc(c).0.round() as u8).collect();
    let mut chroma = vec![0u8; w * h / 2];
    for y in 0..h / 2 {
        for x in 0..w / 2 {
            let (_, u, v) = ycc(rgb[y * 2 * w + x * 2]);
            chroma[y * w + x * 2] = u.round() as u8;
            chroma[y * w + x * 2 + 1] = v.round() as u8;
        }
    }
    (luma, chroma)
}

fn frame(w: u32, h: u32, (luma, chroma): (Vec<u8>, Vec<u8>)) -> VideoFrame {
    VideoFrame {
        width: w,
        height: h,
        luma,
        luma_stride: w,
        chroma,
        chroma_stride: w,
        sample: 1,
        fresh: true,
        ..Default::default()
    }
}

fn read(path: &str, w: u32, h: u32) -> (Vec<u8>, Vec<u8>) {
    let mut bytes = std::fs::read(path).expect("read the frame");
    let n = (w * h) as usize;
    let chroma = bytes.split_off(n);
    (bytes, chroma[..n / 2].to_vec())
}

fn save(r: &Renderer<'_>, path: &Path) {
    r.read(|p| {
        let mut rgba = Vec::with_capacity((p.width * p.height * 4) as usize);
        for row in p.bytes.chunks(p.stride).take(p.height as usize) {
            for px in row[..p.width as usize * 4].as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
        }
        let file = std::io::BufWriter::new(std::fs::File::create(path).expect("create png"));
        let mut enc = png::Encoder::new(file, p.width, p.height);
        enc.set_color(png::ColorType::Rgba);
        enc.write_header().and_then(|mut w| w.write_image_data(&rgba)).expect("write png");
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = Path::new(args.first().map_or("vj-shots", String::as_str)).to_path_buf();
    std::fs::create_dir_all(&out).expect("the directory");
    let (a, b, (fw, fh)) = if args.len() >= 5 {
        let (w, h) = (args[3].parse().expect("width"), args[4].parse().expect("height"));
        (read(&args[1], w, h), read(&args[2], w, h), (w, h))
    } else {
        let (w, h) = (640, 360);
        (drawn(w, h, [0.1, 0.35, 0.8], [0.6, 0.3, 0.15]), drawn(w, h, [0.8, 0.2, 0.4], [0.1, 0.5, 0.3]), (w, h))
    };
    let half = |mode| Vj { mode, amount: 0.5, ..Vj::default() };
    let alone = Vj { mode: sugar_ui::VJ_ALONE, ..Vj::default() };
    let looks = [
        ("plain", alone),
        ("fade", half(sugar_ui::VJ_FADE)),
        ("luma", half(sugar_ui::VJ_LUMA)),
        ("screen", half(sugar_ui::VJ_SCREEN)),
        ("wipe", half(sugar_ui::VJ_WIPE)),
        ("radial", half(sugar_ui::VJ_RADIAL)),
        ("bars", half(sugar_ui::VJ_BARS)),
        ("split", half(sugar_ui::VJ_SPLIT)),
        ("pip", half(sugar_ui::VJ_PIP)),
        ("filter-drain", Vj { drain: 0.6, ..alone }),
        ("echo-ghost", Vj { ghost: 1.0, ..alone }),
        ("drop-lift", Vj { lift: 1.0, ..alone }),
        ("roll-glitch", Vj { glitch: 0.6, seed: 2, ..alone }),
        ("kick-zoom", Vj { zoom: 0.5, shake: 0.3, seed: 1, ..alone }),
    ];
    let mut r = Renderer::offscreen(W, H).expect("an offscreen renderer");
    let mut p = Painter::new(Fonts::new(include_bytes!("../../../res/fonts/Inter.ttf")));
    for (name, vj) in looks {
        p.begin(1.0);
        p.videos[0] = Some(frame(fw, fh, a.clone()));
        p.videos[1] = Some(frame(fw, fh, b.clone()));
        assert!(p.video_vj([0, 1], [0.0, 0.0, W as f32, H as f32], 0.0, 0xffff_ffff, vj), "{name} drawn");
        r.render(&mut p, 0xff00_0000);
        save(&r, &out.join(format!("{name}.png")));
        println!("{name}");
    }
}
