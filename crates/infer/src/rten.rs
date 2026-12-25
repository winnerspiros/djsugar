//! The CPU everywhere: rten, in pure Rust, runs a model's `.rten` file (or an ONNX one under that name).

use std::path::Path;

use rten::{Model, ValueView};

use crate::{Backend, Kind, Session, Spec};

#[derive(Debug)]
pub struct Rten;

/// A model in rten.
pub struct RtenSession(Model);

impl std::fmt::Debug for RtenSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RtenSession")
    }
}

impl Backend for Rten {
    fn kind(&self) -> Kind {
        Kind::Rten
    }

    fn open(&self, spec: &Spec, dir: &Path) -> Result<Box<dyn Session>, String> {
        let path = dir.join(Kind::Rten.file(&spec.name));
        let fault = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        // Read whole, so the format is told by the contents rather than the name.
        let model = Model::load(std::fs::read(&path).map_err(|e| fault(&e))?).map_err(|e| fault(&e))?;
        if model.input_ids().len() != spec.inputs.len() {
            return Err(format!("{} takes {} inputs, not {}", spec.name, model.input_ids().len(), spec.inputs.len()));
        }
        Ok(Box::new(RtenSession(model)))
    }
}

impl Session for RtenSession {
    fn run(&self, inputs: &[(&[usize], &[f32])]) -> Result<Vec<Vec<f32>>, String> {
        let ids = self.0.input_ids();
        if ids.len() != inputs.len() {
            return Err(format!("the model takes {} inputs, not {}", ids.len(), inputs.len()));
        }
        let values = ids
            .iter()
            .zip(inputs)
            .map(|(&id, &(shape, data))| {
                Ok((id, ValueView::from_shape(shape, data).map_err(|e| e.to_string())?.into()))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let out = self.0.run(values, self.0.output_ids(), None).map_err(|e| e.to_string())?;
        // An output of another type (a classifier's int64 label) comes back empty; the float ones are read.
        let floats: Vec<Vec<f32>> =
            out.into_iter().map(|v| v.into_tensor::<f32>().map(|t| t.into_data()).unwrap_or_default()).collect();
        if floats.iter().all(Vec::is_empty) { Err("no output is f32".to_owned()) } else { Ok(floats) }
    }

    fn kind(&self) -> Kind {
        Kind::Rten
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Protocol buffer field `field` of wire type `wire`.
    fn key(out: &mut Vec<u8>, field: u64, wire: u64) {
        varint(out, field << 3 | wire);
    }

    fn varint(out: &mut Vec<u8>, mut v: u64) {
        while v >= 0x80 {
            out.push(v as u8 | 0x80);
            v >>= 7;
        }
        out.push(v as u8);
    }

    fn int(out: &mut Vec<u8>, field: u64, v: u64) {
        key(out, field, 0);
        varint(out, v);
    }

    fn bytes(out: &mut Vec<u8>, field: u64, b: &[u8]) {
        key(out, field, 2);
        varint(out, b.len() as u64);
        out.extend_from_slice(b);
    }

    /// An ONNX value of floats shaped `[1, n]`.
    fn value(name: &str, n: u64) -> Vec<u8> {
        let dim = |v| {
            let mut d = Vec::new();
            int(&mut d, 1, v);
            d
        };
        let mut shape = Vec::new();
        bytes(&mut shape, 1, &dim(1));
        bytes(&mut shape, 1, &dim(n));
        let mut tensor = Vec::new();
        int(&mut tensor, 1, 1);
        bytes(&mut tensor, 2, &shape);
        let mut ty = Vec::new();
        bytes(&mut ty, 1, &tensor);
        let mut v = Vec::new();
        bytes(&mut v, 1, name.as_bytes());
        bytes(&mut v, 2, &ty);
        v
    }

    /// An ONNX model of one `Neg` from `x` to `y`, written out field by field.
    fn negate(n: u64) -> Vec<u8> {
        let mut node = Vec::new();
        bytes(&mut node, 1, b"x");
        bytes(&mut node, 2, b"y");
        bytes(&mut node, 4, b"Neg");
        let mut graph = Vec::new();
        bytes(&mut graph, 1, &node);
        bytes(&mut graph, 2, b"g");
        bytes(&mut graph, 11, &value("x", n));
        bytes(&mut graph, 12, &value("y", n));
        let mut opset = Vec::new();
        int(&mut opset, 2, 13);
        let mut model = Vec::new();
        int(&mut model, 1, 8);
        bytes(&mut model, 7, &graph);
        bytes(&mut model, 8, &opset);
        model
    }

    #[test]
    fn a_model_runs_on_the_cpu() {
        let dir = std::env::temp_dir().join(format!("djsugar-infer-rten-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("neg.rten"), negate(3)).unwrap();
        let spec = Spec { name: "neg".into(), inputs: vec![vec![1, 3]] };
        let s = Rten.open(&spec, &dir).unwrap();
        assert_eq!(s.kind(), Kind::Rten);
        assert_eq!(s.run(&[(&[1, 3], &[1.0, -2.0, 0.5])]).unwrap(), [vec![-1.0, 2.0, -0.5]]);
        assert!(s.run(&[]).is_err());
        let two = Spec { name: "neg".into(), inputs: vec![vec![1, 3], vec![1]] };
        assert!(Rten.open(&two, &dir).is_err());
        assert!(Rten.open(&Spec { name: "gone".into(), inputs: vec![] }, &dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
