//! A mod widget drawn by the bar: the parts a `widget` block may return (`#{ draw: [...] }`) and their line in
//! widgets.txt. The bar draws them in its theme's colours; a mod picks shapes from this set, it never draws itself.
//!
//! A drawn widget's line starts with `\u{1}`, its parts separated by `\u{1F}`: `t<text>`, `g<v,v,..>`, `m<v>`, `r<v>`,
//! `b<v>` or `b<v>+` (charging), `i<name>`. A line without the mark is plain text, as widgets always were.

/// The mark that starts a drawn widget's line.
pub const MARK: char = '\u{1}';
const SEP: char = '\u{1F}';
/// At most this many parts in one widget.
pub const MAX_PARTS: usize = 8;
/// At most this many values in a graph.
pub const MAX_GRAPH: usize = 12;

/// The small icons a widget may show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon { Sun, Moon, Cloud, Partly, Rain, Snow, Fog, Storm, Up, Down, Dot, Clock }

const ICONS: [(Icon, &str); 12] = [
    (Icon::Sun, "sun"), (Icon::Moon, "moon"), (Icon::Cloud, "cloud"), (Icon::Partly, "partly"), (Icon::Rain, "rain"), (Icon::Snow, "snow"),
    (Icon::Fog, "fog"), (Icon::Storm, "storm"), (Icon::Up, "up"), (Icon::Down, "down"), (Icon::Dot, "dot"), (Icon::Clock, "clock"),
];

impl Icon {
    pub fn from_name(s: &str) -> Option<Icon> {
        ICONS.iter().find(|(_, n)| n.eq_ignore_ascii_case(s.trim())).map(|&(i, _)| i)
    }
    pub fn name(self) -> &'static str {
        ICONS.iter().find(|(i, _)| *i == self).map_or("", |&(_, n)| n)
    }
}

/// One piece of a drawn widget. Percentages are 0..=100.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// bars, oldest first, like the bar's own processor graph
    Graph(Vec<u8>),
    /// a level along a short track
    Meter(u8),
    /// progress round a ring
    Ring(u8),
    /// a battery with its charge; true = charging (a bolt)
    Battery(u8, bool),
    Icon(Icon),
}

fn pct(v: f64) -> u8 {
    if v.is_nan() { 0 } else { v.round().clamp(0.0, 100.0) as u8 }
}

impl Part {
    /// A graph from any numbers, clamped to 0..=100, the newest `MAX_GRAPH` kept.
    pub fn graph(values: impl IntoIterator<Item = f64>) -> Part {
        let v: Vec<u8> = values.into_iter().map(pct).collect();
        Part::Graph(v[v.len().saturating_sub(MAX_GRAPH)..].to_vec())
    }
    pub fn meter(v: f64) -> Part { Part::Meter(pct(v)) }
    pub fn ring(v: f64) -> Part { Part::Ring(pct(v)) }
    pub fn battery(v: f64, charging: bool) -> Part { Part::Battery(pct(v), charging) }
}

/// Text without the characters the line format uses, on one line.
fn clean(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).filter(|&c| c != MARK && c != SEP && !c.is_control()).collect()
}

/// The parts as one widgets.txt line, kept to the limits: `MAX_PARTS` parts, `max_text` characters of text in all,
/// empty texts and graphs left out. An empty string when nothing is left to draw.
pub fn encode(parts: &[Part], max_text: usize) -> String {
    let mut left = max_text;
    let mut out: Vec<String> = Vec::new();
    for p in parts {
        if out.len() == MAX_PARTS {
            break;
        }
        let s = match p {
            Part::Text(t) => {
                let t: String = clean(t).chars().take(left).collect();
                left -= t.chars().count();
                if t.trim().is_empty() { continue }
                format!("t{t}")
            }
            Part::Graph(v) if v.is_empty() => continue,
            Part::Graph(v) => format!("g{}", v.iter().take(MAX_GRAPH).map(|x| x.min(&100).to_string()).collect::<Vec<_>>().join(",")),
            Part::Meter(v) => format!("m{}", v.min(&100)),
            Part::Ring(v) => format!("r{}", v.min(&100)),
            Part::Battery(v, c) => format!("b{}{}", v.min(&100), if *c { "+" } else { "" }),
            Part::Icon(i) => format!("i{}", i.name()),
        };
        out.push(s);
    }
    if out.is_empty() { String::new() } else { format!("{MARK}{}", out.join(&SEP.to_string())) }
}

/// The parts of a drawn widget's line; None for a plain text line. Unknown or broken parts are skipped.
pub fn decode(line: &str) -> Option<Vec<Part>> {
    let body = line.strip_prefix(MARK)?;
    let num = |s: &str| s.trim().parse::<f64>().ok();
    let parts = body.split(SEP).filter_map(|p| {
        let mut ch = p.chars();
        let kind = ch.next()?;
        let rest = ch.as_str();
        match kind {
            't' if !rest.is_empty() => Some(Part::Text(rest.to_string())),
            'g' => Some(Part::graph(rest.split(',').filter_map(num))).filter(|g| *g != Part::Graph(vec![])),
            'm' => num(rest).map(Part::meter),
            'r' => num(rest).map(Part::ring),
            'b' => num(rest.trim_end_matches('+')).map(|v| Part::battery(v, rest.ends_with('+'))),
            'i' => Icon::from_name(rest).map(Part::Icon),
            _ => None,
        }
    });
    Some(parts.take(MAX_PARTS).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_go_through_a_line_and_back() {
        let parts = vec![Part::Graph(vec![0, 50, 100]), Part::Text("34%".into()), Part::Meter(47), Part::Ring(60), Part::Battery(72, true), Part::Battery(9, false), Part::Icon(Icon::Cloud)];
        let line = encode(&parts, 40);
        assert!(line.starts_with(MARK) && !line.contains('\n'));
        assert_eq!(decode(&line), Some(parts));
    }

    #[test]
    fn a_plain_line_is_not_drawn() {
        assert_eq!(decode("CPU 34%"), None);
    }

    #[test]
    fn limits_hold() {
        let long = Part::Text("x".repeat(30));
        let line = encode(&[long.clone(), long.clone(), Part::Meter(5)], 40);
        let back = decode(&line).unwrap();
        let text: usize = back.iter().map(|p| if let Part::Text(t) = p { t.chars().count() } else { 0 }).sum();
        assert_eq!(text, 40);
        assert_eq!(back.last(), Some(&Part::Meter(5)));
        assert_eq!(encode(&[Part::Text("  ".into()), Part::Graph(vec![])], 40), ""); // nothing to draw: an empty line
        let many = vec![Part::Icon(Icon::Dot); 20];
        assert_eq!(decode(&encode(&many, 40)).unwrap().len(), MAX_PARTS);
        assert_eq!(Part::graph((0..30).map(|v| v as f64)), Part::Graph((18..30).collect()));
    }

    #[test]
    fn values_are_clamped_and_text_cleaned() {
        assert_eq!(Part::meter(140.0), Part::Meter(100));
        assert_eq!(Part::ring(-3.0), Part::Ring(0));
        assert_eq!(Part::battery(f64::NAN, false), Part::Battery(0, false));
        let line = encode(&[Part::Text("a\nb\u{1}\u{1F}c".into())], 40);
        assert_eq!(decode(&line), Some(vec![Part::Text("a bc".into())]));
    }

    #[test]
    fn broken_parts_are_skipped() {
        let line = format!("{MARK}m{SEP}x1{SEP}iunknown{SEP}g{SEP}r55{SEP}b80+");
        assert_eq!(decode(&line), Some(vec![Part::Ring(55), Part::Battery(80, true)]));
        assert_eq!(Icon::from_name(" Partly "), Some(Icon::Partly));
    }
}
