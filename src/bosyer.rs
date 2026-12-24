//! İlk değersiz belleğe yazdıran kod (flate2). Kanıtlı hedefte yer önce sıfırlanır: sonuç aynıdır, ham gösterici kalmaz.
//! Öbür hedeflerde kod değişmez.

use crate::dilim::{Texts, items_deep};
use crate::sargi::start_of;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, zeroed_room)
}

fn zeroed_room(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        for rule in [zeroed_slices, spare_writers] {
            let edits = rule(t);
            n += edits.len();
            *t = apply(t, edits);
        }
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("ilk değersiz yer kanıtlı hedef için sıfırlanamadı"));
    }
    Some(Ok("ilk değersiz yere yazan kod kanıtlı hedefte önce sıfırlanan yere yazıyor (ham gösterici yerine)".into()))
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

/// Gövdenin iki hâli.
fn both(old: &str, new: &str) -> String {
    format!("{{\n        {}\n        {old}\n        {}\n        {{\n            {new}\n        }}\n    }}", off(), on())
}

/// `fn sifirla(o: &mut [MaybeUninit<u8>]) -> &mut [u8]` (sıfırlayıp çevirir) ve onu çağıran `self.f(a, sifirla(o), b)` gövdeleri.
fn zeroed_slices(text: &str) -> Vec<Edit> {
    if !text.contains(".write_bytes(0,") || text.contains(PROOF_FEATURE) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let helper = ast.items.iter().find_map(|i| {
        let syn::Item::Fn(f) = i else { return None };
        let syn::FnArg::Typed(a) = f.sig.inputs.first()? else { return None };
        let syn::ReturnType::Type(_, ret) = &f.sig.output else { return None };
        let o = squeeze(&a.pat);
        let body = squeeze(&f.block).replace(&format!("({o})"), &o);
        let same = format!("{{unsafe{{{o}.as_mut_ptr().write_bytes(0,{o}.len());core::slice::from_raw_parts_mut({o}.as_mut_ptr().cast::<u8>(),{o}.len())}}}}");
        (f.sig.unsafety.is_none() && squeeze(&a.ty) == "&mut[MaybeUninit<u8>]" && squeeze(ret) == "&mut[u8]" && body == same).then_some(f)
    });
    let Some(helper) = helper else { return vec![] };
    let name = helper.sig.ident.to_string();
    struct Calls<'a> {
        text: &'a str,
        name: &'a str,
        out: Vec<Edit>,
    }
    impl<'ast> Visit<'ast> for Calls<'_> {
        fn visit_block(&mut self, b: &'ast syn::Block) {
            if let [syn::Stmt::Expr(syn::Expr::MethodCall(m), None)] = &b.stmts[..] {
                let is = |a: &syn::Expr| matches!(a, syn::Expr::Call(c) if c.args.len() == 1 && matches!(&*c.func, syn::Expr::Path(p) if p.path.is_ident(self.name)));
                if let [arg] = &m.args.iter().filter(|a| is(a)).collect::<Vec<_>>()[..]
                    && let syn::Expr::Call(c) = arg
                    && let syn::Expr::Path(room) = &c.args[0]
                {
                    let (r, e, a) = (b.span().byte_range(), m.span().byte_range(), arg.span().byte_range());
                    let room = toks(room);
                    let call = apply(&self.text[e.clone()], vec![(a.start - e.start..a.end - e.start, "&mut zeroed".into())]);
                    let new = format!(
                        "let mut zeroed = alloc::vec::Vec::new();\n            zeroed.resize({room}.len(), 0u8);\n            let result = {call};\n            for (slot, byte) in {room}.iter_mut().zip(zeroed.iter()) {{\n                slot.write(*byte);\n            }}\n            result"
                    );
                    self.out.push((r.clone(), both(&self.text[r], &new)));
                    return;
                }
            }
            visit::visit_block(self, b);
        }
    }
    let mut c = Calls { text, name: &name, out: vec![] };
    c.visit_file(&ast);
    if c.out.is_empty() {
        return vec![];
    }
    let at = start_of(&helper.attrs, helper.span());
    c.out.push((at..at, format!("{}\n", off())));
    c.out
}

/// `unsafe fn yaz<T>(v: &mut Vec<u8>, w: impl FnOnce(&mut [MaybeUninit<u8>]) -> (usize, T)) -> T` (`w`, `v`'nin boş yerine yazar ve
/// sayıyı söyler) ile onu çağıran yöntemler: `w`'nin içindeki `self.f_uninit(..)`, aynı türün `self.f(..)`'si olur.
fn spare_writers(text: &str) -> Vec<Edit> {
    if !text.contains(".spare_capacity_mut()") || text.contains(PROOF_FEATURE) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let helper = items.iter().find_map(|i| {
        let syn::Item::Fn(f) = i else { return None };
        let args: Vec<&syn::PatType> = f.sig.inputs.iter().filter_map(|a| if let syn::FnArg::Typed(t) = a { Some(t) } else { None }).collect();
        let [v, w] = args[..] else { return None };
        let (vn, wn) = (squeeze(&v.pat), squeeze(&w.pat));
        let body = squeeze(&f.block);
        let same = format!("{{letcap={vn}.capacity();letlen={vn}.len();let(bytes_written,ret)={wn}({vn}.spare_capacity_mut());{vn}.set_len(cap.min(len+bytes_written));ret}}");
        (f.sig.unsafety.is_some() && squeeze(&v.ty) == "&mutVec<u8>" && toks(&w.ty).replace(' ', "").contains("FnOnce(&mut[MaybeUninit<u8>])->(usize,") && body == same)
            .then_some((f, vn, wn))
    });
    let Some((f, vn, wn)) = helper else { return vec![] };
    let name = f.sig.ident.to_string();
    let mut out = vec![];
    let mut uses = 0;
    for i in &items {
        let syn::Item::Impl(i) = i else { continue };
        let methods: Vec<&syn::ImplItemFn> = i.items.iter().filter_map(|x| if let syn::ImplItem::Fn(f) = x { Some(f) } else { None }).collect();
        for m in &methods {
            // Gövde yalnız `unsafe { yaz(v, |out| ..) }` olmalı.
            let [syn::Stmt::Expr(syn::Expr::Unsafe(u), None)] = &m.block.stmts[..] else { continue };
            let [syn::Stmt::Expr(syn::Expr::Call(c), None)] = &u.block.stmts[..] else { continue };
            if !matches!(&*c.func, syn::Expr::Path(p) if p.path.is_ident(&name)) {
                continue;
            }
            struct Plain<'a> {
                methods: &'a [&'a syn::ImplItemFn],
                out: Vec<Edit>,
            }
            impl<'ast> Visit<'ast> for Plain<'_> {
                fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
                    let called = m.method.to_string();
                    if let Some(plain) = called.strip_suffix("_uninit")
                        && squeeze(&m.receiver) == "self"
                        && self.methods.iter().any(|x| x.sig.ident == plain && x.sig.inputs.len() == m.args.len() + 1)
                    {
                        self.out.push((m.method.span().byte_range(), plain.to_string()));
                    }
                    visit::visit_expr_method_call(self, m);
                }
            }
            let mut p = Plain { methods: &methods, out: vec![] };
            p.visit_expr_call(c);
            if p.out.len() != 1 {
                return vec![];
            }
            let (r, e) = (m.block.span().byte_range(), c.span().byte_range());
            let new = apply(&text[e.clone()], p.out.into_iter().map(|(x, t)| (x.start - e.start..x.end - e.start, t)).collect());
            out.push((r.clone(), both(&text[r], &new)));
            uses += 1;
        }
    }
    if uses != text.matches(&format!("{name}(")).count() {
        return vec![];
    }
    let at = start_of(&f.attrs, f.span());
    let end = f.span().byte_range().end;
    let sig = text[f.sig.span().byte_range()].replacen("unsafe fn", "fn", 1).replace("MaybeUninit<u8>", "u8");
    out.push((at..at, format!("{}\n", off())));
    out.push((
        end..end,
        format!(
            "\n\n/// Boş yer önce sıfırlanır, yazılmayan kısmı sonunda bırakılır.\n{}\n{sig} {{\n    let cap = {vn}.capacity();\n    let len = {vn}.len();\n    {vn}.resize(cap, 0);\n    let (bytes_written, ret) = {wn}(&mut {vn}[len..]);\n    {vn}.truncate(cap.min(len + bytes_written));\n    ret\n}}",
            on()
        ),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zeroed_then_copied() {
        let src = "fn init(o: &mut [MaybeUninit<u8>]) -> &mut [u8] { unsafe { o.as_mut_ptr().write_bytes(0, o.len()); core::slice::from_raw_parts_mut((o).as_mut_ptr().cast::<u8>(), (o).len()) } }\ntrait B { fn d(&mut self, i: &[u8], o: &mut [MaybeUninit<u8>]) -> R { self.e(i, init(o), 1) } }";
        let t = apply(src, zeroed_slices(src));
        syn::parse_file(&t).unwrap();
        assert!(t.contains("let result = self.e(i, &mut zeroed, 1);") && t.contains(&format!("{}\nfn init", off())), "{t}");
        // Başka bir şey yapan yardımcıya dokunulmaz.
        assert!(zeroed_slices(&src.replace("o.len());", "o.len() - 1);")).is_empty());
    }

    #[test]
    fn spare_room_is_zeroed() {
        let src = "impl C { fn w(&mut self, o: &mut [u8]) -> R { x() } fn w_uninit(&mut self, o: &mut [MaybeUninit<u8>]) -> R { y() }
fn v(&mut self, o: &mut Vec<u8>) -> R { unsafe { put(o, |out| { let r = self.w_uninit(out); (self.n, r) }) } } }
unsafe fn put<T>(o: &mut Vec<u8>, f: impl FnOnce(&mut [MaybeUninit<u8>]) -> (usize, T)) -> T { let cap = o.capacity(); let len = o.len(); let (bytes_written, ret) = f(o.spare_capacity_mut()); o.set_len(cap.min(len + bytes_written)); ret }";
        let t = apply(src, spare_writers(src));
        syn::parse_file(&t).unwrap();
        assert!(
            t.contains("put(o, |out| { let r = self.w(out); (self.n, r) })") && t.contains("fn put<T>(o: &mut Vec<u8>, f: impl FnOnce(&mut [u8]) -> (usize, T)) -> T {"),
            "{t}"
        );
        // Aynı işi gören güvenli yöntem yoksa dokunulmaz.
        assert!(spare_writers(&src.replace("fn w(", "fn z(")).is_empty());
    }
}
