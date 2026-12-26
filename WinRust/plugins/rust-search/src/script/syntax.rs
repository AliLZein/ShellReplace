// ---------------------------------------------------------------- the friendlier syntax

const BLOCKS: &[&str] = &["hotkey", "command", "every", "at", "on", "widget", "search", "expand"];

const MAX_BLOCK_DEPTH: usize = 64;

/// A line that ends in one of these words is not a whole statement yet.
const UNFINISHED: &[&str] = &["let", "const", "if", "else", "switch", "for", "in", "while", "until"];

/// Rewrites the block statements into Rhai calls, keeping every newline (so errors point at the right line):
///
///   hotkey "Win+D" { ... }        →  hotkey("Win+D", || { ... });
///   every 5.min { ... }           →  every(5.min, || { ... });
///   on window_opened(w) { ... }   →  on("window_opened", |w| { ... });
///   widget "CPU" 2.sec { ... }    →  widget("CPU", 2.sec, || { ... });
///   search q { ... }              →  search(|q| { ... });
///
/// The plain call form keeps working: a keyword followed by `(` is left alone. Line ends get the `;` Rhai wants between
/// statements (`semicolons`), so a block reads like a list of commands.
pub fn pre(src: &str) -> Result<String, String> {
    rewrite(&semicolons(src), 0)
}

/// Puts `;` at the end of a line that finishes a statement: it ends in a name, a number, `)`, `]` or a string (a comment
/// may follow), it is not directly inside ( ) or [ ], and it does not carry on: the next line starts with `.x`, an operator, `else`,
/// `{` ..., or this one ends in a word like `else` or `in`.
fn semicolons(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len() + 32);
    let mut open = vec![]; // the brackets around this place, the innermost last
    let (mut i, mut last, mut end_of_last) = (0, ' ', 0); // the last character outside blanks and comments, its end in `out`
    while i < c.len() {
        if let Some(end) = skip_literal(&c, i) {
            out.extend(&c[i..end]);
            if c[i] != '/' {
                last = '"';
                end_of_last = out.len();
            }
            i = end;
            continue;
        }
        let ch = c[i];
        match ch {
            '(' | '[' | '{' => open.push(ch),
            ')' | ']' | '}' => _ = open.pop(),
            _ => {}
        }
        if ch == '\n' && matches!(open.last(), None | Some('{')) && (last.is_alphanumeric() || matches!(last, '_' | ')' | ']' | '"')) {
            // the next thing that is not blank or a comment
            let mut k = i + 1;
            loop {
                k = skip_ws(&c, k);
                match skip_literal(&c, k) {
                    Some(e) if c[k] == '/' => k = e,
                    _ => break,
                }
            }
            let rest: String = c[k..c.len().min(k + 5)].iter().collect();
            let in_word = |x: char| x.is_alphanumeric() || x == '_';
            let goes_on = k >= c.len()
                || ".)]}{,+-*/%=<>&|?:^".contains(c[k])
                || rest.starts_with("!=")
                || ["else", "in", "!in"].iter().any(|w| rest.strip_prefix(w).is_some_and(|r| !r.starts_with(in_word)))
                || out[..end_of_last].rsplit(|x| !in_word(x)).next().is_some_and(|w| UNFINISHED.contains(&w));
            if !goes_on {
                out.insert(end_of_last, ';');
                last = ';';
            }
        }
        out.push(ch);
        if !ch.is_whitespace() {
            last = ch;
            end_of_last = out.len();
        }
        i += 1;
    }
    out
}

fn rewrite(src: &str, depth: usize) -> Result<String, String> {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len() + 64);
    let mut i = 0;
    let mut stmt_start = true;
    while i < c.len() {
        let ch = c[i];
        if let Some(end) = skip_literal(&c, i) {
            out.extend(&c[i..end]);
            stmt_start &= c[i] == '/'; // a comment does not end or start a statement, a string does start an expression
            i = end;
            continue;
        }
        if ch.is_whitespace() {
            out.push(ch);
            i += 1;
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let mut j = i;
            while j < c.len() && (c[j].is_alphanumeric() || c[j] == '_') {
                j += 1;
            }
            let word: String = c[i..j].iter().collect();
            if stmt_start && BLOCKS.contains(&word.as_str()) {
                if let Some((text, next)) = block(&c, &word, j, depth)? {
                    out.push_str(&text);
                    i = next;
                    stmt_start = true;
                    continue;
                }
            }
            out.push_str(&word);
            i = j;
            stmt_start = false;
            continue;
        }
        out.push(ch);
        stmt_start = matches!(ch, ';' | '{' | '}');
        i += 1;
    }
    Ok(out)
}

/// End of a string, character or comment starting at `i`, if one does.
fn skip_literal(c: &[char], i: usize) -> Option<usize> {
    if i >= c.len() {
        return None;
    }
    let at = |k: usize| c.get(k).copied();
    match (c[i], at(i + 1)) {
        ('/', Some('/')) => Some((i..c.len()).find(|&k| c[k] == '\n').unwrap_or(c.len())),
        ('/', Some('*')) => Some((i + 2..c.len().saturating_sub(1)).find(|&k| c[k] == '*' && c[k + 1] == '/').map_or(c.len(), |k| k + 2)),
        (q @ ('"' | '`' | '\''), _) => {
            let mut k = i + 1;
            while k < c.len() && c[k] != q {
                k += if c[k] == '\\' { 2 } else { 1 };
            }
            Some((k + 1).min(c.len()))
        }
        _ => None,
    }
}

fn skip_ws(c: &[char], mut i: usize) -> usize {
    while i < c.len() && c[i].is_whitespace() {
        i += 1;
    }
    i
}

/// The `{` that opens the block (depth 0, outside literals) from `i`, and the `}` that closes it.
fn braces(c: &[char], i: usize) -> Option<(usize, usize)> {
    let mut k = i;
    let mut depth = 0i32;
    let mut open = None;
    while k < c.len() {
        if let Some(end) = skip_literal(c, k) {
            k = end;
            continue;
        }
        match c[k] {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            '{' if open.is_none() && depth == 0 => {
                open = Some(k);
                depth = 1;
                k += 1;
                continue;
            }
            '{' => depth += 1,
            '}' if open.is_some() => {
                depth -= 1;
                if depth == 0 {
                    return Some((open?, k));
                }
            }
            ';' if open.is_none() && depth == 0 => return None,
            _ => {}
        }
        k += 1;
    }
    None
}

fn ident(c: &[char], i: usize) -> Option<(String, usize)> {
    let mut j = i;
    while j < c.len() && (c[j].is_alphanumeric() || c[j] == '_') {
        j += 1;
    }
    (j > i && !c[i].is_ascii_digit()).then(|| (c[i..j].iter().collect(), j))
}

/// Parses one block statement header from just after its keyword at `j`.
fn block_head(c: &[char], kw: &str, j: usize) -> Option<(usize, usize, String, String, String)> {
    let h = skip_ws(c, j);
    if h >= c.len() || matches!(c[h], '(' | '=' | '.' | ';' | ',' | ')') {
        return None; // a call or a variable: not ours
    }
    let (open, close) = braces(c, h)?;
    let head: String = c[h..open].iter().collect();
    let head = head.trim_end();
    let string_first = |head: &str| -> Option<(String, String)> {
        let hc: Vec<char> = head.chars().collect();
        if !matches!(hc.first(), Some('"' | '`')) {
            return None;
        }
        let end = skip_literal(&hc, 0)?;
        Some((hc[..end].iter().collect(), hc[end..].iter().collect::<String>().trim().to_string()))
    };
    let (args, param) = match kw {
        "hotkey" | "command" | "at" | "expand" => {
            let (s, rest) = string_first(head)?;
            rest.is_empty().then_some(())?;
            (s, String::new())
        }
        "every" => (head.to_string(), String::new()),
        "widget" => {
            let (s, rest) = string_first(head)?;
            (if rest.is_empty() { format!("{s}, 5") } else { format!("{s}, {rest}") }, String::new())
        }
        "search" => {
            let hc: Vec<char> = head.chars().collect();
            let (p, end) = ident(&hc, 0)?;
            (end == hc.len()).then_some(())?;
            (String::new(), p)
        }
        "on" => {
            let hc: Vec<char> = head.chars().collect();
            let (ev, e) = ident(&hc, 0)?;
            let e = skip_ws(&hc, e);
            let param = if hc.get(e) == Some(&'(') {
                let inner: String = hc[e + 1..].iter().collect();
                let inner = inner.strip_suffix(')')?.trim().to_string();
                if !inner.is_empty() && ident(&inner.chars().collect::<Vec<_>>(), 0).map(|x| x.1) != Some(inner.chars().count()) {
                    return None;
                }
                inner
            } else if e == hc.len() {
                String::new()
            } else {
                return None;
            };
            (format!("\"{ev}\""), param)
        }
        _ => return None,
    };
    if args.trim().is_empty() && kw != "search" {
        return None;
    }
    // the head's own newlines go after the call's opening, so the block's lines keep their numbers
    let nl: String = head.chars().filter(|&x| x == '\n').collect();
    Some((open, close, args, param, nl))
}

/// One block statement from just after its keyword at `j`: (the rewritten text, where to go on).
fn block(c: &[char], kw: &str, j: usize, depth: usize) -> Result<Option<(String, usize)>, String> {
    let Some((open, close, args, param, nl)) = block_head(c, kw, j) else {
        return Ok(None);
    };
    if depth >= MAX_BLOCK_DEPTH {
        return Err("block nesting too deep".into());
    }
    let body = rewrite(&c[open + 1..close].iter().collect::<String>(), depth + 1)?;
    let sep = if args.is_empty() { String::new() } else { format!("{args}, ") };
    Ok(Some((format!("{kw}({sep}|{param}| {{{nl}{body}}});"), close + 1)))
}

