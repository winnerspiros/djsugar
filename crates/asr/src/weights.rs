//! Where the numbers come from: the published safetensors checkpoints (read
//! one tensor at a time, so a 4 GB file never sits in memory whole), or our
//! own packed file, which holds the weights already quantized and loads with
//! one read per tensor and no arithmetic.

use crate::linear::Linear;
use crate::quant;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"DJSQASR4";

fn fault(what: impl std::fmt::Display) -> String {
    what.to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dtype {
    Bf16,
    F16,
    F32,
}

#[derive(Debug)]
struct Entry {
    file: usize,
    dtype: Dtype,
    shape: Vec<usize>,
    start: u64,
    len: u64,
}

/// A checkpoint as Hugging Face publishes it, one or more shards.
#[derive(Debug)]
pub struct SafeTensors {
    files: Vec<PathBuf>,
    entries: HashMap<String, Entry>,
}

impl SafeTensors {
    pub fn open(dir: &Path) -> Result<Self, String> {
        let index = dir.join("model.safetensors.index.json");
        let mut files: Vec<PathBuf> = if index.exists() {
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&index).map_err(fault)?).map_err(fault)?;
            let mut f: Vec<PathBuf> = v["weight_map"]
                .as_object()
                .ok_or("index without a weight map")?
                .values()
                .filter_map(|s| s.as_str().map(|s| dir.join(s)))
                .collect();
            f.sort();
            f.dedup();
            f
        } else {
            vec![dir.join("model.safetensors")]
        };
        files.retain(|f| f.exists());
        if files.is_empty() {
            return Err(format!("no safetensors in {}", dir.display()));
        }
        let mut entries = HashMap::new();
        for (i, path) in files.iter().enumerate() {
            let mut f = File::open(path).map_err(fault)?;
            let mut n = [0u8; 8];
            f.read_exact(&mut n).map_err(fault)?;
            let n = u64::from_le_bytes(n);
            if n > 100 << 20 {
                return Err(format!("{}: header too large", path.display()));
            }
            let mut head = vec![0u8; n as usize];
            f.read_exact(&mut head).map_err(fault)?;
            let head: serde_json::Map<String, serde_json::Value> = serde_json::from_slice(&head).map_err(fault)?;
            for (name, t) in head {
                if name == "__metadata__" {
                    continue;
                }
                let dtype = match t["dtype"].as_str() {
                    Some("BF16") => Dtype::Bf16,
                    Some("F16") => Dtype::F16,
                    Some("F32") => Dtype::F32,
                    other => return Err(format!("{name}: unsupported dtype {other:?}")),
                };
                let shape = t["shape"]
                    .as_array()
                    .ok_or("shape")?
                    .iter()
                    .filter_map(|d| d.as_u64())
                    .map(|d| d as usize)
                    .collect();
                let off = t["data_offsets"].as_array().ok_or("offsets")?;
                let (a, b) = (off[0].as_u64().ok_or("offset")?, off[1].as_u64().ok_or("offset")?);
                entries.insert(name, Entry { file: i, dtype, shape, start: 8 + n + a, len: b - a });
            }
        }
        Ok(SafeTensors { files, entries })
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn shape(&self, name: &str) -> Option<&[usize]> {
        self.entries.get(name).map(|e| e.shape.as_slice())
    }

    fn raw(&self, name: &str) -> Result<(Dtype, Vec<u8>), String> {
        let e = self.entries.get(name).ok_or_else(|| format!("missing tensor {name}"))?;
        let mut f = File::open(&self.files[e.file]).map_err(fault)?;
        f.seek(SeekFrom::Start(e.start)).map_err(fault)?;
        let mut raw = vec![0u8; e.len as usize];
        f.read_exact(&mut raw).map_err(fault)?;
        Ok((e.dtype, raw))
    }

    /// Whether two tensors hold the same numbers (a tied head saved twice).
    pub fn same(&self, a: &str, b: &str) -> Result<bool, String> {
        let (ea, eb) = (self.entries.get(a), self.entries.get(b));
        let alike = ea.zip(eb).is_some_and(|(x, y)| x.dtype == y.dtype && x.shape == y.shape);
        Ok(alike && self.raw(a)? == self.raw(b)?)
    }

    pub fn read(&self, name: &str) -> Result<Vec<f32>, String> {
        let (dtype, raw) = self.raw(name)?;
        Ok(match dtype {
            Dtype::Bf16 => raw.as_chunks::<2>().0.iter().map(|&b| half::bf16::from_le_bytes(b).to_f32()).collect(),
            Dtype::F16 => raw.as_chunks::<2>().0.iter().map(|&b| half::f16::from_le_bytes(b).to_f32()).collect(),
            Dtype::F32 => raw.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect(),
        })
    }
}

/// Where a model's layers are read from while it is built.
pub enum Source {
    /// The published checkpoint, quantized as it is read and written out
    /// to `pack`; `bits` says how finely each layer is kept, by name.
    Checkpoint { dir: PathBuf, st: SafeTensors, pack: BufWriter<File>, bits: Bits },
    /// A file this crate packed.
    Packed { file: File, index: HashMap<String, (u64, u64)> },
}

/// Bits a layer's weights are kept at, by its name (4 to 8).
pub type Bits = Box<dyn Fn(&str) -> u8 + Send + Sync>;

/// An embedding table, read a row at a time: from memory, or straight from
/// the packed file (only the rows of the tokens at hand are ever needed).
pub enum Table {
    Memory(Linear),
    File { file: std::sync::Mutex<File>, at: u64, inp: usize, bits: u8, scale: Vec<f32> },
}

impl std::fmt::Debug for Table {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Table::Memory(l) => write!(f, "Table({l:?})"),
            Table::File { inp, bits, scale, .. } => write!(f, "Table({}x{inp}, {bits} bits, on disk)", scale.len()),
        }
    }
}

impl Table {
    /// Row `r`, dequantized into `into`.
    pub fn row(&self, r: usize, into: &mut [f32]) {
        match self {
            Table::Memory(l) => l.row(r, into),
            Table::File { file, at, inp, bits, scale } => {
                let n = quant::size(*inp, *bits);
                let mut raw = vec![0u8; n];
                let mut q = vec![0i8; *inp];
                let read = file.lock().map_err(fault).and_then(|mut f| {
                    f.seek(SeekFrom::Start(at + (r * n) as u64)).map_err(fault)?;
                    f.read_exact(&mut raw).map_err(fault)
                });
                if read.is_err() {
                    into.fill(0.0);
                    return;
                }
                quant::unpack(&raw, *bits, &mut q);
                let s = scale[r];
                for (d, &v) in into.iter_mut().zip(&q) {
                    *d = f32::from(v) * s;
                }
            }
        }
    }

    pub fn bytes(&self) -> usize {
        match self {
            Table::Memory(l) => l.bytes(),
            Table::File { scale, .. } => 4 * scale.len(),
        }
    }
}

impl std::fmt::Debug for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Source::Checkpoint { .. } => "Checkpoint",
            Source::Packed { .. } => "Packed",
        })
    }
}

impl Source {
    pub fn checkpoint(dir: &Path, pack_to: &Path, bits: Bits) -> Result<Self, String> {
        let st = SafeTensors::open(dir)?;
        let mut pack = BufWriter::with_capacity(1 << 20, File::create(pack_to).map_err(fault)?);
        pack.write_all(MAGIC).map_err(fault)?;
        Ok(Source::Checkpoint { dir: dir.to_owned(), st, pack, bits })
    }

    pub fn packed(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(fault)?;
        let total = file.metadata().map_err(fault)?.len();
        let mut magic = [0u8; 8];
        file.read_exact(&mut magic).map_err(fault)?;
        if &magic != MAGIC {
            return Err(format!("{}: not a packed model", path.display()));
        }
        // Records: u16 name length, name, u64 payload length, payload.
        let mut index = HashMap::new();
        let mut at = 8u64;
        let mut f = std::io::BufReader::new(&mut file);
        while at < total {
            let mut n = [0u8; 2];
            f.read_exact(&mut n).map_err(fault)?;
            let mut name = vec![0u8; u16::from_le_bytes(n) as usize];
            f.read_exact(&mut name).map_err(fault)?;
            let mut len = [0u8; 8];
            f.read_exact(&mut len).map_err(fault)?;
            let len = u64::from_le_bytes(len);
            at += 2 + name.len() as u64 + 8;
            index.insert(String::from_utf8(name).map_err(fault)?, (at, len));
            at += len;
            f.seek_relative(len as i64).map_err(fault)?;
        }
        if at != total {
            return Err(format!("{}: truncated", path.display()));
        }
        Ok(Source::Packed { file, index })
    }

    /// Finish writing the pack, if this is a checkpoint being packed.
    pub fn finish(self) -> Result<(), String> {
        if let Source::Checkpoint { pack: mut w, .. } = self {
            w.flush().map_err(fault)?;
            w.get_ref().sync_all().map_err(fault)?;
        }
        Ok(())
    }

    /// One of the checkpoint's other files (config, tokenizer), which a
    /// packed file carries too.
    pub fn file(&mut self, name: &str) -> Result<Vec<u8>, String> {
        match self {
            Source::Checkpoint { dir, pack, .. } => {
                let data = std::fs::read(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
                Self::write(pack, &format!("file:{name}"), &[&data])?;
                Ok(data)
            }
            Source::Packed { .. } => self.record(&format!("file:{name}")),
        }
    }

    /// Whether the checkpoint holds `a` and `b` as the same numbers; a packed
    /// file never holds both.
    pub fn same(&self, a: &str, b: &str) -> Result<bool, String> {
        match self {
            Source::Checkpoint { st, .. } => st.same(&format!("{a}.weight"), &format!("{b}.weight")),
            Source::Packed { .. } => Ok(false),
        }
    }

    /// Whether this is a packed model file.
    pub fn is_packed(&self) -> bool {
        matches!(self, Source::Packed { .. })
    }

    pub fn has(&self, name: &str) -> bool {
        match self {
            Source::Checkpoint { st, .. } => st.has(name),
            Source::Packed { index, .. } => index.contains_key(name),
        }
    }

    fn record(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let Source::Packed { file, index } = self else { unreachable!() };
        let &(at, len) = index.get(name).ok_or_else(|| format!("packed model lacks {name}"))?;
        file.seek(SeekFrom::Start(at)).map_err(fault)?;
        let mut v = vec![0u8; len as usize];
        file.read_exact(&mut v).map_err(fault)?;
        Ok(v)
    }

    fn write(w: &mut BufWriter<File>, name: &str, parts: &[&[u8]]) -> Result<(), String> {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        w.write_all(&(name.len() as u16).to_le_bytes()).map_err(fault)?;
        w.write_all(name.as_bytes()).map_err(fault)?;
        w.write_all(&(len as u64).to_le_bytes()).map_err(fault)?;
        for p in parts {
            w.write_all(p).map_err(fault)?;
        }
        Ok(())
    }

    /// A plain vector (norms, biases, small convolutions), kept as f32.
    pub fn vector(&mut self, name: &str) -> Result<Vec<f32>, String> {
        match self {
            Source::Checkpoint { st, pack, .. } => {
                let v = st.read(name)?;
                let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
                Self::write(pack, name, &[&bytes])?;
                Ok(v)
            }
            Source::Packed { .. } => {
                let raw = self.record(name)?;
                Ok(raw.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect())
            }
        }
    }

    /// `name.weight` as a quantized `[out][inp]` layer, with `name.bias` if
    /// the checkpoint has one. A weight of any rank is read as
    /// `[shape[0]][rest]` (convolutions).
    pub fn linear(&mut self, name: &str) -> Result<Linear, String> {
        match self {
            Source::Checkpoint { .. } => self.quantize(name),
            Source::Packed { .. } => {
                let raw = self.record(name)?;
                let (out, inp, bits, has_bias) = head(&raw);
                let qn = quant::size(out * inp, bits);
                let want = HEAD + qn + 4 * out + if has_bias { 4 * out } else { 0 };
                if raw.len() != want {
                    return Err(format!("packed {name}: {} bytes, wanted {want}", raw.len()));
                }
                let mut q = vec![0i8; out * inp];
                quant::unpack(&raw[HEAD..HEAD + qn], bits, &mut q);
                let floats = |from: usize| -> Vec<f32> {
                    raw[from..from + 4 * out].as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect()
                };
                let scale = floats(HEAD + qn);
                let bias = has_bias.then(|| floats(HEAD + qn + 4 * out));
                Ok(Linear::from_parts(out, inp, q, scale, bias))
            }
        }
    }

    /// `name.weight` as an embedding table: from a packed file, left there.
    pub fn table(&mut self, name: &str) -> Result<Table, String> {
        let Source::Packed { file, index } = self else { return self.linear(name).map(Table::Memory) };
        let &(at, len) = index.get(name).ok_or_else(|| format!("packed model lacks {name}"))?;
        let mut h = [0u8; HEAD];
        file.seek(SeekFrom::Start(at)).map_err(fault)?;
        file.read_exact(&mut h).map_err(fault)?;
        let (out, inp, bits, has_bias) = head(&h);
        let qn = quant::size(out * inp, bits);
        if has_bias || len != (HEAD + qn + 4 * out) as u64 {
            return Err(format!("packed {name}: not an embedding table"));
        }
        let mut s = vec![0u8; 4 * out];
        file.seek(SeekFrom::Start(at + (HEAD + qn) as u64)).map_err(fault)?;
        file.read_exact(&mut s).map_err(fault)?;
        let scale = s.as_chunks::<4>().0.iter().map(|&b| f32::from_le_bytes(b)).collect();
        let file = std::sync::Mutex::new(file.try_clone().map_err(fault)?);
        Ok(Table::File { file, at: at + HEAD as u64, inp, bits, scale })
    }

    fn quantize(&mut self, name: &str) -> Result<Linear, String> {
        let Source::Checkpoint { st, pack, bits, .. } = self else { unreachable!() };
        let (wn, bn) = (format!("{name}.weight"), format!("{name}.bias"));
        let shape = st.shape(&wn).ok_or_else(|| format!("missing tensor {wn}"))?.to_vec();
        let out = shape[0];
        let inp: usize = shape[1..].iter().product();
        let w = st.read(&wn)?;
        let bias = if st.has(&bn) { Some(st.read(&bn)?) } else { None };
        // Fewer than 8 bits pack eight values at a time.
        let b = if inp.is_multiple_of(8) { bits(name).clamp(4, 8) } else { 8 };
        let l = Linear::quantized(&w, out, inp, bias, b);
        let (q, scale, bias) = l.parts();
        let head: Vec<u8> = [out as u64, inp as u64, u64::from(bias.is_some()) | (u64::from(b) << 8)]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let q = quant::pack(q, b);
        let s: Vec<u8> = scale.iter().flat_map(|v| v.to_le_bytes()).collect();
        let bb: Vec<u8> = bias.unwrap_or(&[]).iter().flat_map(|v| v.to_le_bytes()).collect();
        Self::write(pack, name, &[&head, &q, &s, &bb])?;
        Ok(l)
    }
}

/// A packed layer's header: out, inp, then bias flag and bits in one word.
const HEAD: usize = 24;

fn head(raw: &[u8]) -> (usize, usize, u8, bool) {
    let word = |i: usize| u64::from_le_bytes(raw[i * 8..i * 8 + 8].try_into().unwrap_or([0; 8]));
    let flags = word(2);
    (word(0) as usize, word(1) as usize, ((flags >> 8) & 0xFF) as u8, flags & 1 == 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A checkpoint folder holding `tensors` (name, bf16 values) in one safetensors file.
    fn checkpoint(tensors: &[(&str, &[f32])]) -> PathBuf {
        let mut head = serde_json::Map::new();
        let mut data = Vec::new();
        for (name, v) in tensors {
            let start = data.len();
            data.extend(v.iter().flat_map(|x| half::bf16::from_f32(*x).to_le_bytes()));
            head.insert(
                (*name).into(),
                serde_json::json!({"dtype": "BF16", "shape": [v.len()], "data_offsets": [start, data.len()]}),
            );
        }
        let head = serde_json::to_vec(&head).unwrap();
        let dir = std::env::temp_dir().join(format!("djsugar-asr-same-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = (head.len() as u64).to_le_bytes().to_vec();
        file.extend(head);
        file.extend(data);
        std::fs::write(dir.join("model.safetensors"), file).unwrap();
        dir
    }

    #[test]
    fn knows_a_head_saved_twice() {
        let dir = checkpoint(&[
            ("e.weight", &[1.0, 2.0]),
            ("h.weight", &[1.0, 2.0]),
            ("o.weight", &[1.0, 3.0]),
            ("s.weight", &[1.0]),
        ]);
        let src = Source::checkpoint(&dir, &dir.join("packed.bin"), Box::new(|_| 8)).unwrap();
        assert!(src.same("e", "h").unwrap());
        assert!(!src.same("e", "o").unwrap());
        assert!(!src.same("e", "s").unwrap());
        assert!(!src.same("e", "missing").unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
