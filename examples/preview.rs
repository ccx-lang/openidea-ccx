//! Emits an HTML fragment of a CCX file's tokens, for judging palettes.
//!
//! `cargo run --example preview -- <file.ccx> [lines]` prints one `<span>` per
//! token, inside the requested line range. The class name is the token kind
//! (`c-function`, `c-builtin`, …), so a stylesheet decides the colour.

use std::env;
use std::fs;

fn main() {
    let mut args = env::args().skip(1);
    let path = args.next().expect("usage: preview <file.ccx> [lines] [from]");
    let lines: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(44);
    let from: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    let text = fs::read_to_string(&path).expect("read");
    let tokens = openidea_plugin_ccx::tokens(&text);

    // Offsets where each line starts, so a token can be clipped to a line.
    let mut starts = vec![0];
    for (i, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(i + 1);
        }
    }
    let last = (from + lines).min(starts.len().saturating_sub(1));

    for line in from..last {
        let begin = starts[line];
        let end = starts.get(line + 1).copied().unwrap_or(text.len());
        let mut cursor = begin;
        let mut html = String::new();
        for token in tokens.iter().filter(|t| t.range.start < end && t.range.end > begin) {
            let a = token.range.start.max(begin);
            let b = token.range.end.min(end);
            if a > cursor {
                html.push_str(&escape(&text[cursor..a]));
            }
            if b > a {
                html.push_str(&format!("<span class=\"c-{}\">{}</span>", token.kind.name(), escape(&text[a..b])));
            }
            cursor = b.max(cursor);
        }
        if cursor < end {
            html.push_str(&escape(&text[cursor..end]));
        }
        println!("{}", html.trim_end_matches('\n'));
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
