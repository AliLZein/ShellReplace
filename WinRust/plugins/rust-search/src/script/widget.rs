//! A `widget` block's result as its line in widgets.txt: a text as before, or a drawing the bar paints,
//! `#{ draw: [ #{ graph: [..] }, "34%", #{ meter: 47 }, #{ ring: 60 }, #{ battery: 72, charging: true }, #{ icon: "cloud" } ] }`
//! (the parts: `winrust_common::mods::parts`).

use super::Script;
use rhai::{Array, Dynamic, Map};
use winrust_common::mods::{MAX_WIDGET_CHARS, parts::{Icon, Part, encode}};

fn num(d: &Dynamic) -> Option<f64> {
    d.as_float().ok().or_else(|| d.as_int().ok().map(|i| i as f64))
}

/// One element of `draw`: a text, or a map with one of the part keys. Anything else is left out.
fn part(d: Dynamic) -> Option<Part> {
    let Some(m) = d.clone().try_cast::<Map>() else {
        return (!d.is_unit()).then(|| Part::Text(d.to_string()));
    };
    let get = |k: &str| m.get(k);
    if let Some(v) = get("graph") {
        return v.clone().try_cast::<Array>().map(|a| Part::graph(a.iter().filter_map(num)));
    }
    if let Some(v) = get("meter") {
        return num(v).map(Part::meter);
    }
    if let Some(v) = get("ring") {
        return num(v).map(Part::ring);
    }
    if let Some(v) = get("battery") {
        let charging = get("charging").and_then(|c| c.as_bool().ok()).unwrap_or(false);
        return num(v).map(|v| Part::battery(v, charging));
    }
    if let Some(v) = get("icon") {
        return Icon::from_name(&v.to_string()).map(Part::Icon);
    }
    get("text").map(|v| Part::Text(v.to_string()))
}

/// The line the bar shows for a widget's result `v`.
pub fn widget_line(v: Dynamic) -> String {
    if let Some(draw) = v.clone().try_cast::<Map>().and_then(|m| m.get("draw").cloned()).and_then(|d| d.try_cast::<Array>()) {
        let parts: Vec<Part> = draw.into_iter().filter_map(part).collect();
        return encode(&parts, MAX_WIDGET_CHARS);
    }
    Script::rows(v).into_iter().next().map(|r| r.0).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::mods::parts::decode;

    fn eval(src: &str) -> Dynamic {
        rhai::Engine::new().eval::<Dynamic>(src).unwrap()
    }

    #[test]
    fn a_draw_map_becomes_its_parts() {
        let line = widget_line(eval(r#"#{ draw: [ #{ graph: [10, 50.4, 200] }, "34%", #{ meter: 47 }, #{ ring: 60.0 }, #{ battery: 72, charging: true }, #{ icon: "cloud" }, #{ text: "t" } ] }"#));
        assert_eq!(decode(&line), Some(vec![Part::Graph(vec![10, 50, 100]), Part::Text("34%".into()), Part::Meter(47), Part::Ring(60), Part::Battery(72, true), Part::Icon(Icon::Cloud), Part::Text("t".into())]));
    }

    #[test]
    fn unknown_parts_are_left_out_and_text_stays_text() {
        let line = widget_line(eval(r#"#{ draw: [ #{ icon: "unicorn" }, #{ shape: 1 }, (), #{ meter: "x" }, "ok" ] }"#));
        assert_eq!(decode(&line), Some(vec![Part::Text("ok".into())]));
        assert_eq!(widget_line(eval(r#""CPU 5%""#)), "CPU 5%");
        assert_eq!(widget_line(eval(r#"#{ draw: [] }"#)), "");
    }
}
