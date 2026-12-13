//! Prints the tokens of a CCX sample, to eyeball the classes end to end.

fn main() {
    let sample = r#"#attr[noreturn]
static void stop(void) { for (;;) {} }

export module app.main;
import app.util as util;

struct Point { int x; int y; };

weak heap Point* make_point(int x) {
    heap Point* p = heap Point[1];
    p->x = x;
    return p;
}

#test void adds(void) {
    int n = 0x1F;
    assert(n == 31);
    foreach (p in points) { total += p->x; }
}

void walk(span int view) {
    span int v = view;
    span(1);
    g(h(v) + util.scale(v));
    char* s = "a{";
    // }
}
"#;
    for token in openidea_plugin_ccx::tokens(sample) {
        let text = &sample[token.range.clone()];
        let shown = text.replace('\n', "\\n");
        let shown = if shown.len() > 28 { format!("{}…", &shown[..28]) } else { shown };
        println!("{:<16} {}", token.kind.name(), shown);
    }
}
