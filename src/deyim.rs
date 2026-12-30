//! Kütüphanelerin en sık yazdığı denetimsiz dilim işlemleri (`ptr::copy_nonoverlapping(a.as_ptr(), b.as_mut_ptr(), n)`,
//! `get_unchecked(i)`, `slice::from_raw_parts(a.as_ptr().add(k), n)` …). Hepsinin güvenli karşılığı vardır; geçerli
//! girdide aynı işi yapar, sınır aşılırsa tanımsız davranış yerine durur. Bir `unsafe` bloktaki bütün işlemler tanınıyorsa
//! blok Rattle derlemesinde güvenli yazılır, Rust'ta aynen kalır. Rust derleyicisi güvenli hâli denetler: tipi uymayan
//! (ham adres, kopyalanamayan eleman) yer olduğu gibi kalır.

use crate::esit::each_edit;
use crate::soyut::{Edit, apply, each_crate};
use crate::uyum::off_in_rattle;
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, |b, _, a| each_edit(b, a, blocks, "denetimsiz dilim işlemi Rattle'da denetimli"))
}

fn blocks(text: &str) -> Vec<Edit> {
    struct V<'t>(&'t str, Vec<Edit>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_item_fn(&mut self, i: &'a syn::ItemFn) {
            if !off_in_rattle(&i.attrs) {
                visit::visit_item_fn(self, i);
            }
        }
        fn visit_item_mod(&mut self, i: &'a syn::ItemMod) {
            if !off_in_rattle(&i.attrs) && !i.ident.to_string().starts_with("__r2r") {
                visit::visit_item_mod(self, i);
            }
        }
        fn visit_item_impl(&mut self, i: &'a syn::ItemImpl) {
            if !off_in_rattle(&i.attrs) {
                visit::visit_item_impl(self, i);
            }
        }
        fn visit_impl_item_fn(&mut self, i: &'a syn::ImplItemFn) {
            if !off_in_rattle(&i.attrs) {
                visit::visit_impl_item_fn(self, i);
            }
        }
        fn visit_expr_unsafe(&mut self, u: &'a syn::ExprUnsafe) {
            let mut ops = Ops { text: self.0, out: vec![] };
            ops.visit_block(&u.block);
            if ops.out.is_empty() || off_in_rattle(&u.attrs) {
                return visit::visit_expr_unsafe(self, u);
            }
            let (whole, block) = (u.span().byte_range(), u.block.span().byte_range());
            let local = ops.out.into_iter().map(|(r, s)| (r.start - block.start..r.end - block.start, s)).collect();
            let safe = apply(&self.0[block], local);
            let old = &self.0[whole.clone()];
            self.1.push((whole, format!("{{\n#[cfg(not(feature = \"rattle\"))]\n{old}\n#[cfg(feature = \"rattle\")]\n{safe}\n}}")));
        }
    }
    if !text.contains("unsafe") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(text, vec![]);
    v.visit_file(&ast);
    v.1
}

/// Bir blokta tanınan işlemler ve güvenli yazımları.
struct Ops<'t> {
    text: &'t str,
    out: Vec<Edit>,
}

impl Ops<'_> {
    fn src(&self, e: &impl Spanned) -> &str {
        &self.text[e.span().byte_range()]
    }

    /// `a.as_ptr()`, `a.as_mut_ptr().add(k)`: (dilim, `k`'ler).
    fn place(&self, e: &syn::Expr) -> Option<(String, String)> {
        match e {
            syn::Expr::Paren(p) => self.place(&p.expr),
            syn::Expr::MethodCall(m) => {
                let name = m.method.to_string();
                match (name.as_str(), m.args.len()) {
                    ("as_ptr" | "as_mut_ptr", 0) => Some((self.src(&m.receiver).to_string(), String::new())),
                    ("add", 1) => {
                        let (base, at) = self.place(&m.receiver)?;
                        let k = self.src(&m.args[0]);
                        Some((base, if at.is_empty() { format!("({k})") } else { format!("{at} + ({k})") }))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `dilim[k..][..n]`; bütünüyse dilimin kendisi. Başka bir uzunluk önce hesaplanır (`before`): `&mut dilim` ödünçteyken
    /// `dilim.len()` okunamaz.
    fn range(&self, ptr: &syn::Expr, n: &syn::Expr) -> Option<(String, String)> {
        let (base, at) = self.place(ptr)?;
        let n = self.src(n);
        if at.is_empty() && n.replace(' ', "") == format!("{}.len()", base.replace(' ', "")) {
            return Some((String::new(), base));
        }
        if at.is_empty() {
            return Some((format!("let __n = {n}; "), format!("{base}[..__n]")));
        }
        Some((format!("let (__at, __n) = ({at}, {n}); "), format!("{base}[__at..][..__n]")))
    }

    fn element(&self, ptr: &syn::Expr) -> Option<String> {
        let (base, at) = self.place(ptr)?;
        Some(format!("{base}[{}]", if at.is_empty() { "0" } else { &at }))
    }

    fn call(&self, c: &syn::ExprCall) -> Option<String> {
        let syn::Expr::Path(p) = &*c.func else { return None };
        let path = self.src(p).replace(' ', "");
        let args: Vec<&syn::Expr> = c.args.iter().collect();
        match (p.path.segments.last()?.ident.to_string().as_str(), args.as_slice()) {
            ("copy_nonoverlapping" | "copy", [from, to, n]) => {
                let ((a, at), (b, _)) = (self.place(from)?, self.place(to)?);
                if a == b {
                    let ((_, to), at) = (self.place(to)?, if at.is_empty() { "0".into() } else { at });
                    return Some(format!("{b}.copy_within({at}..{at} + ({}), {})", self.src(*n), if to.is_empty() { "0" } else { &to }));
                }
                let ((before, to), (first, from)) = (self.range(to, n)?, self.range(from, n)?);
                let from = if first.is_empty() { from } else { format!("{{ {first}&{from} }}") };
                Some(format!("{{ {before}{to}.copy_from_slice({}) }}", if first.is_empty() { format!("&{from}[..]") } else { from }))
            }
            ("write_bytes", [to, value, n]) => {
                // `write_bytes` bayt yazar: eleman bayt değilse yalnız sıfır aynı sonucu verir. Bayt olmayan elemanda değişken
                // tipi uymaz, Rust reddeder; sayı ise tipe uyup yanlış sonuç verirdi.
                let zero = matches!(value, syn::Expr::Lit(l) if matches!(&l.lit, syn::Lit::Int(i) if i.base10_digits() == "0"));
                (zero || !matches!(value, syn::Expr::Lit(_) | syn::Expr::Unary(_) | syn::Expr::Binary(_))).then_some(())?;
                let (before, to) = self.range(to, n)?;
                Some(format!("{{ {before}{to}.fill({}) }}", self.src(*value)))
            }
            ("from_raw_parts", [from, n]) => self.range(from, n).map(|(before, r)| format!("({{ {before}&{r}{} }})", if r.ends_with(']') { "" } else { "[..]" })),
            ("from_raw_parts_mut", [from, n]) => self.range(from, n).map(|(before, r)| format!("({{ {before}&mut {r}{} }})", if r.ends_with(']') { "" } else { "[..]" })),
            ("read", [from]) if path.contains("ptr::") => self.element(from),
            ("from_u32_unchecked", [n]) => Some(format!("::core::char::from_u32({}).unwrap()", self.src(*n))),
            ("unreachable_unchecked", []) => Some("::core::unreachable!()".into()),
            ("new_unchecked", [n]) if path.contains("NonZero") => Some(format!("{}({}).unwrap()", path.strip_suffix("_unchecked")?, self.src(*n))),
            _ => None,
        }
    }

    fn method(&self, m: &syn::ExprMethodCall) -> Option<String> {
        let on = self.src(&m.receiver);
        match (m.method.to_string().as_str(), m.args.len()) {
            ("get_unchecked", 1) => Some(format!("(&{on}[{}])", self.src(&m.args[0]))),
            ("get_unchecked_mut", 1) => Some(format!("(&mut {on}[{}])", self.src(&m.args[0]))),
            ("unwrap_unchecked", 0) => Some(format!("{on}.unwrap()")),
            ("read", 0) => self.element(&m.receiver),
            _ => None,
        }
    }
}

impl<'a> Visit<'a> for Ops<'_> {
    fn visit_expr(&mut self, e: &'a syn::Expr) {
        let new = match e {
            syn::Expr::Call(c) => self.call(c),
            syn::Expr::MethodCall(m) => self.method(m),
            syn::Expr::Unary(u) if matches!(u.op, syn::UnOp::Deref(_)) => self.element(&u.expr),
            _ => None,
        };
        match new {
            // İçindeki başka bir işlem (`*a.get_unchecked(*b.get_unchecked(i))`) bu turda değişmez: Rust reddeder, yer kalır.
            Some(s) => self.out.push((e.span().byte_range(), s)),
            None => visit::visit_expr(self, e),
        }
    }
}

#[cfg(test)]
mod tests {
    fn safe(body: &str) -> String {
        let t = format!("fn f() {{ unsafe {{ {body} }} }}");
        let e = super::blocks(&t);
        e.first().map(|(_, s)| s.rsplit("#[cfg(feature = \"rattle\")]\n").next().unwrap().trim_end_matches("\n}").to_string()).unwrap_or_default()
    }

    #[test]
    fn denetimli_yazim() {
        assert_eq!(
            safe("ptr::copy_nonoverlapping(s.as_ptr(), d.as_mut_ptr().add(k), n);"),
            "{ { let (__at, __n) = ((k), n); d[__at..][..__n].copy_from_slice({ let __n = n; &s[..__n] }) }; }"
        );
        assert_eq!(safe("ptr::copy(v.as_ptr().add(1), v.as_mut_ptr(), n)"), "{ v.copy_within((1)..(1) + (n), 0) }");
        assert_eq!(safe("ptr::write_bytes(d.as_mut_ptr(), 0, d.len());"), "{ { d.fill(0) }; }");
        assert_eq!(safe("ptr::write_bytes(d.as_mut_ptr(), 0xff, d.len());"), "");
        assert_eq!(safe("*a.get_unchecked(i)"), "{ *(&a[i]) }");
        assert_eq!(safe("*a.as_ptr().add(i)"), "{ a[(i)] }");
        assert_eq!(safe("NonZeroU8::new_unchecked(x)"), "{ NonZeroU8::new(x).unwrap() }");
        assert_eq!(safe("slice::from_raw_parts(p, n)"), "");
    }
}
