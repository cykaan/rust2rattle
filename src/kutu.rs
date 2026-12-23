//! Uygulamaların gerçek Rattle'da bulduğu kalıplar (ölçüm 7: kımıltı, Tellforge). Hepsi iki dilde de geçerli tek yazım.
//!
//! - `if let Kind::Act(a) = &mut x`'te yük `Box<Act>` ise `a`'nın iki alanı aynı anda ödünç alınamaz (Rattle'ın bilinen
//!   sınırı, `tests/dialect/README.md`: "Some borrows of two fields of a `Box`"); çaresi `let a = &mut **a;`.
//! - `match &m.kind { _ if ptr::eq(on, m) => .. }`: ham gösterici alınmış değişkenin alanına koşullu `match` yapılamaz
//!   (`GuardMayWriteSubject`); başvuru önce bir ada alınır.
//! - `.any(|e| e == NAME)`, `e: &Value`: Rattle'da `Value == str` yok, `Value == &str` var; `*e == NAME`.

use super::*;
use crate::soyut::{Edit, each_crate, toks};
use syn::spanned::Spanned;

pub(crate) fn run(root: &Path) -> Vec<String> {
    // Kutulu yük taşıyan kollar crate'in tamamından toplanır: `match` başka dosyada olabilir.
    let mut out = each_crate(root, |before, _, attempt| {
        let boxed: HashSet<String> = before.iter().flat_map(|(_, t)| boxed_variants(t)).collect();
        if boxed.is_empty() {
            return None;
        }
        crate::esit::each_edit(before, attempt, |t| unbox(t, &boxed), "kutulu yük `&mut **a` ile açıldı")
    });
    out.extend(each_crate(root, |b, _, a| {
        crate::esit::each_edit(b, a, copied_subjects, "koşullu `match`'in başvurusu önce ada alındı")
    }));
    out.extend(each_crate(root, |b, _, a| {
        crate::esit::each_edit(b, a, compared_references, "kapanışta başvuru yerine değer karşılaştırılıyor")
    }));
    out
}

/// Tek alanı `Box<..>` olan enum kolları: `Kind::Act`.
fn boxed_variants(text: &str) -> Vec<String> {
    struct V(Vec<String>);
    impl<'a> Visit<'a> for V {
        fn visit_item_enum(&mut self, e: &'a syn::ItemEnum) {
            for v in &e.variants {
                if let syn::Fields::Unnamed(f) = &v.fields
                    && f.unnamed.len() == 1
                    && toks(&f.unnamed[0].ty).replace(' ', "").starts_with("Box<")
                {
                    self.0.push(format!("{}::{}", e.ident, v.ident));
                }
            }
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

/// `Kind::Act(a)` → `a` (kol kutuluysa). Yalnız düz ad: `ref`, `mut`, `@` yok.
fn boxed_name<'a>(p: &'a syn::Pat, boxed: &HashSet<String>) -> Option<&'a syn::Ident> {
    let syn::Pat::TupleStruct(t) = p else { return None };
    let s: Vec<String> = t.path.segments.iter().rev().take(2).map(|s| s.ident.to_string()).collect();
    let [variant, owner] = &s[..] else { return None };
    if !boxed.contains(&format!("{owner}::{variant}")) || t.elems.len() != 1 {
        return None;
    }
    match &t.elems[0] {
        syn::Pat::Ident(i) if i.by_ref.is_none() && i.mutability.is_none() && i.subpat.is_none() => Some(&i.ident),
        _ => None,
    }
}

/// `a`'nın en az iki alanı kullanılıyor mu (`a.dir = b.dir`, `&mut a.x`).
fn uses_fields(name: &syn::Ident, visit: impl FnOnce(&mut Fields)) -> bool {
    let mut f = Fields(name.to_string(), HashSet::new());
    visit(&mut f);
    f.1.len() > 1
}
struct Fields(String, HashSet<String>);
impl<'a> Visit<'a> for Fields {
    fn visit_expr_field(&mut self, e: &'a syn::ExprField) {
        if let syn::Expr::Path(p) = &*e.base
            && p.path.is_ident(&self.0)
        {
            self.1.insert(toks(&e.member));
        }
        visit::visit_expr_field(self, e);
    }
}

fn is_mut_ref(e: &syn::Expr) -> bool {
    matches!(e, syn::Expr::Reference(r) if r.mutability.is_some())
}

fn unbox(text: &str, boxed: &HashSet<String>) -> Vec<Edit> {
    struct V<'b>(&'b HashSet<String>, Vec<Edit>);
    impl V<'_> {
        fn open(&mut self, name: &syn::Ident, at: usize) {
            self.1.push((at..at, format!(" let {name} = &mut **{name};")));
        }
        fn lets(&mut self, cond: &syn::Expr, body: &syn::Block) {
            match cond {
                syn::Expr::Let(l) if is_mut_ref(&l.expr) => {
                    if let Some(n) = boxed_name(&l.pat, self.0)
                        && uses_fields(n, |f| f.visit_block(body))
                    {
                        self.open(n, body.brace_token.span.open().byte_range().end);
                    }
                }
                syn::Expr::Binary(b) if matches!(b.op, syn::BinOp::And(_)) => {
                    self.lets(&b.left, body);
                    self.lets(&b.right, body);
                }
                _ => {}
            }
        }
    }
    impl<'a> Visit<'a> for V<'_> {
        fn visit_expr_if(&mut self, e: &'a syn::ExprIf) {
            self.lets(&e.cond, &e.then_branch);
            visit::visit_expr_if(self, e);
        }
        fn visit_expr_while(&mut self, e: &'a syn::ExprWhile) {
            self.lets(&e.cond, &e.body);
            visit::visit_expr_while(self, e);
        }
        fn visit_expr_match(&mut self, e: &'a syn::ExprMatch) {
            if is_mut_ref(&e.expr) {
                for a in &e.arms {
                    if let Some(n) = boxed_name(&a.pat, self.0)
                        && let syn::Expr::Block(b) = &*a.body
                        && uses_fields(n, |f| f.visit_block(&b.block))
                    {
                        self.open(n, b.block.brace_token.span.open().byte_range().end);
                    }
                }
            }
            visit::visit_expr_match(self, e);
        }
        fn visit_block(&mut self, b: &'a syn::Block) {
            for (i, s) in b.stmts.iter().enumerate() {
                if let syn::Stmt::Local(l) = s
                    && let Some(init) = &l.init
                    && init.diverge.is_some()
                    && is_mut_ref(&init.expr)
                    && let Some(n) = boxed_name(&l.pat, self.0)
                    && uses_fields(n, |f| b.stmts[i + 1..].iter().for_each(|s| f.visit_stmt(s)))
                {
                    self.open(n, l.semi_token.span.byte_range().end);
                }
            }
            visit::visit_block(self, b);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(boxed, vec![]);
    v.visit_file(&ast);
    v.1
}

/// Fonksiyon `ptr::eq` ile ham gösterici alıyorsa: koşullu kolu olan `match &yer` → `match { let r2r_yer = &yer; r2r_yer }`.
fn copied_subjects(text: &str) -> Vec<Edit> {
    struct V<'t>(&'t str, Vec<Edit>);
    impl V<'_> {
        fn body(&mut self, b: &syn::Block) {
            struct M<'t, 'v>(&'t str, &'v mut Vec<Edit>);
            impl<'a> Visit<'a> for M<'_, '_> {
                fn visit_item(&mut self, _: &'a syn::Item) {}
                fn visit_expr_match(&mut self, e: &'a syn::ExprMatch) {
                    if let syn::Expr::Reference(r) = &*e.expr
                        && r.mutability.is_none()
                        && matches!(*r.expr, syn::Expr::Field(_))
                        && e.arms.iter().any(|a| a.guard.is_some())
                    {
                        let at = e.expr.span().byte_range();
                        let new = format!("{{ let r2r_yer = {}; r2r_yer }}", &self.0[at.clone()]);
                        self.1.push((at, new));
                    }
                    visit::visit_expr_match(self, e);
                }
            }
            if self.0[b.span().byte_range()].contains("ptr::eq(") {
                M(self.0, &mut self.1).visit_block(b);
            }
        }
    }
    impl<'a> Visit<'a> for V<'_> {
        fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
            self.body(&f.block);
            visit::visit_item_fn(self, f);
        }
        fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
            self.body(&f.block);
            visit::visit_impl_item_fn(self, f);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// serde_json kullanan dosyada `|e| e == "x"` / `|e| e == AD` → `|e| *e == ..`.
fn compared_references(text: &str) -> Vec<Edit> {
    struct V(Vec<Edit>);
    impl<'a> Visit<'a> for V {
        fn visit_expr_closure(&mut self, c: &'a syn::ExprClosure) {
            if c.inputs.len() == 1
                && let syn::Pat::Ident(p) = &c.inputs[0]
                && let syn::Expr::Binary(b) = &*c.body
                && matches!(b.op, syn::BinOp::Eq(_) | syn::BinOp::Ne(_))
                && let syn::Expr::Path(l) = &*b.left
                && l.path.is_ident(&p.ident)
                && matches!(&*b.right, syn::Expr::Path(_) | syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(_), .. }))
            {
                let at = b.left.span().byte_range().start;
                self.0.push((at..at, "*".into()));
            }
            visit::visit_expr_closure(self, c);
        }
    }
    if !text.contains("serde_json") && !text.contains("as_array") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(vec![]);
    v.visit_file(&ast);
    v.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(text: &str, e: Vec<Edit>) -> String {
        crate::soyut::apply(text, e)
    }

    #[test]
    fn kutulu_yuk_acilir() {
        let src = "enum K { A(Box<X>), B(X) }\nfn f(k: &mut K) {\n    if let K::A(a) = &mut *k { a.x = a.y; }\n    if let K::A(a) = &mut *k { a.x = 1; }\n    if let K::B(a) = &mut *k { a.x = a.y; }\n    if let K::A(a) = &*k { g(a.x, a.y); }\n    match &mut *k { K::A(a) => { a.x = a.y } _ => {} }\n    let K::A(a) = &mut *k else { return };\n    a.x = a.y;\n}\n";
        let boxed: HashSet<String> = boxed_variants(src).into_iter().collect();
        assert_eq!(boxed, HashSet::from(["K::A".to_string()]));
        let new = done(src, unbox(src, &boxed));
        assert_eq!(new.matches("let a = &mut **a;").count(), 3, "{new}");
        assert!(new.contains("{ let a = &mut **a; a.x = a.y; }\n    if let K::A(a) = &mut *k { a.x = 1; }"), "{new}");
        assert!(new.contains("else { return }; let a = &mut **a;"), "{new}");
    }

    #[test]
    fn kosullu_match_basvurusu_ada_alinir() {
        let src = "fn f(m: &M, o: &M) { match &m.kind { _ if std::ptr::eq(o, m) => 1, _ => 2 }; }\nfn g(m: &M) { match &m.kind { _ if h() => 1, _ => 2 }; }\n";
        let new = done(src, copied_subjects(src));
        assert!(new.contains("match { let r2r_yer = &m.kind; r2r_yer } { _ if std"), "{new}");
        assert!(new.contains("match &m.kind { _ if h()"), "{new}");
    }

    #[test]
    fn kapanis_degeri_karsilastirir() {
        let src = "use serde_json::Value;\nfn f(v: &[Value]) { v.iter().any(|e| e == NAME); v.iter().any(|e| e == x.y); }\n";
        assert!(done(src, compared_references(src)).contains("|e| *e == NAME); v.iter().any(|e| e == x.y)"));
    }
}
