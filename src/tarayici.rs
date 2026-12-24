//! Tarayıcıya yazılmış crate'ler (web-sys, js-sys, wasm-bindgen): Rattle tarayıcı için kod üretmez, ama böyle bir crate'in
//! hesabı (müzik, metin) tarayıcıyı bilmez. O çekirdek Rattle'a girer, tarayıcıya dokunan öğeler orada kapanır (`kismi`'nin
//! program yolu). Rust derlemesi değişmez; tarayıcıda çalışan yine Rust'tır.
//!
//! Burada yalnız ad açan işaret ayrılır: `#[wasm_bindgen] pub fn describe(..)` düz bir işlevdir, işareti Rust'ta kalır.

use super::*;
use quote::ToTokens;
use syn::spanned::Spanned;

const ROOTS: &[&str] = &["web_sys", "js_sys", "wasm_bindgen", "wasm_bindgen_futures", "wgpu"];

/// Tarayıcı crate'inin Rattle'a değer bir çekirdeği var mı: dış ada dokunmayan işlevlerin satırları.
pub(crate) fn core_lines(dir: &Path) -> usize {
    let mut files = vec![];
    rust_files(&dir.join("src"), &Default::default(), &mut files);
    files.iter().filter_map(|f| fs::read_to_string(f).ok()).filter_map(|t| syn::parse_file(&t).ok()).map(|a| pure_lines(&a)).sum()
}

fn idents(t: proc_macro2::TokenStream, out: &mut HashSet<String>) {
    for t in t {
        match t {
            proc_macro2::TokenTree::Group(g) => idents(g.stream(), out),
            proc_macro2::TokenTree::Ident(i) => {
                out.insert(i.to_string());
            }
            _ => {}
        }
    }
}

fn pure_lines(ast: &syn::File) -> usize {
    let mut web: HashSet<String> = ROOTS.iter().map(|r| r.to_string()).collect();
    for i in &ast.items {
        if let syn::Item::Use(u) = i {
            let mut w = HashSet::new();
            idents(u.to_token_stream(), &mut w);
            if ROOTS.iter().any(|r| w.contains(*r)) {
                web.extend(w.into_iter().filter(|w| !["pub", "use", "crate", "self", "super", "prelude"].contains(&w.as_str())));
            }
        }
    }
    // Tarayıcı tipi tutan tip de tarayıcınındır.
    loop {
        let before = web.len();
        for i in &ast.items {
            if let syn::Item::Struct(syn::ItemStruct { ident, .. }) | syn::Item::Enum(syn::ItemEnum { ident, .. }) = i {
                let mut w = HashSet::new();
                idents(i.to_token_stream(), &mut w);
                if !w.is_disjoint(&web) {
                    web.insert(ident.to_string());
                }
            }
        }
        if web.len() == before {
            break;
        }
    }
    web.remove("wasm_bindgen");
    let mut n = 0;
    for i in &ast.items {
        if let syn::Item::Fn(f) = i {
            let mut w = HashSet::new();
            idents(f.sig.to_token_stream(), &mut w);
            idents(f.block.to_token_stream(), &mut w);
            if w.is_disjoint(&web) && !w.contains("wasm_bindgen") {
                n += i.span().end().line - f.sig.span().start().line + 1;
            }
        }
    }
    n
}

/// Tarayıcıya yazılmış ama girebilecek crate: en az `FEW` satırlık çekirdeği var.
pub(crate) fn enters(dir: &Path) -> bool {
    const FEW: usize = 30;
    dir.join("src/lib.rs").exists() && core_lines(dir) >= FEW
}

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = vec![];
    find_crates(root, &mut crates);
    let mut out = vec![];
    for c in crates.iter().filter(|c| c.web && enters(&c.dir)) {
        let mut files = vec![];
        rust_files(&c.dir.join("src"), &Default::default(), &mut files);
        let mut n = 0;
        for f in files {
            let Ok(t) = fs::read_to_string(&f) else { continue };
            let (new, k) = plain_exports(&t);
            if k > 0 {
                crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
                fs::write(&f, new).ok();
                n += k;
            }
        }
        out.push(format!(
            "`{}`: tarayıcıya yazılmış; tarayıcıyı bilmeyen çekirdeği Rattle'a girer{}",
            c.name,
            if n > 0 { format!(", {n} işlevin `#[wasm_bindgen]` işareti yalnız Rust'ta") } else { String::new() }
        ));
    }
    out
}

/// Düz işlevlerdeki yalın `#[wasm_bindgen]`.
fn plain_exports(text: &str) -> (String, usize) {
    let Ok(ast) = syn::parse_file(text) else { return (text.into(), 0) };
    let mut at = vec![];
    for i in &ast.items {
        if let syn::Item::Fn(f) = i {
            at.extend(
                f.attrs
                    .iter()
                    .filter(|a| a.meta.require_path_only().is_ok_and(|p| p.segments.last().is_some_and(|s| s.ident == "wasm_bindgen")))
                    .map(|a| a.meta.span().byte_range()),
            );
        }
    }
    let mut new = text.to_string();
    for r in at.iter().rev() {
        let old = &text[r.clone()];
        new.replace_range(r.clone(), &format!("cfg_attr(not(feature = \"rattle\"), {old})"));
    }
    (new, at.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores() {
        let t = "use web_sys::Window;\nstruct A { w: Window }\n#[wasm_bindgen]\npub fn a(s: &str) -> u8 {\n 1\n}\nfn b(x: &A) {\n}\nfn c() { js_sys::now() }\n";
        assert_eq!(pure_lines(&syn::parse_file(t).unwrap()), 3);
        assert_eq!(plain_exports(t).0, t.replace("#[wasm_bindgen]", "#[cfg_attr(not(feature = \"rattle\"), wasm_bindgen)]"));
    }
}
