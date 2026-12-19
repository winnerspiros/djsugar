#[derive(Debug)]
pub struct Track {
    pub rate: u32,
    pub frames: Box<[[f32; 2]]>,
}

impl Track {
    pub fn new(rate: u32, frames: Box<[[f32; 2]]>) -> Self {
        Self { rate, frames }
    }
}
