//! Looks kept as files: a scene's layers, blends and effects with their automation, written as JSON so a look
//! made at one gig opens at the next.

use serde_json::{Value, json};

use super::comp::{Blend, Layer, Place, Scene, Source, Words};
use super::fx::{Auto, Effect, Kind, Shape};
use super::viz;
use crate::lights::Part;

fn part_name(p: Part) -> &'static str {
    match p {
        Part::Groove => "groove",
        Part::Build => "build",
        Part::Drop => "drop",
        Part::Break => "break",
    }
}

fn part_of(s: &str) -> Option<Part> {
    [Part::Groove, Part::Build, Part::Drop, Part::Break].into_iter().find(|p| part_name(*p) == s)
}

fn effect_json(e: &Effect) -> Value {
    let autos: Vec<Value> = e
        .autos
        .iter()
        .map(|a| {
            json!({"param": a.param, "shape": a.shape.name(), "beats": a.beats, "depth": a.depth,
                   "only": a.only.map(part_name)})
        })
        .collect();
    json!({"kind": e.kind.name(), "on": e.on, "params": e.params, "autos": autos})
}

fn effect_of(v: &Value) -> Option<Effect> {
    let mut e = Effect::new(Kind::of(v["kind"].as_str()?)?);
    e.on = v["on"].as_bool().unwrap_or(true);
    for (p, x) in e.params.iter_mut().zip(v["params"].as_array().into_iter().flatten()) {
        *p = x.as_f64().unwrap_or(0.0).clamp(0.0, 1.0) as f32;
    }
    for a in v["autos"].as_array().into_iter().flatten() {
        e.autos.push(Auto {
            param: a["param"].as_u64().unwrap_or(0).min(3) as usize,
            shape: Shape::of(a["shape"].as_str().unwrap_or(""))?,
            beats: a["beats"].as_f64().unwrap_or(1.0) as f32,
            depth: a["depth"].as_f64().unwrap_or(0.0) as f32,
            only: a["only"].as_str().and_then(part_of),
        });
    }
    Some(e)
}

fn place_name(p: Place) -> &'static str {
    match p {
        Place::Top => "top",
        Place::Middle => "middle",
        Place::Foot => "foot",
    }
}

fn source_json(s: &Source) -> Value {
    match s {
        Source::Music => json!({"type": "music"}),
        Source::Clip { path, beats } => json!({"type": "clip", "path": path, "beats": beats}),
        Source::Visual(k) => json!({"type": "visual", "kind": k.name()}),
        Source::Colour(c) => json!({"type": "colour", "rgb": c}),
        Source::Words { what, place, size } => {
            let (what, text) = match what {
                Words::Song => ("song", ""),
                Words::Lyric => ("lyric", ""),
                Words::Own(t) => ("own", t.as_str()),
            };
            json!({"type": "words", "what": what, "text": text, "place": place_name(*place), "size": size})
        }
    }
}

fn source_of(v: &Value) -> Option<Source> {
    Some(match v["type"].as_str()? {
        "music" => Source::Music,
        "clip" => Source::Clip { path: v["path"].as_str()?.into(), beats: v["beats"].as_f64().map(|b| b as f32) },
        "visual" => Source::Visual(viz::Kind::of(v["kind"].as_str()?)?),
        "colour" => {
            let c = v["rgb"].as_array()?;
            let at = |i: usize| c.get(i).and_then(Value::as_u64).unwrap_or(0).min(255) as u8;
            Source::Colour([at(0), at(1), at(2)])
        }
        "words" => {
            let what = match v["what"].as_str()? {
                "song" => Words::Song,
                "lyric" => Words::Lyric,
                _ => Words::Own(v["text"].as_str().unwrap_or("").into()),
            };
            let place = match v["place"].as_str() {
                Some("top") => Place::Top,
                Some("middle") => Place::Middle,
                _ => Place::Foot,
            };
            Source::Words { what, place, size: v["size"].as_f64().unwrap_or(0.1) as f32 }
        }
        _ => return None,
    })
}

pub fn to_json(s: &Scene) -> Value {
    let layers: Vec<Value> = s
        .layers
        .iter()
        .map(|l| {
            json!({"source": source_json(&l.source), "blend": l.blend.name(), "opacity": l.opacity, "on": l.on,
                   "fx": l.fx.iter().map(effect_json).collect::<Vec<_>>()})
        })
        .collect();
    json!({"name": s.name, "layers": layers, "fx": s.fx.iter().map(effect_json).collect::<Vec<_>>()})
}

/// The scene in `v`; layers and effects it cannot read are left out rather than failing the whole look.
pub fn of_json(v: &Value) -> Option<Scene> {
    let fx = |v: &Value| v.as_array().into_iter().flatten().filter_map(effect_of).collect::<Vec<_>>();
    let layers = v["layers"]
        .as_array()?
        .iter()
        .filter_map(|l| {
            Some(Layer {
                source: source_of(&l["source"])?,
                blend: Blend::of(l["blend"].as_str().unwrap_or("")).unwrap_or(Blend::Normal),
                opacity: l["opacity"].as_f64().unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                on: l["on"].as_bool().unwrap_or(true),
                fx: fx(&l["fx"]),
            })
        })
        .collect();
    Some(Scene { name: v["name"].as_str().unwrap_or("Look").into(), layers, fx: fx(&v["fx"]) })
}

/// Where looks are kept.
pub fn dir() -> Option<std::path::PathBuf> {
    crate::store::dir().map(|d| d.join("screens").join("looks"))
}

fn file_name(name: &str) -> String {
    let n: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
    format!("{}.json", n.trim())
}

pub fn save_in(dir: &std::path::Path, s: &Scene) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let text = serde_json::to_string_pretty(&to_json(s)).map_err(std::io::Error::other)?;
    std::fs::write(dir.join(file_name(&s.name)), text)
}

/// Every look kept in `dir`, by name.
pub fn all_in(dir: &std::path::Path) -> Vec<Scene> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Scene> = read
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .filter_map(|v: Value| of_json(&v))
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The looks that come with the app, one per kind of night.
pub fn built_in() -> Vec<Scene> {
    let vis = |k| Layer::new(Source::Visual(k));
    let auto = |param, shape, beats, depth| Auto { param, shape, beats, depth, only: None };
    let with = |kind, autos: Vec<Auto>| Effect { autos, ..Effect::new(kind) };
    let song = Layer::new(Source::Words { what: Words::Song, place: Place::Foot, size: 0.07 });
    vec![
        Scene::default(),
        Scene {
            name: "Videos with title".into(),
            layers: vec![Layer::new(Source::Music), song.clone()],
            fx: vec![with(Kind::Zoom, vec![auto(0, Shape::Hit, 1.0, 0.08)])],
        },
        Scene {
            name: "Club".into(),
            layers: vec![Layer::new(Source::Music), Layer { opacity: 0.6, ..vis(viz::Kind::Tunnel) }, song],
            fx: vec![
                with(Kind::RgbSplit, vec![auto(0, Shape::Hit, 1.0, 0.6)]),
                with(Kind::Strobe, vec![Auto { only: Some(Part::Drop), ..auto(1, Shape::Square, 1.0, 0.0) }]),
                Effect { on: true, params: [0.0, 0.0, 0.0, 0.0], ..with(Kind::Vignette, vec![]) },
            ],
        },
        Scene {
            name: "Visuals only".into(),
            layers: vec![vis(viz::Kind::Plasma), Layer { opacity: 0.8, ..vis(viz::Kind::Ring) }],
            fx: vec![with(Kind::Kaleido, vec![auto(1, Shape::Saw, 16.0, 0.5)])],
        },
        Scene {
            name: "Karaoke".into(),
            layers: vec![
                Layer::new(Source::Music),
                Layer::new(Source::Words { what: Words::Lyric, place: Place::Middle, size: 0.12 }),
            ],
            fx: vec![with(Kind::Brightness, vec![])],
        },
        Scene { name: "LED pulse".into(), layers: vec![vis(viz::Kind::Pulse), vis(viz::Kind::Spectrum)], fx: vec![] },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_look_comes_back_the_same_through_a_file() {
        for s in built_in() {
            assert_eq!(of_json(&to_json(&s)).as_ref(), Some(&s), "{}", s.name);
        }
    }

    #[test]
    fn a_saved_look_is_found_again_by_its_name() {
        let dir = std::env::temp_dir().join(format!("djsugar-looks-{}", std::process::id()));
        let mut s = built_in()[2].clone();
        s.name = "Friday / main room".into();
        save_in(&dir, &s).expect("saves");
        let all = all_in(&dir);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(all, vec![s]);
    }

    #[test]
    fn an_unknown_effect_in_a_file_is_left_out_and_the_rest_kept() {
        let v = json!({"name": "x", "layers": [{"source": {"type": "music"}}],
                       "fx": [{"kind": "Wobble"}, {"kind": "Invert", "params": [0.5]}]});
        let s = of_json(&v).expect("reads");
        assert_eq!(s.fx.len(), 1);
        assert_eq!(s.fx[0].params[0], 0.5);
    }
}
