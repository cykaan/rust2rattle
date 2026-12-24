//! C'ye açılan yüzün ham belleği ve iş parçacığı değerleri (sculta-wasm). Yalnız kanıtlı hedefte değişir:
//!
//! - `p: *const u8, n: usize` çifti `p: &[u8]` olur. C tarafında aynı iki değerdir (Rattle'ın bağlayıcısı böyle geçirir); geçerli
//!   olduklarını artık C'yi yazan üstlenir, belge zaten onu istiyordu. Boş dilim ile `null` ayrılmaz, ikisi de boş sayılır.
//! - Belleği C'ye verip (`mem::forget`) sonra geri alan (`Vec::from_raw_parts`) işlev çifti, verdiği tamponları bir listede tutar;
//!   geri verilen adres orada aranır. Yanlış ya da ikinci kez gelen adres hiçbir şey yapmaz.
//! - `thread_local!` değeri kendini içeren ya da `dyn` tutan bir tipse kalıcıdır: iş parçacığı biterken bırakılmaz (kanıt, böyle
//!   bir yıkımın bittiğini göremez).

use crate::dilim::Texts;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut out = each_crate(root, |b, li, a| {
        rule(
            b,
            li,
            a,
            &|t| slices(t),
            "yerde ham adres ve uzunluk çifti kanıtlı hedefte dilim (`&[u8]`), C tarafı aynı; `null` adresle sıfırdan büyük uzunluk orada yakalanmaz, onu sınayan test kapalı",
        )
    });
    out.extend(each_crate(root, |b, li, a| rule(b, li, a, &|t| given_out(t), "yerde C'ye bellek veren ve geri alan işlev çifti kanıtlı hedefte verdiklerini listede tutar")));
    out.extend(each_crate(root, |b, li, a| {
        let types = Types::of(b);
        rule(b, li, a, &|t| lasting(t, &types), "iş parçacığı değeri kanıtlı hedefte kalıcı (yıkımının bittiği kanıtlanamaz)")
    }));
    out
}

fn rule(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool, find: &dyn Fn(&str) -> Vec<Edit>, what: &str) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let e = find(t);
        n += e.len();
        *t = apply(t, e);
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("C yüzü kanıtlı hedef için güvenli yazılamadı"));
    }
    Some(Ok(format!("{n} {what}")))
}

fn on() -> String {
    format!("#[cfg(feature = \"{PROOF_FEATURE}\")]")
}

fn off() -> String {
    format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))]")
}

/// İki yazımlı ifade.
fn both(old: &str, new: &str) -> String {
    format!("{{\n{}\n{{ {old} }}\n{}\n{{ {new} }}\n}}", off(), on())
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

// ---------------------------------------------------------------- adres + uzunluk

/// Bir işlevin çevrilebilen çiftleri: (kaçıncı parametre, adres adı, uzunluk adı).
type Pairs = Vec<(usize, String, String)>;

fn pairs(sig: &syn::Signature) -> Pairs {
    let args: Vec<Option<(String, String)>> = sig
        .inputs
        .iter()
        .map(|a| match a {
            syn::FnArg::Typed(a) if a.attrs.is_empty() => Some((squeeze(&a.pat), squeeze(&a.ty))),
            _ => None,
        })
        .collect();
    let mut out = vec![];
    for i in 1..args.len() {
        if let (Some((p, pt)), Some((n, nt))) = (&args[i - 1], &args[i])
            && pt == "*constu8"
            && nt == "usize"
        {
            out.push((i - 1, p.clone(), n.clone()));
        }
    }
    out
}

fn is_null(e: &syn::Expr) -> bool {
    matches!(squeeze(e).as_str(), "std::ptr::null()" | "core::ptr::null()" | "ptr::null()")
}

/// Gövdedeki düzenlemeler. `stray`: çiftin dilime çevrilemeyen kullanımı.
struct Body<'a> {
    text: &'a str,
    known: &'a HashMap<String, Pairs>,
    own: &'a Pairs,
    edits: Vec<Edit>,
    /// Makroda adıyla geçen uzunluklar.
    named: Vec<(String, String)>,
    stray: bool,
}

impl Body<'_> {
    fn put(&mut self, e: &impl Spanned, new: &str) {
        let r = e.span().byte_range();
        let old = self.text[r.clone()].to_string();
        self.edits.push((r, both(&old, new)));
    }
}

impl<'ast> Visit<'ast> for Body<'_> {
    fn visit_item(&mut self, _: &'ast syn::Item) {}
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        let f = squeeze(&c.func);
        let args: Vec<&syn::Expr> = c.args.iter().collect();
        if (f == "from_raw_parts" || f.ends_with("slice::from_raw_parts"))
            && args.len() == 2
            && let Some((_, p, _)) = self.own.iter().find(|(_, p, n)| squeeze(args[0]) == *p && squeeze(args[1]) == *n)
        {
            let p = p.clone();
            self.put(c, &p);
            return;
        }
        if let Some(pairs) = self.known.get(&f) {
            let mut new = vec![];
            let mut i = 0;
            while i < args.len() {
                if pairs.iter().any(|(at, ..)| *at == i) && i + 1 < args.len() {
                    let (a, b) = (squeeze(args[i]), squeeze(args[i + 1]));
                    if self.own.iter().any(|(_, p, n)| a == *p && b == *n) {
                        new.push(a);
                    } else if is_null(args[i]) && b == "0" {
                        new.push("&[]".into());
                    } else if let (Some(x), Some(y)) = (a.strip_suffix(".as_ptr()"), b.strip_suffix(".len()"))
                        && x == y
                    {
                        new.push(format!("&{x}[..]"));
                    } else {
                        self.stray = true;
                        return;
                    }
                    i += 2;
                } else {
                    // Öbür değerlerin içinde de çift geçebilir; o zaman metni ikiye yazmak yetmez.
                    let before = (self.edits.len(), self.stray);
                    self.visit_expr(args[i]);
                    self.stray = before.1 || self.edits.len() != before.0 || self.stray;
                    new.push(self.text[args[i].span().byte_range()].to_string());
                    i += 1;
                }
            }
            self.put(c, &format!("{f}({})", new.join(", ")));
            return;
        }
        visit::visit_expr_call(self, c);
    }
    fn visit_expr_method_call(&mut self, c: &'ast syn::ExprMethodCall) {
        if c.method == "is_null" && self.own.iter().any(|(_, p, _)| squeeze(&c.receiver) == *p) {
            let p = squeeze(&c.receiver);
            self.put(c, &format!("{p}.is_empty()"));
            return;
        }
        visit::visit_expr_method_call(self, c);
    }
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let x = squeeze(e);
        if let Some((_, p, _)) = self.own.iter().find(|(_, _, n)| *n == x) {
            let new = format!("{p}.len()");
            self.put(e, &new);
        }
        self.stray |= self.own.iter().any(|(_, p, _)| *p == x);
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        let t = m.tokens.to_string();
        // `"{len}"`: kanıtlı hedefte uzunluk o adla yeniden bağlanır.
        self.named.extend(self.own.iter().filter(|(_, _, n)| t.contains(&format!("{{{n}}}"))).map(|(_, p, n)| (p.clone(), n.clone())));
        if let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated) {
            let (text, known, own) = (self.text, self.known, self.own);
            let mut inner = Body { text, known, own, edits: vec![], named: vec![], stray: false };
            args.iter().for_each(|e| inner.visit_expr(e));
            self.edits.append(&mut inner.edits);
            self.named.append(&mut inner.named);
            self.stray |= inner.stray;
            return;
        }
        let words: HashSet<&str> = t.split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
        self.stray |= self.own.iter().any(|(_, p, n)| words.contains(p.as_str()) || words.contains(n.as_str())) || self.known.keys().any(|f| words.contains(f.as_str()));
    }
}

/// İşlevler; test olanın başladığı yer.
struct Functions<'a>(Vec<(&'a syn::Signature, &'a syn::Block, Option<usize>)>);
impl<'a> Visit<'a> for Functions<'a> {
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        let test = f.attrs.iter().any(|a| a.path().is_ident("test")).then(|| f.span().byte_range().start);
        self.0.push((&f.sig, &f.block, test));
        visit::visit_item_fn(self, f);
    }
    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        self.0.push((&f.sig, &f.block, None));
        visit::visit_impl_item_fn(self, f);
    }
}

fn slices(text: &str) -> Vec<Edit> {
    if !text.contains("*const u8") || !text.contains("from_raw_parts") || text.contains(PROOF_FEATURE) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    // Yalnız C'ye açılan yüzü olan dosya: başka yerde ham adres Rust'ın iç işidir, sahibi bu dosyada değildir.
    if !ast.items.iter().any(|i| matches!(i, syn::Item::Fn(f) if f.sig.abi.is_some())) {
        return vec![];
    }
    let mut all = Functions(vec![]);
    all.visit_file(&ast);
    let mut known: HashMap<String, Pairs> = all
        .0
        .iter()
        .filter(|(s, ..)| s.unsafety.is_some() && !matches!(s.inputs.first(), Some(syn::FnArg::Receiver(_))))
        .map(|(s, ..)| (s.ident.to_string(), pairs(s)))
        .filter(|(_, p)| !p.is_empty())
        .collect();
    let none = vec![];
    // Birinin gövdesi çevrilemiyorsa onu çağıranlar da yeniden bakılır.
    loop {
        let mut out = vec![];
        let mut bad = None;
        for (s, b, test) in &all.0 {
            let name = s.ident.to_string();
            let own = known.get(&name).unwrap_or(&none);
            let mut body = Body { text, known: &known, own, edits: vec![], named: vec![], stray: false };
            body.visit_block(b);
            // Bozuk çağrının (`null`, uzunluk 4) hata verdiğini sınayan test: o denetim kanıtlı hedefte C tarafının işi.
            if body.stray
                && let Some(at) = test
            {
                out.push((*at..*at, format!("{}\n", off())));
                continue;
            }
            if body.stray {
                if std::env::var_os("R2R_IZ").is_some() {
                    eprintln!("cyuz: `{name}` dilime çevrilemedi");
                }
                bad = Some((name, own.is_empty()));
                break;
            }
            body.named.dedup();
            for (p, n) in &body.named {
                let at = b.brace_token.span.open().byte_range().end;
                out.push((at..at, format!("\n{}\nlet {n} = {p}.len();", on())));
            }
            out.extend(body.edits);
            for (i, p, _) in own {
                let (a, z) = (s.inputs[*i].span().byte_range(), s.inputs[*i + 1].span().byte_range());
                out.push((a.start..a.start, format!("{} ", off())));
                out.push((z.start..z.start, format!("{} ", off())));
                out.push((z.end..z.end, format!(", {} {p}: &[u8]", on())));
            }
        }
        match bad {
            None => break out,
            // Çağıran, çevrilemeyen bir değer veriyor: hangi işleve olduğu aranmaz, dosyaya dokunulmaz.
            Some((_, true)) => return vec![],
            Some((name, _)) => {
                known.remove(&name);
                if known.is_empty() {
                    return vec![];
                }
            }
        }
    }
}

// ---------------------------------------------------------------- C'ye verilen bellek

const LIVE: &str = "\n#[cfg(feature = \"r2r_kanit\")]\nstd::thread_local! {\n    // rust2rattle: C'ye verilmiş, henüz geri alınmamış tamponlar.\n    static __R2R_VERILEN: std::cell::RefCell<Vec<Vec<u8>>> = const { std::cell::RefCell::new(Vec::new()) };\n}\n";

fn given_out(text: &str) -> Vec<Edit> {
    if !text.contains("Vec::from_raw_parts") || !text.contains("mem::forget") || text.contains("__R2R_VERILEN") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let (mut gives, mut takes) = (vec![], vec![]);
    for i in &ast.items {
        let syn::Item::Fn(f) = i else { continue };
        if let Some(size) = gives_buffer(f) {
            gives.push((f, size));
        } else if let Some(p) = takes_buffer(f) {
            takes.push((f, p));
        }
    }
    let ([(give, size)], [(take, p)]) = (&gives[..], &takes[..]) else { return vec![] };
    let body = |f: &syn::ItemFn, new: String| {
        let r = f.block.span().byte_range();
        let old = &text[r.clone()];
        (r, format!("{{\n{}\n{old}\n{}\n{new}\n}}", off(), on()))
    };
    let unused: String = take
        .sig
        .inputs
        .iter()
        .filter_map(|a| if let syn::FnArg::Typed(a) = a { Some(squeeze(&a.pat)) } else { None })
        .filter(|n| n != p)
        .map(|n| format!("let _ = {n};\n"))
        .collect();
    vec![
        body(give, format!("{{\nlet mut buf: Vec<u8> = vec![0; {size}];\nlet ptr = buf.as_mut_ptr();\n__R2R_VERILEN.with(|live| live.borrow_mut().push(buf));\nptr\n}}")),
        body(
            take,
            format!(
                "{{\n{unused}__R2R_VERILEN.with(|live| {{\nlet mut live = live.borrow_mut();\nlet at = live.iter().position(|b| b.as_ptr() as usize == {p} as usize);\nif let Some(at) = at {{\nlive.swap_remove(at);\n}}\n}});\n}}"
            ),
        ),
        (text.len()..text.len(), LIVE.into()),
    ]
}

/// `let mut b = Vec::<u8>::with_capacity(N); let p = b.as_mut_ptr(); mem::forget(b); p` → `N`.
fn gives_buffer(f: &syn::ItemFn) -> Option<String> {
    if !matches!(&f.sig.output, syn::ReturnType::Type(_, t) if squeeze(t) == "*mutu8") {
        return None;
    }
    let s: Vec<String> = f.block.stmts.iter().map(squeeze).collect();
    let [make, ptr, forget, last] = &s[..] else { return None };
    let make = make.strip_prefix("letmut")?;
    let (b, size) = make.split_once("=Vec::<u8>::with_capacity(").or_else(|| make.split_once(":Vec<u8>=Vec::with_capacity("))?;
    let size = size.strip_suffix(");")?;
    let p = ptr.strip_prefix("let")?.strip_suffix(&format!("={b}.as_mut_ptr();"))?;
    let forgets = ["std::mem::forget", "core::mem::forget", "mem::forget"].iter().any(|x| *forget == format!("{x}({b});"));
    (forgets && last == p).then(|| size.to_string())
}

/// Gövdesi yalnız `Vec::from_raw_parts(p, 0, ..)` ile geri alan işlevin adres parametresi.
fn takes_buffer(f: &syn::ItemFn) -> Option<String> {
    let p = f.sig.inputs.iter().find_map(|a| match a {
        syn::FnArg::Typed(a) if squeeze(&a.ty) == "*mutu8" => Some(squeeze(&a.pat)),
        _ => None,
    })?;
    struct Calls(HashSet<String>, bool);
    impl<'a> Visit<'a> for Calls {
        fn visit_expr_call(&mut self, c: &'a syn::ExprCall) {
            self.0.insert(squeeze(&c.func));
            visit::visit_expr_call(self, c);
        }
        fn visit_expr_method_call(&mut self, c: &'a syn::ExprMethodCall) {
            self.0.insert(format!(".{}", c.method));
            visit::visit_expr_method_call(self, c);
        }
        fn visit_macro(&mut self, _: &'a syn::Macro) {
            self.1 = true;
        }
        fn visit_expr_assign(&mut self, _: &'a syn::ExprAssign) {
            self.1 = true;
        }
        fn visit_expr_return(&mut self, _: &'a syn::ExprReturn) {}
    }
    let mut c = Calls(HashSet::new(), false);
    c.visit_block(&f.block);
    let plain = c.0.iter().all(|n| ["Vec::from_raw_parts", "Vec::<u8>::from_raw_parts", "drop", ".is_null", ".max"].contains(&n.as_str()));
    (matches!(f.sig.output, syn::ReturnType::Default) && plain && !c.1 && squeeze(&f.block).contains(&format!("from_raw_parts({p},0,"))).then_some(p)
}

// ---------------------------------------------------------------- iş parçacığı değerleri

/// Crate'in tipleri: adı → alanlarının tipleri.
struct Types(HashMap<String, Vec<syn::Type>>);

impl Types {
    fn of(texts: &Texts) -> Types {
        struct V(HashMap<String, Vec<syn::Type>>);
        impl<'a> Visit<'a> for V {
            fn visit_item_struct(&mut self, s: &'a syn::ItemStruct) {
                self.0.entry(s.ident.to_string()).or_default().extend(s.fields.iter().map(|f| f.ty.clone()));
            }
            fn visit_item_enum(&mut self, e: &'a syn::ItemEnum) {
                self.0.entry(e.ident.to_string()).or_default().extend(e.variants.iter().flat_map(|v| v.fields.iter().map(|f| f.ty.clone())));
            }
        }
        let mut v = V(HashMap::new());
        texts.iter().filter_map(|(_, t)| syn::parse_file(t).ok()).for_each(|f| v.visit_file(&f));
        Types(v.0)
    }

    /// Yıkımın bittiği görülebiliyor mu: std'nin kapları ve crate'in kendini içermeyen tipleri. Tanınmayan tip: hayır.
    fn ends(&self, t: &syn::Type, inside: &mut Vec<String>) -> bool {
        const STD: &[&str] = &[
            "Cell",
            "RefCell",
            "Option",
            "Vec",
            "String",
            "BTreeMap",
            "BTreeSet",
            "HashMap",
            "HashSet",
            "VecDeque",
            "Box",
            "Rc",
            "Arc",
            "PhantomData",
            "bool",
            "char",
            "str",
            "u8",
            "u16",
            "u32",
            "u64",
            "u128",
            "usize",
            "i8",
            "i16",
            "i32",
            "i64",
            "i128",
            "isize",
            "f32",
            "f64",
            "Instant",
            "Duration",
            "PathBuf",
        ];
        match t {
            syn::Type::Path(p) => {
                let Some(s) = p.path.segments.last() else { return false };
                let name = s.ident.to_string();
                if inside.contains(&name) {
                    return false;
                }
                let args = match &s.arguments {
                    syn::PathArguments::AngleBracketed(a) => a.args.iter().all(|a| if let syn::GenericArgument::Type(t) = a { self.ends(t, inside) } else { true }),
                    syn::PathArguments::None => true,
                    _ => false,
                };
                args && match self.0.get(&name) {
                    Some(fields) => {
                        inside.push(name);
                        let ok = fields.iter().all(|t| self.ends(t, inside));
                        inside.pop();
                        ok
                    }
                    None => STD.contains(&name.as_str()),
                }
            }
            syn::Type::Tuple(t) => t.elems.iter().all(|t| self.ends(t, inside)),
            syn::Type::Array(a) => self.ends(&a.elem, inside),
            syn::Type::Slice(s) => self.ends(&s.elem, inside),
            syn::Type::Reference(_) | syn::Type::Ptr(_) | syn::Type::BareFn(_) => true,
            _ => false,
        }
    }
}

/// `thread_local!`'in içi: öznitelikler, görünürlük, ad, tip, ilk değer.
struct Keys(Vec<(syn::Type, syn::Expr)>);
impl syn::parse::Parse for Keys {
    fn parse(s: syn::parse::ParseStream) -> syn::Result<Self> {
        let mut out = vec![];
        while !s.is_empty() {
            s.call(syn::Attribute::parse_outer)?;
            s.parse::<syn::Visibility>()?;
            s.parse::<syn::Token![static]>()?;
            s.parse::<syn::Ident>()?;
            s.parse::<syn::Token![:]>()?;
            let t = s.parse()?;
            s.parse::<syn::Token![=]>()?;
            out.push((t, s.parse()?));
            if !s.is_empty() {
                s.parse::<syn::Token![;]>()?;
            }
        }
        Ok(Keys(out))
    }
}

fn lasting(text: &str, types: &Types) -> Vec<Edit> {
    struct V<'a>(&'a str, &'a Types, Vec<Edit>);
    impl<'ast> Visit<'ast> for V<'_> {
        fn visit_item_macro(&mut self, i: &'ast syn::ItemMacro) {
            if i.mac.path.segments.last().is_none_or(|s| s.ident != "thread_local") || !i.attrs.is_empty() {
                return;
            }
            let Ok(keys) = i.mac.parse_body::<Keys>() else { return };
            let whole = i.span().byte_range();
            let mut inner = vec![];
            for (t, e) in &keys.0 {
                if self.1.ends(t, &mut vec![]) || matches!(t, syn::Type::Reference(_)) {
                    continue;
                }
                let at = |r: std::ops::Range<usize>| r.start - whole.start..r.end - whole.start;
                let first = if let syn::Expr::Const(c) = e { c.block.span() } else { e.span() }.byte_range();
                inner.push((at(t.span().byte_range()), format!("&'static {}", &self.0[t.span().byte_range()])));
                inner.push((at(e.span().byte_range()), format!("Box::leak(Box::new({}))", &self.0[first])));
            }
            if !inner.is_empty() {
                let old = &self.0[whole.clone()];
                self.2.push((whole, format!("{}\n{old}\n{}\n{}", off(), on(), apply(old, inner))));
            }
        }
    }
    if !text.contains("thread_local!") || text.contains("Box::leak(Box::new(") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = V(text, types, vec![]);
    v.visit_file(&ast);
    v.2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(t: &str, f: impl Fn(&str) -> Vec<Edit>) -> String {
        let new = apply(t, f(t));
        syn::parse_file(&new).unwrap_or_else(|e| panic!("{e}\n{new}"));
        new
    }

    /// Yalnız `r2r_kanit`li hâli bırakır (boşluksuz).
    fn proved(t: &str) -> String {
        let t: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
        let (off, on) = (off(), on());
        let mut out = String::new();
        let mut rest = t.as_str();
        while let Some(i) = rest.find(&off) {
            out.push_str(&rest[..i]);
            let r = rest[i + off.len()..].trim_start();
            let end = if r.starts_with('{') {
                let mut d = 0;
                r.char_indices()
                    .find(|(_, c)| {
                        d += (*c == '{') as i32 - (*c == '}') as i32;
                        d == 0
                    })
                    .unwrap()
                    .0
                    + 1
            } else {
                r.find([',', ')']).unwrap() + 1
            };
            rest = &r[end..];
        }
        (out + rest).replace(&on, "").replace(' ', "")
    }

    #[test]
    fn slices_at_the_edge() {
        let t = r#"
unsafe fn read(ptr: *const u8, len: usize) -> Result<Vec<u8>, String> {
    if len == 0 || ptr.is_null() { return Ok(vec![]); }
    if len > 9 { return Err(format!("uzun {len}")); }
    Ok(unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec())
}
#[no_mangle]
pub unsafe extern "C" fn eval(id: u32, code_ptr: *const u8, code_len: usize) -> u32 { unsafe { eval2(id, code_ptr, code_len, std::ptr::null(), 0) } }
pub unsafe extern "C" fn eval2(id: u32, code_ptr: *const u8, code_len: usize, u_ptr: *const u8, u_len: usize) -> u32 {
    let u = if u_ptr.is_null() { 0 } else { match unsafe { read(u_ptr, u_len) } { Ok(_) => 1, Err(_) => 2 } };
    match unsafe { read(code_ptr, code_len) } { Ok(_) => id + u, Err(_) => 7 }
}
mod tests { fn t() { assert!(unsafe { read(std::ptr::null(), 0) }.is_ok()); let s = "a"; unsafe { eval(1, s.as_ptr(), s.len()) }; } #[test] fn bad() { unsafe { read(std::ptr::null(), 4) }.unwrap_err(); } }
"#;
        let p = proved(&done(t, slices));
        for want in [
            "fnread(ptr:&[u8])->",
            "letlen=ptr.len();",
            "if{{ptr.len()}}==0||{{ptr.is_empty()}}{",
            "Ok(unsafe{{{ptr}}}.to_vec())",
            "fneval(id:u32,code_ptr:&[u8])->u32{unsafe{{{eval2(id,code_ptr,&[])}}}}",
            "assert!(unsafe{{{read(&[])}}}.is_ok());",
            "eval(1,&s[..])",
        ] {
            assert!(p.contains(want), "{want}\n{p}");
        }
        assert!(done(t, slices).contains(&format!("{}\n#[test] fn bad()", off())));
        // Adresle hesap yapan işleve ve onu çağırana dokunulmaz.
        let t = "pub unsafe extern \"C\" fn f(p: *const u8, n: usize) -> u8 { let s = std::slice::from_raw_parts(p, n); *p.add(1) + s[0] }";
        assert_eq!(done(t, slices), t);
    }

    #[test]
    fn buffers_and_thread_values() {
        let t = r#"
pub extern "C" fn get(len: usize) -> *mut u8 { let mut buf = Vec::<u8>::with_capacity(len.max(1)); let ptr = buf.as_mut_ptr(); std::mem::forget(buf); ptr }
pub unsafe extern "C" fn put(ptr: *mut u8, len: usize) { if !ptr.is_null() { unsafe { let _ = Vec::from_raw_parts(ptr, 0, len.max(1)); } } }
"#;
        let p = proved(&done(t, given_out));
        assert!(p.contains("vec![0;len.max(1)]") && p.contains("live.swap_remove(at);") && !p.contains("from_raw_parts"), "{p}");
        let used = t.replace("if !ptr.is_null()", "note(ptr); if !ptr.is_null()");
        assert_eq!(done(&used, given_out), used);
        let t = "struct Tree { kids: Vec<Tree> }\nstruct P { a: Vec<u8> }\nthread_local! { static A: RefCell<Tree> = RefCell::new(t()); static B: RefCell<P> = const { RefCell::new(p()) }; static C: Cell<Other> = const { Cell::new(o()) }; }";
        let types = Types::of(&vec![("a.rs".into(), t.to_string())]);
        let p = proved(&done(t, |t| lasting(t, &types)));
        assert!(p.contains("staticA:&'staticRefCell<Tree>=Box::leak(Box::new(RefCell::new(t())));staticB:RefCell<P>=const{RefCell::new(p())};"), "{p}");
        assert!(p.contains("staticC:&'staticCell<Other>=Box::leak(Box::new({Cell::new(o())}));"), "{p}");
    }
}
