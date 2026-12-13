//! Prints the tokens of a sample with qualified names.

fn main() {
    let sample = r#"import abi as abi;
import types as types;

void f(void) {
    abi::memcpy(dst, src, n);
    types::BSS region = types::BSS_INIT;
    struct types::Point p = { 1, 2 };
    int n = abi::strlen(s);
    use(abi::limit);
}
"#;
    for token in openidea_plugin_ccx::tokens(sample) {
        let text = &sample[token.range.clone()];
        let shown = if text.len() > 24 { format!("{}…", &text[..24]) } else { text.to_string() };
        println!("{:<16} {}", token.kind.name(), shown);
    }
}
