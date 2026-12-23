//! The WGSL shared with wgpu, as Blade takes it: Blade binds resources and fetches vertices by name, so the
//! numbers wgpu needs are taken out.

/// `source` without its `@group` and `@binding` numbers, and without the `@location` numbers of the fields of
/// `input`, the struct each instance is fetched into.
pub(crate) fn by_name(source: &str, input: &str) -> String {
    let opening = format!("struct {input} {{");
    let mut out = String::with_capacity(source.len());
    let mut in_input = false;
    for line in source.lines() {
        let mut line = strip(line, "@group(");
        line = strip(&line, "@binding(");
        if in_input {
            line = strip(&line, "@location(");
            in_input = !line.trim_start().starts_with('}');
        } else if line.trim_start().starts_with(&opening) {
            in_input = true;
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

/// `line` without each `attribute` up to its closing parenthesis and the spaces after it.
fn strip(line: &str, attribute: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(attribute) {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let close = after.find(')').map_or(after.len(), |c| c + 1);
        rest = after[close..].trim_start_matches(' ');
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_go_and_the_rest_stays() {
        let wgsl = "struct Quad {\n    @location(0) rect: vec4<f32>,\n}\nstruct Out {\n    @location(0) local: vec2<f32>,\n}\n\
                    @group(0) @binding(7) var waves: texture_2d_array<f32>;\n";
        let want = "struct Quad {\n    rect: vec4<f32>,\n}\nstruct Out {\n    @location(0) local: vec2<f32>,\n}\n\
                    var waves: texture_2d_array<f32>;\n";
        assert_eq!(by_name(wgsl, "Quad"), want);
    }

    #[test]
    fn every_shader_loses_its_numbers() {
        for (source, input) in [
            (include_str!("../quad.wgsl"), "Quad"),
            (include_str!("../glyph.wgsl"), "Glyph"),
            (include_str!("../pic.wgsl"), "Pic"),
            (include_str!("../glass.wgsl"), "Pane"),
        ] {
            let out = by_name(source, input);
            assert!(!out.contains("@group") && !out.contains("@binding"));
            let fields = out.split(&format!("struct {input} {{")).nth(1).and_then(|s| s.split('}').next());
            assert!(fields.is_some_and(|f| !f.contains("@location")), "{input}");
        }
    }
}
