//! `&mut [T]`'ye `&[Cell<T>]` diye bakan kod (miniz_oxide). Kanıtlı hedefte hücre, ödünç alınan dilim ile sıra
//! numarasıdır: okuma ve yazma sırası aynen kalır, ham gösterici kalmaz. Öbür hedeflerde kod değişmez.

use crate::dilim::Texts;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, borrowed_cells)
}

const RAW: &str = "    #[cfg(feature = \"rattle\")]\n    #[inline(always)]\n    pub(crate) fn cells<T>(";

const HELPER: &str = r#"
    /// Kanıtlı hedefin hücreleri: ödünç alınan dilim ve içinde bir yer.
    #[cfg(feature = "r2r_kanit")]
    pub(crate) struct Cells<'a, T> {
        items: ::core::cell::RefCell<&'a mut [T]>,
    }

    #[cfg(feature = "r2r_kanit")]
    pub(crate) struct Part<'b, 'a, T> {
        all: &'b Cells<'a, T>,
        start: usize,
        len: usize,
    }

    #[cfg(feature = "r2r_kanit")]
    pub(crate) struct One<'b, 'a, T> {
        all: &'b Cells<'a, T>,
        at: usize,
    }

    #[cfg(feature = "r2r_kanit")]
    impl<'a, T: Copy> Cells<'a, T> {
        #[inline(always)]
        pub(crate) fn new(items: &'a mut [T]) -> Self {
            Cells { items: ::core::cell::RefCell::new(items) }
        }

        #[inline(always)]
        pub(crate) fn one(&self, at: usize) -> Option<One<'_, 'a, T>> {
            if at < self.items.borrow().len() { Some(One { all: self, at }) } else { None }
        }

        #[inline(always)]
        pub(crate) fn part(&self, range: ::core::ops::Range<usize>) -> Option<Part<'_, 'a, T>> {
            let (start, end) = (range.start, range.end);
            if start <= end && end <= self.items.borrow().len() { Some(Part { all: self, start, len: end - start }) } else { None }
        }
    }

    #[cfg(feature = "r2r_kanit")]
    impl<'b, 'a, T: Copy> Part<'b, 'a, T> {
        #[inline(always)]
        pub(crate) fn at(&self, k: usize) -> One<'b, 'a, T> {
            assert!(k < self.len);
            One { all: self.all, at: self.start + k }
        }
    }

    #[cfg(feature = "r2r_kanit")]
    impl<'b, 'a, T: Copy> One<'b, 'a, T> {
        #[inline(always)]
        pub(crate) fn get(&self) -> T {
            self.all.items.borrow()[self.at]
        }

        #[inline(always)]
        pub(crate) fn set(&self, value: T) {
            self.all.items.borrow_mut()[self.at] = value;
        }
    }

"#;

fn borrowed_cells(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let edits = block_edits(t);
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    let root = &mut texts[li].1;
    let at = root.find(RAW)?;
    let gated = RAW.replacen("feature = \"rattle\"", &format!("all(feature = \"rattle\", not(feature = \"{PROOF_FEATURE}\"))"), 1);
    root.replace_range(at..at + RAW.len(), &format!("{}{gated}", HELPER.trim_start_matches('\n')));
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("hücre dilimi kanıtlı hedef için yazılamadı"));
    }
    Some(Ok(format!("{n} yerde hücre dilimi kanıtlı hedefte ödünç dilim ve sıra numarası (ham gösterici yerine)")))
}

/// `let X = crate::__r2r_hucre::cells(..);` satırının bulunduğu her blok, kanıtlı hedef için ikizlenir.
fn block_edits(text: &str) -> Vec<Edit> {
    struct Find<'a> {
        text: &'a str,
        out: Vec<Edit>,
    }
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_block(&mut self, b: &'ast syn::Block) {
            let found = b.stmts.iter().find_map(|s| {
                let syn::Stmt::Local(l) = s else { return None };
                let syn::Pat::Ident(p) = &l.pat else { return None };
                let syn::Expr::Call(c) = &*l.init.as_ref()?.expr else { return None };
                (toks(&c.func).replace(' ', "") == "crate::__r2r_hucre::cells").then(|| (p.ident.to_string(), c.func.span().byte_range()))
            });
            let Some((name, call)) = found else {
                visit::visit_block(self, b);
                return;
            };
            let mut u = Uses { text: self.text, name, out: vec![(call, "crate::__r2r_hucre::Cells::new".into())] };
            u.visit_block(b);
            let r = b.span().byte_range();
            let old = &self.text[r.clone()];
            let new = apply(old, u.out.into_iter().map(|(x, t)| (x.start - r.start..x.end - r.start, t)).collect());
            self.out.push((r, format!("{{\n#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n{old}\n#[cfg(feature = \"{PROOF_FEATURE}\")]\n{new}\n}}")));
        }
    }
    struct Uses<'a> {
        text: &'a str,
        name: String,
        out: Vec<Edit>,
    }
    impl<'ast> Visit<'ast> for Uses<'_> {
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            let whole = matches!(&*m.receiver, syn::Expr::Path(p) if p.path.is_ident(&self.name));
            if whole && m.method == "get" && m.args.len() == 1 {
                let part = matches!(&m.args[0], syn::Expr::Range(_));
                self.out.push((m.method.span().byte_range(), if part { "part" } else { "one" }.into()));
            } else if (m.method == "set" && m.args.len() == 1 || m.method == "get" && m.args.is_empty())
                && let syn::Expr::Index(i) = &*m.receiver
            {
                // `dst[k].set(v)`
                let r = i.expr.span().byte_range().end..i.span().byte_range().end;
                self.out.push((r, format!(".at({})", &self.text[i.index.span().byte_range()])));
            }
            visit::visit_expr_method_call(self, m);
        }
    }
    if !text.contains("__r2r_hucre::cells(") || text.contains("__r2r_hucre::Cells::new") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut f = Find { text, out: vec![] };
    f.visit_file(&ast);
    f.out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_become_places() {
        let src = "fn f(s: &mut [u8], p: usize) { if p == 3 { let s = crate::__r2r_hucre::cells(s); if let Some(d) = s.get(p..p + 3) { let a = s.get(p - 1); d[0].set(a.unwrap().get()); } return; } }";
        let t = apply(src, block_edits(src));
        syn::parse_file(&t).unwrap();
        assert!(t.contains("let s = crate::__r2r_hucre::Cells::new(s); if let Some(d) = s.part(p..p + 3) { let a = s.one(p - 1); d.at(0).set(a.unwrap().get()); } return;"), "{t}");
        assert!(t.contains("let s = crate::__r2r_hucre::cells(s);"));
        assert!(block_edits(&t).is_empty());
    }
}
