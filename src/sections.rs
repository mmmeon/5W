//! The sections a citation names (`PLAN.md §17`), found in the doc itself. A
//! section is an ATX heading (`## 17. Faces`) outside code fences whose first
//! token carries the id (#151's grammar, `tasks::heading_id`); it runs to the
//! line before the next heading of the same or a higher level, or to the end of
//! the file, so §17 holds §17.1 and §17.2 stops at §17.3. Setext (underlined)
//! headings are not read.

use std::path::Path;

pub struct Heading {
    pub level: usize,
    /// First and last line of the section, 1-based.
    pub line: usize,
    pub end: usize,
    pub text: String,
    pub id: Option<String>,
}

/// A doc's ATX headings outside ``` and ~~~ fences, each with its range.
pub fn headings(doc: &str) -> Vec<Heading> {
    let mut hs: Vec<Heading> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut total = 0;
    for (i, l) in doc.lines().enumerate() {
        total = i + 1;
        let t = l.trim_start_matches(' ');
        if l.len() - t.len() > 3 {
            continue;
        }
        if let Some(c @ ('`' | '~')) = t.chars().next() {
            let n = t.chars().take_while(|&x| x == c).count();
            if n >= 3 {
                match fence {
                    None => {
                        fence = Some((c, n));
                        continue;
                    }
                    Some((fc, fn_)) if fc == c && n >= fn_ && t[n..].trim().is_empty() => {
                        fence = None;
                        continue;
                    }
                    _ => {}
                }
            }
        }
        if fence.is_some() {
            continue;
        }
        let level = t.chars().take_while(|&c| c == '#').count();
        let rest = &t[level..];
        if level == 0 || level > 6 || !(rest.is_empty() || rest.starts_with([' ', '\t'])) {
            continue;
        }
        let mut text = rest.trim();
        // A closing run of `#`s is not part of the text.
        let open = text.trim_end_matches('#');
        if open.is_empty() || open.ends_with([' ', '\t']) {
            text = open.trim_end();
        }
        hs.push(Heading {
            level,
            line: i + 1,
            end: 0,
            text: text.to_string(),
            id: crate::tasks::heading_id(text),
        });
    }
    for k in 0..hs.len() {
        let lv = hs[k].level;
        hs[k].end = hs[k + 1..]
            .iter()
            .find(|h| h.level <= lv)
            .map_or(total, |h| h.line - 1);
    }
    hs
}

/// The headings of the doc `rel` in the checkout `root`; `None` when it cannot
/// be read. Resolved once — links inside the checkout followed — and then read
/// at that resolved path, only when it is in the checkout, by
/// `util::read_capped`: a link swapped in after the resolving is not followed,
/// a FIFO not waited on, and nothing outside the checkout read.
pub fn load(root: &Path, rel: &str) -> Option<Vec<Heading>> {
    if !crate::util::stays_inside(rel) {
        return None;
    }
    let real = root.join(rel).canonicalize().ok()?;
    if !real.starts_with(root.canonicalize().ok()?) {
        return None;
    }
    crate::util::read_capped(&real, crate::util::QUEUE_CAP)
        .ok()
        .map(|d| headings(&d))
}

/// Every heading a citation token (`§17`, `#4`, `sect4`, `R7`) names, in order.
pub fn all<'a>(hs: &'a [Heading], tok: &str) -> Vec<&'a Heading> {
    let Some(id) = crate::tasks::section_id(tok, true) else {
        return vec![];
    };
    hs.iter()
        .filter(|h| h.id.as_deref() == Some(id.as_str()))
        .collect()
}

/// The first heading a citation token names: the one a brief takes.
pub fn find<'a>(hs: &'a [Heading], tok: &str) -> Option<&'a Heading> {
    all(hs, tok).into_iter().next()
}

/// A citation (`file §a §b`, `file` read in the checkout `root`) as a brief
/// prints it: each section with its heading and lines, or `— no such section`.
/// The heading text is there because lines drift.
pub fn describe(root: &Path, cite: &str) -> String {
    let mut words = cite.split(' ');
    let mut out = words.next().unwrap_or_default().to_string();
    let hs = load(root, &out).unwrap_or_default();
    for s in words {
        match all(&hs, s)[..] {
            [] => out += &format!(" {s} — no such section"),
            [h] => out += &format!(" {s} \"{}\" (lines {}–{})", h.text, h.line, h.end),
            [h, ..] => {
                let k = all(&hs, s).len();
                out += &format!(
                    " {s} \"{}\" (lines {}–{}; {k} headings share {s})",
                    h.text, h.line, h.end
                )
            }
        }
    }
    out
}

/// The sections of a citation that resolve to no heading in its doc in `root`.
pub fn unresolved<'a>(root: &Path, cite: &'a str) -> Vec<&'a str> {
    let hs = load(root, cite.split(' ').next().unwrap_or_default()).unwrap_or_default();
    cite.split(' ')
        .skip(1)
        .filter(|s| find(&hs, s).is_none())
        .collect()
}
