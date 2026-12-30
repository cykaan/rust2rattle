//! `dyn` göstericileri ve genel tipli kalıcı tablolar (anyhow'un silinmiş hata tipi). Rattle'da boyutsuz tip yok:
//! `&dyn X` bir yapı, `NonNull<dyn X>` ya da tip parametresinde `dyn X` hiç yok.

use crate::dilim::{Texts, crate_texts, items_deep, write_all};
use crate::kalici::{RATTLE, RUST};
use crate::{find_crates, uyum::off_in_rattle};
use quote::ToTokens;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) type Edit = (Range<usize>, String);

pub(crate) fn toks(t: &impl ToTokens) -> String {
    t.to_token_stream().to_string()
}

pub(crate) fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|(r, _)| std::cmp::Reverse((r.start, r.end)));
    let mut t = text.to_string();
    for (r, new) in edits {
        t.replace_range(r, &new);
    }
    t
}

pub(crate) fn words(s: &str) -> impl Iterator<Item = &str> {
    s.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty())
}

/// Her crate için `rule`'u dener; `None`: yapılacak iş yok. Derlenmezse her şey geri alınır.
pub(crate) fn each_crate(root: &Path, rule: impl Fn(&Texts, usize, &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>>) -> Vec<String> {
    each_with_root(root, &["src/lib.rs"], rule)
}

/// `each_crate`, yalnız `src/main.rs`'i olan programlarla birlikte.
pub(crate) fn each_target(root: &Path, rule: impl Fn(&Texts, usize, &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>>) -> Vec<String> {
    each_with_root(root, &["src/lib.rs", "src/main.rs"], rule)
}

fn each_with_root(root: &Path, mains: &[&str], rule: impl Fn(&Texts, usize, &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>>) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let before = crate_texts(&c.dir, &dirs);
        let Some(li) = mains.iter().find_map(|m| before.iter().position(|(f, _)| *f == c.dir.join(m))) else { continue };
        let toml = c.dir.join("Cargo.toml");
        let manifest = fs::read_to_string(&toml).ok();
        let attempt = |texts: &Texts| {
            crate::kapat::ensure_rattle_feature(&toml);
            crate::sistem::ensure_check_cfg(&toml);
            write_all(texts);
            crate::sabit::checks_ok(root, &c.pkg)
                // Kanıtlı hedefte kapanan yöntemi crate'in kendisi çağırıyorsa o hedef derlenmez.
                && (!texts.iter().any(|(_, t)| t.contains(PROOF_FEATURE))
                    || {
                        let args = crate::port::proof_args(&c.dir);
                        crate::port::cargo_ok(root, &c.pkg, &args.iter().map(String::as_str).collect::<Vec<_>>())
                    })
        };
        match rule(&before, li, &attempt) {
            Some(Ok(m)) => out.push(format!("{}: {m}", c.name)),
            Some(Err(m)) => {
                let tried: Texts = crate_texts(&c.dir, &dirs);
                crate::sargi::trace(&format!("r2r_{}", m.replace(|x: char| !x.is_ascii_alphanumeric(), "")), &c.dir, &tried);
                write_all(&before);
                if let Some(m) = manifest {
                    fs::write(&toml, m).ok();
                }
                out.push(format!("{}: {m} (derlenmedi), dokunulmadı", c.name));
            }
            None => {}
        }
    }
    out
}

pub(crate) fn run(root: &Path) -> Vec<String> {
    // Önce sınırlar: tablo kuralı da tipin kimliğini sorar.
    let mut out = each_crate(root, type_id_bounds);
    out.extend(each_crate(root, const_tables));
    out.extend(each_crate(root, lasting_tables));
    // Tablo da tipin kimliğini sorar: onu kullanan `'static` parametreler (bytes'ın `from_owner<T>`'si).
    out.extend(each_crate(root, type_id_bounds));
    out.extend(each_crate(root, drop_bounds));
    out.extend(each_crate(root, borrowed_bounds));
    out.extend(each_crate(root, missing_os_modules));
    out.extend(each_crate(root, dyn_pointers));
    out.extend(each_crate(root, deref_to_dyn));
    out.extend(each_crate(root, unsized_trait_args));
    out.extend(each_crate(root, str_keys_in_tests));
    out.extend(each_crate(root, pointer_blankets));
    out.extend(each_crate(root, unproved_self_bounds));
    out.extend(each_crate(root, hidden_constructors));
    out.extend(each_crate(root, crate::tablo::split_tables));
    out
}

// ---------------------------------------------------------------- kanıtı olmayan yöntem

/// Yalnız `.kanitli` hedefinde açık özellik (BUILD'i `port` yazar).
pub(crate) const PROOF_FEATURE: &str = "r2r_kanit";

/// `fn fork(&mut self) -> Self where Self: Rng { Self::from_rng(self) }` (rand_core), itertools'ta `take_while_ref`: Rattle derler,
/// ama ödünç alınan `self`'i sınırıyla birlikte aktarmayı kanıtlayamaz. `set_from<'a, ..> where Self: Iterator<Item = &'a mut A>`
/// de öyle. Yöntem Rattle'da kalır, yalnız kanıtlı hedefte kapanır. Çağrılan işlev o sınırı istemiyorsa ya da `self` değer olarak
/// geçiyorsa kanıtlanır, dokunulmaz.
fn unproved_self_bounds(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let words = |t: &str| t.split(|c: char| !c.is_alphanumeric() && c != '_').map(String::from).collect::<HashSet<_>>();
    // Adı çağrılanın imzası (`self` alan, yani çağıranın kendisi olabilecek yöntemler sayılmaz); bulunamazsa istiyor sayılır.
    let asks = |name: &str, bound: &str| {
        let head = format!("fn {name}");
        let heads = before.iter().flat_map(|(_, t)| t.split(head.as_str()).skip(1).filter(|r| r.starts_with(['<', '('])).collect::<Vec<_>>());
        let heads: Vec<_> = heads.filter_map(|r| r.split(['{', ';']).next().map(words)).filter(|w| !w.contains("self")).collect();
        heads.is_empty() || heads.iter().any(|w| w.contains(bound))
    };
    close_in_proof(before, li, attempt, "`where Self: Trait`", &|_, f| passes_self_bound(f, &asks))
}

fn passes_self_bound(f: &syn::TraitItemFn, asks: &dyn Fn(&str, &str) -> bool) -> bool {
    struct Passed(Vec<String>);
    impl<'v> Visit<'v> for Passed {
        fn visit_expr_call(&mut self, c: &'v syn::ExprCall) {
            // `Self::from_rng(self)`; `Next(self)` gibi kurucular değil.
            if let syn::Expr::Path(p) = &*c.func
                && let Some(s) = p.path.segments.last()
                && s.ident.to_string().starts_with(char::is_lowercase)
                && c.args.iter().any(|a| toks(a) == "self")
            {
                self.0.push(s.ident.to_string());
            }
            visit::visit_expr_call(self, c);
        }
    }
    let bounds: Vec<&syn::PathSegment> = f
        .sig
        .generics
        .where_clause
        .iter()
        .flat_map(|w| &w.predicates)
        .filter_map(|p| if let syn::WherePredicate::Type(x) = p { (toks(&x.bounded_ty) == "Self").then_some(&x.bounds) } else { None })
        .flatten()
        .filter_map(|b| if let syn::TypeParamBound::Trait(t) = b { t.path.segments.last() } else { None })
        // `core::marker::Sized` da `Sized`'dır (winnow'un bütün yöntemleri).
        .filter(|s| !["Sized", "Send", "Sync", "Unpin"].contains(&s.ident.to_string().as_str()))
        .collect();
    let lends = f.sig.generics.lifetimes().any(|l| bounds.iter().any(|s| toks(&s.arguments).contains(&format!("= & {}", toks(&l.lifetime)))));
    let borrowed = matches!(f.sig.inputs.first(), Some(syn::FnArg::Receiver(r)) if r.reference.is_some());
    let mut v = Passed(vec![]);
    if let Some(b) = &f.default {
        v.visit_block(b);
    }
    lends || borrowed && v.0.iter().any(|name| bounds.iter().any(|s| asks(name, &s.ident.to_string())))
}

/// `which`'in seçtiği hazır yöntemleri yalnız kanıtlı hedefte kapatır.
fn close_in_proof(
    before: &Texts,
    li: usize,
    attempt: &dyn Fn(&Texts) -> bool,
    why: &str,
    which: &dyn Fn(&syn::ItemTrait, &syn::TraitItemFn) -> bool,
) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut edits: Vec<Edit> = vec![];
        for it in items {
            let syn::Item::Trait(tr) = it else { continue };
            for i in &tr.items {
                let syn::TraitItem::Fn(f) = i else { continue };
                if f.default.is_none() || !which(tr, f) || crate::uyum::off_in_rattle(&f.attrs) || f.attrs.iter().any(|a| toks(a).contains(PROOF_FEATURE)) {
                    continue;
                }
                let r = f.span().byte_range().start;
                let first = f.attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(r).min(r);
                edits.push((first..first, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))] // rattle-tr: Rattle derler, kanıtlayamaz; yalnız kanıtlı hedefte kapalı\n    ")));
                n += 1;
            }
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("kanıtsız hazır yöntemler ayrılamadı"));
    }
    Some(Ok(format!("{n} hazır yöntem ({why}) yalnız kanıtlı hedefte kapalı")))
}

/// `#[doc(hidden)] pub fn constructor_for_capacity(..) -> TinyVecConstructor<A> { .. Inline(TinyVec::Inline) .. }`
/// (tinyvec; makrosunun iç yardımcısı): genel bir enum'un kurucusunu fonksiyon göstericisi olarak saklar. Rattle derler,
/// ama "no proof can be generated yet for a pointer to a function that needs `T` .. to last". Yalnız gizli yardımcılar kapanır.
fn hidden_constructors(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut variants: HashSet<String> = HashSet::new();
    for (_, t) in before {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for it in items {
            if let syn::Item::Enum(e) = it
                && e.generics.type_params().next().is_some()
            {
                variants.extend(e.variants.iter().filter(|v| matches!(v.fields, syn::Fields::Unnamed(_))).map(|v| format!("{}::{}", e.ident, v.ident)));
            }
        }
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let edits = hidden_constructor_edits(t, &variants);
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("gizli kurucu yardımcıları ayrılamadı"));
    }
    Some(Ok(format!("{n} gizli yardımcı (genel enum kurucusunu fonksiyon olarak saklıyor) yalnız kanıtlı hedefte kapalı")))
}

fn hidden_constructor_edits(text: &str, variants: &HashSet<String>) -> Vec<Edit> {
    struct Passed<'a>(&'a HashSet<String>, bool);
    impl<'v> syn::visit::Visit<'v> for Passed<'_> {
        fn visit_expr_call(&mut self, c: &'v syn::ExprCall) {
            self.1 |= c.args.iter().any(|a| matches!(a, syn::Expr::Path(p) if self.0.contains(&toks(&p.path).replace(' ', ""))));
            syn::visit::visit_expr_call(self, c);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut edits: Vec<Edit> = vec![];
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        if i.trait_.is_some() {
            continue;
        }
        for f in &i.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            let hidden = f.attrs.iter().any(|a| toks(a).replace(' ', "").contains("doc(hidden)"));
            if !hidden || crate::uyum::off_in_rattle(&f.attrs) || f.attrs.iter().any(|a| toks(a).contains(PROOF_FEATURE)) {
                continue;
            }
            let mut p = Passed(variants, false);
            syn::visit::Visit::visit_block(&mut p, &f.block);
            if p.1 {
                let r = f.span().byte_range().start;
                let first = f.attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(r).min(r);
                edits.push((first..first, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))] // rattle-tr: Rattle derler, kanıtlayamaz; yalnız kanıtlı hedefte kapalı\n    ")));
            }
        }
    }
    edits
}

/// Öbür kuralların yazdığı `slice::from_raw_parts`'lara da bakar, o yüzden en sonda.
pub(crate) fn late(root: &Path) -> Vec<String> {
    each_crate(root, unused_casts)
}

/// `pub fn from_slice_unchecked(v: &[u8]) -> &[Level] { .. slice::from_raw_parts(v.as_ptr() as *const Level, v.len()) }`
/// (unicode-bidi): ham gösterici dönüşümü elle kanıt ister. Crate'in kendisi hiç çağırmıyorsa kanıtlı hedefte bulunmaz;
/// çağıran bir bağımlı orada derlenmez, yani eksik sessiz kalmaz.
fn unused_casts(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let all: String = before.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    let mut texts = before.clone();
    let mut names = vec![];
    for (_, t) in &mut texts {
        let edits = unused_cast_edits(t, &all, &mut names);
        *t = apply(t, edits);
    }
    if names.is_empty() {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("kullanılmayan ham dilim dönüşümü ayrılamadı"));
    }
    Some(Ok(format!("ham dilim dönüşümü yapan, crate içinde çağrılmayan işlev yalnız kanıtlı hedefte kapalı: `{}`", names.join("`, `"))))
}

fn unused_cast_edits(text: &str, all: &str, names: &mut Vec<String>) -> Vec<Edit> {
    if !text.contains("from_raw_parts(") {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut edits = vec![];
    for it in items {
        let syn::Item::Impl(i) = it else { continue };
        if i.trait_.is_some() {
            continue;
        }
        for f in &i.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            let (name, body) = (f.sig.ident.to_string(), toks(&f.block).replace(' ', ""));
            let cast = body.contains("slice::from_raw_parts(") && body.contains(".as_ptr()as*const") && f.sig.unsafety.is_none();
            let own = |n: &str| words(all).filter(|w| *w == n).count();
            // Belge yorumundaki ad da sayılır: emin olunmayan kapatılmaz.
            if !cast || own(&name) != 1 || crate::uyum::off_in_rattle(&f.attrs) || f.attrs.iter().any(|a| toks(a).contains(PROOF_FEATURE)) {
                continue;
            }
            let at = crate::sargi::start_of(&f.attrs, f.span());
            edits.push((at..at, format!("#[cfg(not(feature = \"{PROOF_FEATURE}\"))] // rattle-tr: ham gösterici dönüşümü elle kanıt ister; yalnız kanıtlı hedefte kapalı\n    ")));
            names.push(name);
        }
    }
    edits
}

/// Özelliği `Cargo.toml`'a yazar.
pub(crate) fn proof_feature(before: &Texts, li: usize) -> Option<()> {
    let toml = before[li].0.parent().and_then(Path::parent).map(|d| d.join("Cargo.toml"))?;
    crate::kapat::ensure_rattle_feature(&toml);
    if let Ok(m) = fs::read_to_string(&toml)
        && !m.contains(PROOF_FEATURE)
    {
        fs::write(&toml, m.replacen("[features]\n", &format!("[features]\n{PROOF_FEATURE} = []\n"), 1)).ok();
    }
    Some(())
}

// ---------------------------------------------------------------- göstericilere genel impl

/// `impl<R: DerefMut> TryRng for R where R::Target: TryRng` (rand_core): Rattle'da `&mut T`'nin `Deref`'i yerleşik
/// işlem, trait impl'i değil; genel impl göstericilere uygulanmaz. Rattle'da gösterici başına ayrı impl yazılır:
/// `&mut T` ve `Box<T>` (`Deref` ise `&T`, `Rc<T>`, `Arc<T>` de). Gövdedeki `self.deref_mut()` → `(&mut **self)`.
fn pointer_blankets(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let build = |rust: &str, rattle: &str, std_: &str| {
        let mut texts = before.clone();
        let mut n = 0;
        for (_, t) in &mut texts {
            let Ok(ast) = syn::parse_file(t) else { continue };
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            let mut edits: Vec<Edit> = vec![];
            for it in items {
                let syn::Item::Impl(i) = it else { continue };
                if off_in_rattle(&i.attrs) {
                    continue;
                }
                let Some((param, unique, bounds)) = pointer_blanket(i) else { continue };
                let pinned = toks(&i.self_ty) != param;
                let others: String = i.generics.params.iter().filter(|p| !matches!(p, syn::GenericParam::Type(t) if t.ident == param)).map(|p| format!("{}, ", toks(p))).collect();
                let whole = i.span().byte_range();
                let start = i.attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(whole.start).min(whole.start);
                let body_at = i.brace_token.span.open().byte_range().start;
                // `<P as ops::Deref>::Target` = `P::Target`.
                let mut raw = t[body_at..whole.end].to_string();
                for d in ["ops::Deref", "Deref", "core::ops::Deref", "std::ops::Deref"] {
                    raw = raw.replace(&format!("<{param} as {d}>::Target"), &format!("{param}::Target"));
                }
                let body = target_paths(&raw, &param).replace("self.deref_mut()", "(&mut **self)").replace("self.deref()", "(&**self)");
                // `Pin::as_ref` Rattle'ın `PinBox`'ında yok; `Deref` ikisinde de var (http-body).
                let body = if pinned { body.replace("self.as_ref().", "(**self).") } else { body };
                let attrs = i.attrs.iter().map(toks).collect::<Vec<_>>().join("\n");
                let tr = target_paths(&toks(&i.trait_.as_ref().unwrap().1), &param);
                let un = if i.unsafety.is_some() { "unsafe " } else { "" };
                let mut kinds = vec!["&'r2r mut R2rT".to_string(), format!("::{std_}::boxed::Box<R2rT>")];
                if !unique {
                    kinds.insert(0, "&'r2r R2rT".into());
                    kinds.push(format!("::{std_}::rc::Rc<R2rT>"));
                    kinds.push(format!("::{std_}::sync::Arc<R2rT>"));
                }
                if pinned {
                    // Rattle'da `Pin<P>` bir takma ad; `Pin<&mut T>` ve `Pin<Box<T>>` ayrı tipler (futures-core).
                    kinds = kinds.into_iter().filter(|k| !k.contains("::rc::") && !k.contains("::sync::")).map(|k| format!("::core::pin::Pin<{k}>")).collect();
                }
                let mut twins = String::new();
                for k in kinds {
                    let lt = if k.contains("'r2r") { "'r2r, " } else { "" };
                    twins.push_str(&format!("\n{rattle}\n{attrs}\n{un}impl<{lt}{others}R2rT: ?Sized + {bounds}> {tr} for {k} {body}\n"));
                }
                edits.push((start..start, format!("{rust} // rattle-tr: göstericiye genel impl Rattle'da tek tek yazılır (rust2rattle)\n")));
                edits.push((whole.end..whole.end, format!("\n{twins}")));
                n += 1;
            }
            *t = apply(t, edits);
        }
        (texts, n)
    };
    let (mut trial, n) = build("#[cfg(any())]", "", "__r2r_deneme");
    if n == 0 {
        return None;
    }
    let failed = Some(Err("göstericiye genel impl tek tek yazılamadı"));
    let h = crate::kuresel::header_end(&trial[li].1);
    trial[li].1.insert_str(h, "extern crate std as __r2r_deneme;\n");
    // Denemede özgün impl kapalı, onun `use`'ları boşta kalır: uyarı hata sayılmasın (http-body'nin testi).
    for (_, t) in &mut trial {
        *t = t.replace("deny(warnings", "warn(warnings");
    }
    if !attempt(&trial) {
        return failed;
    }
    let (done, _) = build(RUST, RATTLE, "__r2r_std");
    write_all(&done);
    crate::kuresel::ensure_std_for_rattle(&done[li].0);
    let last: Texts = done.iter().map(|(f, _)| (f.clone(), fs::read_to_string(f).unwrap_or_default())).collect();
    if !attempt(&last) {
        return failed;
    }
    Some(Ok(format!("{n} göstericiye genel impl (`impl<R: DerefMut> .. for R`) Rattle'da gösterici başına yazıldı")))
}

/// (tip parametresi, `DerefMut` mı, `R::Target`'ın sınırları); başka sınırı ya da parametresi olan impl kapsam dışı.
fn pointer_blanket(i: &syn::ItemImpl) -> Option<(String, bool, String)> {
    i.trait_.as_ref()?;
    let ty = toks(&i.self_ty);
    let pinned = ty.strip_prefix("Pin < ").and_then(|t| t.strip_suffix(" >"));
    let param = pinned.unwrap_or(&ty).to_string();
    if (pinned.is_none() && i.generics.params.len() != 1) || !type_params(&i.generics).contains(&param) {
        return None;
    }
    let mut own: Vec<String> = i.generics.type_params().flat_map(|p| p.bounds.iter().map(toks)).collect();
    let mut target = vec![];
    for p in i.generics.where_clause.iter().flat_map(|w| &w.predicates) {
        let syn::WherePredicate::Type(t) = p else { return None };
        let ty = toks(&t.bounded_ty);
        if ty == param {
            own.extend(t.bounds.iter().map(toks));
        } else if ty == format!("{param} :: Target") {
            target.extend(t.bounds.iter().map(toks));
        } else {
            return None;
        }
    }
    if pinned.is_some() {
        own.retain(|b| words(b).last() != Some("Unpin"));
    }
    let [one] = &own[..] else { return None };
    let unique = match words(one).last()? {
        "DerefMut" => true,
        "Deref" => false,
        _ => return None,
    };
    if one.contains('<') || target.is_empty() {
        return None;
    }
    Some((param, unique, target.join(" + ")))
}

/// `R::Target` → `R2rT` (boşluklu belirteç biçimi dahil).
fn target_paths(s: &str, param: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(param) {
        let before_ok = !rest[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
        let after = &rest[i + param.len()..];
        let tail = after.trim_start().strip_prefix("::").map(str::trim_start).and_then(|x| x.strip_prefix("Target"));
        match tail {
            Some(x) if before_ok && !x.starts_with(|c: char| c.is_alphanumeric() || c == '_') => {
                out.push_str(&rest[..i]);
                out.push_str("R2rT");
                rest = x;
            }
            _ => {
                out.push_str(&rest[..i + param.len()]);
                rest = after;
            }
        }
    }
    out + rest
}

// ---------------------------------------------------------------- tipin kimliği

/// `TypeId::of::<E>()` için Rattle'da `E: 'static` yetmez: "Generic code has to ask for `T: Any`". Rust'ta her
/// `'static` tip `Any`'dir, yani sınır aynı kalır; iki derlemede de yazılır. Yalnız `TypeId::of` kullanan crate.
fn type_id_bounds(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    // Kapanış tutabilen tip (`F: Fn(..)` ve `F`'nin uyguladığı kendi trait'i): Rattle'da kapanış `Any` değildir.
    let callable = |b: &str| matches!(b, "Fn" | "FnMut" | "FnOnce");
    let mut closures: HashSet<String> = HashSet::new();
    // (trait, ilişkili tip): genel impl onu `T: Any` olarak kullanıyor.
    let mut carried: HashSet<(String, String)> = HashSet::new();
    for (_, t) in before {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for i in items {
            let syn::Item::Impl(i) = i else { continue };
            let Some(tr) = i.trait_.as_ref().and_then(|t| t.1.segments.last()) else { continue };
            if i.generics.type_params().any(|p| crate::metinsi::bounds_of(&i.generics, &p.ident.to_string()).iter().any(|b| callable(b))) {
                closures.insert(tr.ident.to_string());
            }
            for p in i.generics.where_clause.iter().flat_map(|w| &w.predicates) {
                let syn::WherePredicate::Type(p) = p else { continue };
                for b in &p.bounds {
                    let syn::TypeParamBound::Trait(b) = b else { continue };
                    let Some(s) = b.path.segments.last() else { continue };
                    let syn::PathArguments::AngleBracketed(a) = &s.arguments else { continue };
                    for x in &a.args {
                        if let syn::GenericArgument::AssocType(x) = x
                            && crate::metinsi::bounds_of(&i.generics, &toks(&x.ty)).iter().any(|b| b == "Any")
                        {
                            carried.insert((s.ident.to_string(), x.ident.to_string()));
                        }
                    }
                }
            }
        }
    }
    carried.retain(|(t, _)| closures.contains(t));
    struct Bounds<'a>(Vec<Edit>, &'a HashSet<String>, &'a HashSet<(String, String)>);
    impl Bounds<'_> {
        /// `name`'in sınırlarının sonuna, `'static` yazmasa da.
        fn force(&mut self, g: &syn::Generics, name: &str) {
            if crate::metinsi::bounds_of(g, name).iter().any(|b| b == "Any") {
                return;
            }
            let own = g.type_params().find(|p| p.ident == name).and_then(|p| p.bounds.last());
            let wh = g.where_clause.iter().flat_map(|w| &w.predicates).find_map(|p| {
                if let syn::WherePredicate::Type(t) = p
                    && toks(&t.bounded_ty) == name
                {
                    t.bounds.last()
                } else {
                    None
                }
            });
            if let Some(b) = own.or(wh) {
                let end = b.span().byte_range().end;
                if !self.0.iter().any(|(r, _)| r.start == end) {
                    self.0.push((end..end, " + ::core::any::Any".into()));
                }
            }
        }
        fn may_be_closure(&self, g: &syn::Generics, name: &str) -> bool {
            crate::metinsi::bounds_of(g, name).iter().any(|b| matches!(b.as_str(), "Fn" | "FnMut" | "FnOnce") || self.1.contains(b))
        }
        fn add(&mut self, bounds: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>) {
            let last = bounds.iter().find(|b| matches!(b, syn::TypeParamBound::Lifetime(l) if l.ident == "static"));
            let has = bounds.iter().any(|b| words(&toks(b)).any(|w| w == "Any"));
            if let Some(b) = last
                && !has
            {
                let end = b.span().byte_range().end;
                self.0.push((end..end, " + ::core::any::Any".into()));
            }
        }
    }
    impl<'ast> Visit<'ast> for Bounds<'_> {
        fn visit_item_trait(&mut self, t: &'ast syn::ItemTrait) {
            for i in &t.items {
                if let syn::TraitItem::Type(a) = i
                    && self.2.contains(&(t.ident.to_string(), a.ident.to_string()))
                    && let Some(b) = a.bounds.last()
                    && !a.bounds.iter().any(|b| words(&toks(b)).any(|w| w == "Any"))
                {
                    let end = b.span().byte_range().end;
                    self.0.push((end..end, " + ::core::any::Any".into()));
                }
            }
            syn::visit::visit_item_trait(self, t);
        }
        fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
            syn::visit::visit_item_impl(self, i);
            let Some(tr) = i.trait_.as_ref().and_then(|t| t.1.segments.last()).map(|s| s.ident.to_string()) else { return };
            for x in &i.items {
                if let syn::ImplItem::Type(a) = x
                    && self.2.contains(&(tr.clone(), a.ident.to_string()))
                {
                    self.force(&i.generics, &toks(&a.ty));
                }
            }
        }
        fn visit_generics(&mut self, g: &'ast syn::Generics) {
            for p in g.type_params().filter(|p| !self.may_be_closure(g, &p.ident.to_string())).collect::<Vec<_>>() {
                self.add(&p.bounds);
            }
            let params = type_params(g);
            for p in g.where_clause.iter().flat_map(|w| &w.predicates) {
                if let syn::WherePredicate::Type(t) = p
                    && params.contains(&toks(&t.bounded_ty))
                    && !self.may_be_closure(g, &toks(&t.bounded_ty))
                {
                    self.add(&t.bounds);
                }
            }
        }
    }
    if !before.iter().any(|(_, t)| t.contains("TypeId::of::<") || t.contains("__r2r_tablo!(")) {
        return None;
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut b = Bounds(vec![], &closures, &carried);
        b.visit_file(&ast);
        n += b.0.len();
        *t = apply(t, b.0);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("`'static` tip parametrelerine `Any` eklenemedi"));
    }
    Some(Ok(format!("{n} `'static` tip parametresi sınırına `Any` yazıldı (Rust'ta aynı anlam)")))
}

// ---------------------------------------------------------------- testlerde dize anahtar

/// Testte `let key = "a key"; a[key]`: `Index<&Q>`'da `Q = str` olur, Rattle tip parametresini boyutsuz almaz.
/// `a[&key]`'de `Q = &str`; `HashMap<&str, _>`'ta aynı girdi. Yalnız `#[cfg(test)]` modülleri; derlenmezse kalır.
fn str_keys_in_tests(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    #[derive(Default)]
    struct Keys {
        text: HashSet<String>,
        found: Vec<Edit>,
    }
    impl Keys {
        fn key(&mut self, e: &syn::Expr) {
            if let syn::Expr::Path(p) = e
                && p.path.get_ident().is_some_and(|i| self.text.contains(&i.to_string()))
            {
                let r = e.span().byte_range();
                self.found.push((r.start..r.start, "&".into()));
            }
        }
    }
    impl<'ast> Visit<'ast> for Keys {
        fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
            let outer = std::mem::take(&mut self.text);
            syn::visit::visit_item_fn(self, f);
            self.text = outer;
        }
        fn visit_local(&mut self, l: &'ast syn::Local) {
            if let syn::Pat::Ident(p) = &l.pat
                && let Some(i) = &l.init
            {
                let is_text = matches!(&*i.expr, syn::Expr::Lit(x) if matches!(x.lit, syn::Lit::Str(_)));
                if is_text {
                    self.text.insert(p.ident.to_string());
                } else {
                    self.text.remove(&p.ident.to_string());
                }
            }
            syn::visit::visit_local(self, l);
        }
        fn visit_expr_index(&mut self, i: &'ast syn::ExprIndex) {
            self.key(&i.index);
            syn::visit::visit_expr_index(self, i);
        }
        fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
            if ["contains_key", "get", "get_mut", "remove", "contains"].iter().any(|n| m.method == n) && m.args.len() == 1 {
                self.key(&m.args[0]);
            }
            syn::visit::visit_expr_method_call(self, m);
        }
        fn visit_macro(&mut self, m: &'ast syn::Macro) {
            // `assert!(!a.contains_key(key))`, `assert_eq!(a[key], v)`
            if m.path.segments.last().is_some_and(|s| s.ident.to_string().starts_with("assert"))
                && let Ok(args) = m.parse_body_with(syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated)
            {
                args.iter().for_each(|a| self.visit_expr(a));
            }
        }
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut k = Keys::default();
        for it in items {
            if let syn::Item::Mod(m) = it
                && m.content.is_some()
                && m.attrs.iter().any(|a| toks(a) == "# [cfg (test)]")
                && !off_in_rattle(&m.attrs)
            {
                k.visit_item_mod(m);
            }
        }
        k.found.sort_by_key(|(r, _)| r.start);
        k.found.dedup();
        n += k.found.len();
        *t = apply(t, k.found);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("testlerdeki dize anahtarlar"));
    }
    Some(Ok(format!("testlerde {n} dize anahtar başvuruyla (`a[&key]`)")))
}

// ---------------------------------------------------------------- genel tipli kalıcı tablo

/// `($t; (tipler); ifade)`: Rattle'da "a lasting borrow of a generic value" geçicidir. Tablo her tip için bir kez
/// kurulup saklanır (adresi hep aynı, sayısı programdaki tip sayısı kadar).
const TABLE_ARM: &str = "($t:ty, ($($g:ty),*), $e:expr) => {{
        static TABLOLAR: ::__r2r_std::sync::Mutex<Option<::__r2r_std::collections::BTreeMap<::__r2r_std::any::TypeId, &'static $t>>> =
            ::__r2r_std::sync::Mutex::new(None);
        let tip = ::__r2r_std::any::TypeId::of::<($($g,)*)>();
        let mut kilit = match TABLOLAR.lock() {
            Ok(k) => k,
            Err(e) => e.into_inner(),
        };
        let mut tablolar = kilit.take().unwrap_or_default();
        let bulunan = tablolar.get(&tip).copied();
        let tablo: &'static $t = match bulunan {
            Some(x) => x,
            None => {
                let x: &'static $t = ::__r2r_std::boxed::Box::leak(::__r2r_std::boxed::Box::new($e));
                tablolar.insert(tip, x);
                x
            }
        };
        *kilit = Some(tablolar);
        tablo
    }};";

/// Genel bir fonksiyonda, alanları yalnız yol olan ve o fonksiyonun tip parametresini anan `&Yapi { a: f::<E> }`.
struct Tables {
    params: Vec<HashSet<String>>,
    found: Vec<(Range<usize>, Range<usize>, String, Vec<String>)>,
}

fn type_params(g: &syn::Generics) -> HashSet<String> {
    g.type_params().map(|p| p.ident.to_string()).collect()
}

impl<'ast> Visit<'ast> for Tables {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if !off_in_rattle(&f.attrs) {
            // Gövdedeki öğe dıştaki parametreleri göremez: yalnız kendisininkiler.
            let outer = std::mem::replace(&mut self.params, vec![type_params(&f.sig.generics)]);
            syn::visit::visit_item_fn(self, f);
            self.params = outer;
        }
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        if !off_in_rattle(&i.attrs) {
            let outer = std::mem::replace(&mut self.params, vec![type_params(&i.generics)]);
            syn::visit::visit_item_impl(self, i);
            self.params = outer;
        }
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !off_in_rattle(&f.attrs) {
            self.params.push(type_params(&f.sig.generics));
            syn::visit::visit_impl_item_fn(self, f);
            self.params.pop();
        }
    }
    fn visit_expr_reference(&mut self, r: &'ast syn::ExprReference) {
        if r.mutability.is_none()
            && let syn::Expr::Struct(s) = &*r.expr
            && s.rest.is_none()
            && !s.fields.is_empty()
            && s.fields.iter().all(|f| matches!(f.expr, syn::Expr::Path(_)))
        {
            let used: BTreeSet<String> = s
                .fields
                .iter()
                .filter(|f| toks(&f.expr).contains(":: <"))
                .flat_map(|f| words(&toks(&f.expr)).map(String::from).collect::<Vec<_>>())
                .filter(|w| self.params.iter().any(|p| p.contains(w)))
                .collect();
            if !used.is_empty() {
                self.found.push((r.span().byte_range(), s.span().byte_range(), toks(&s.path), used.into_iter().collect()));
                return;
            }
        }
        syn::visit::visit_expr_reference(self, r);
    }
}

/// `impl<T> Owned<T> { const VTABLE: Vtable = Vtable { clone: owned_clone::<T>, .. }; }` ve `&Owned::<T>::VTABLE`
/// (bytes): Rattle'da sabit tip parametresine bağlı olamaz. Değer kullanıldığı yere yazılır (Rust'ta da aynı
/// kalıcı ödünç); genel tablo kuralı oradan alır.
fn const_tables(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    // (tip, sabit) → (tip parametreleri, değer, yeri)
    let mut found: BTreeMap<(String, String), (Vec<String>, syn::Expr, usize, Range<usize>)> = BTreeMap::new();
    for (k, (_, t)) in before.iter().enumerate() {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        for it in items {
            let syn::Item::Impl(i) = it else { continue };
            let syn::Type::Path(ty) = &*i.self_ty else { continue };
            if i.trait_.is_some() || i.generics.type_params().next().is_none() {
                continue;
            }
            let params: Vec<String> = i.generics.type_params().map(|p| p.ident.to_string()).collect();
            for x in &i.items {
                let syn::ImplItem::Const(c) = x else { continue };
                if matches!(c.vis, syn::Visibility::Inherited) && matches!(c.expr, syn::Expr::Struct(_)) && words(&toks(&c.expr)).any(|w| params.iter().any(|p| p == w)) {
                    let name = ty.path.segments.last().map(|s| s.ident.to_string()).unwrap_or_default();
                    found.insert((name, c.ident.to_string()), (params.clone(), c.expr.clone(), k, c.span().byte_range()));
                }
            }
        }
    }
    if found.is_empty() {
        return None;
    }
    /// Tip parametresi → verilen tip.
    struct Put<'a>(&'a [String], &'a [syn::Type]);
    impl syn::visit_mut::VisitMut for Put<'_> {
        fn visit_type_mut(&mut self, t: &mut syn::Type) {
            if let syn::Type::Path(p) = t
                && let Some(k) = p.path.get_ident().and_then(|i| self.0.iter().position(|x| i == x))
            {
                *t = self.1[k].clone();
                return;
            }
            syn::visit_mut::visit_type_mut(self, t);
        }
    }
    type Found = BTreeMap<(String, String), (Vec<String>, syn::Expr, usize, Range<usize>)>;
    struct Uses<'a>(&'a Found, Vec<Edit>);
    impl<'ast> Visit<'ast> for Uses<'_> {
        fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
            let s: Vec<&syn::PathSegment> = e.path.segments.iter().collect();
            if let [.., ty, c] = &s[..]
                && let Some((params, value, _, _)) = self.0.get(&(ty.ident.to_string(), c.ident.to_string()))
                && let syn::PathArguments::AngleBracketed(a) = &ty.arguments
            {
                let given: Vec<syn::Type> = a.args.iter().filter_map(|x| if let syn::GenericArgument::Type(t) = x { Some(t.clone()) } else { None }).collect();
                if given.len() == params.len() {
                    let mut v = value.clone();
                    syn::visit_mut::VisitMut::visit_expr_mut(&mut Put(params, &given), &mut v);
                    self.1.push((e.span().byte_range(), toks(&v)));
                }
            }
        }
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (k, (_, t)) in texts.iter_mut().enumerate() {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut u = Uses(&found, vec![]);
        u.visit_file(&ast);
        n += u.1.len();
        u.1.extend(found.values().filter(|v| v.2 == k).map(|v| (v.3.clone(), String::new())));
        *t = apply(t, u.1);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("tip parametresine bağlı sabit tablo yerine yazılamadı"));
    }
    Some(Ok(format!("tip parametresine bağlı {} sabit tablo kullanıldığı {n} yere yazıldı", found.len())))
}

/// `fn iter(&self) -> Either<<&L as IntoIterator>::IntoIter, ..> where for<'a> &'a L: IntoIterator` (either):
/// `for<..>` sınırının ilişkili tipi Rattle'da başlıkta desteklenmiyor. Rattle'da ömür adıyla yazılır:
/// `fn iter<'r2r>(&'r2r self) where &'r2r L: IntoIterator`.
fn borrowed_bounds(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    struct Fns<'a>(&'a str, Vec<Edit>, usize);
    impl<'ast> Visit<'ast> for Fns<'_> {
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            if let Some(twin) = named(self.0, f) {
                let at = crate::sargi::start_of(&f.attrs, f.span());
                self.1.push((at..at, "#[cfg(not(feature = \"rattle\"))]\n    ".into()));
                let end = f.span().byte_range().end;
                self.1.push((
                    end..end,
                    format!(
                        "\n\n    // rattle-tr: `for<'a> &'a T: ..` sınırının ilişkili tipi Rattle'da desteklenmiyor; ömür adıyla\n    #[cfg(feature = \"rattle\")]\n    {twin}"
                    ),
                ));
                self.2 += 1;
            }
        }
    }
    /// Alıcının ömrü adlandırılmış ikiz.
    fn named(text: &str, f: &syn::ImplItemFn) -> Option<String> {
        if off_in_rattle(&f.attrs) || f.attrs.iter().any(|a| toks(a).contains("feature = \"rattle\"")) {
            return None;
        }
        let r = f.sig.receiver()?;
        let (amp, None) = r.reference.as_ref()? else { return None };
        // Dönüş tipinde ilişkili tip yoksa sınır olduğu gibi desteklenir.
        let syn::ReturnType::Type(_, out) = &f.sig.output else { return None };
        if !toks(out).contains(" as ") {
            return None;
        }
        let base = f.span().byte_range().start;
        let mut edits: Vec<Edit> = vec![];
        for p in &f.sig.generics.where_clause.as_ref()?.predicates {
            let syn::WherePredicate::Type(t) = p else { continue };
            let Some(l) = &t.lifetimes else { continue };
            let [syn::GenericParam::Lifetime(a)] = &l.lifetimes.iter().collect::<Vec<_>>()[..] else { return None };
            if !matches!(&t.bounded_ty, syn::Type::Reference(r) if r.lifetime.as_ref() == Some(&a.lifetime)) {
                return None;
            }
            let whole = p.span().byte_range();
            let from = l.span().byte_range().end;
            let named = text[from..whole.end].trim_start().replace(&format!("{} ", a.lifetime), "'r2r ");
            edits.push((whole, named));
        }
        if edits.is_empty() {
            return None;
        }
        let amp = amp.span().byte_range().end;
        edits.push((amp..amp, "'r2r ".into()));
        // Dönüş tipindeki adsız ömürler alıcınınki.
        struct Refs(Vec<usize>);
        impl<'ast> Visit<'ast> for Refs {
            fn visit_type_reference(&mut self, r: &'ast syn::TypeReference) {
                if r.lifetime.is_none() {
                    self.0.push(r.and_token.span().byte_range().end);
                }
                syn::visit::visit_type_reference(self, r);
            }
        }
        let mut refs = Refs(vec![]);
        refs.visit_type(out);
        edits.extend(refs.0.into_iter().map(|p| (p..p, "'r2r ".to_string())));
        match f.sig.generics.lt_token {
            Some(lt) => {
                let p = lt.span().byte_range().end;
                edits.push((p..p, "'r2r, ".into()));
            }
            None => {
                let p = f.sig.ident.span().byte_range().end;
                edits.push((p..p, "<'r2r>".into()));
            }
        }
        // Belge yorumları özgün yöntemde kalır; öbür öznitelikler kopyalanır.
        let start = f.attrs.iter().filter(|a| a.path().is_ident("doc")).map(|a| a.span().byte_range().end).max().unwrap_or(base);
        let end = f.span().byte_range().end;
        let edits = edits.into_iter().map(|(r, n)| (r.start - start..r.end - start, n)).collect();
        Some(apply(&text[start..end], edits).trim_start().to_string())
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut v = Fns(t, vec![], 0);
        v.visit_file(&ast);
        n += v.2;
        let edits = v.1;
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("`for<'a> &'a T` sınırlı yöntem ömür adıyla yazılamadı"));
    }
    Some(Ok(format!("`for<'a> &'a T` sınırlı {n} yöntem Rattle'da ömür adıyla")))
}

/// Rattle'ın std'sinde olmayan `std::os` modülleri (`rattle/library/std/src/os`: fd, linux::{fs, net}, raw,
/// unix::{ffi, fs, io, net, prelude}).
fn missing_os(path: &str) -> bool {
    let p = path.replace(' ', "");
    let p = p.trim_start_matches("::");
    ["std::os::unix::thread", "std::os::unix::process", "std::os::linux::process", "std::os::linux::thread", "std::os::linux::raw"]
        .iter()
        .any(|m| p.strip_prefix(m).is_some_and(|r| r.is_empty() || r.starts_with("::")))
}

/// `#[cfg(unix)] mod unix { use std::os::unix::thread::{JoinHandleExt, RawPthread}; impl JoinHandleExt for .. }`
/// (crossbeam-utils): modül Rattle'ın std'sinde yok; onu içe aktaran iç modül Rattle'da kapanır.
fn missing_os_modules(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    fn uses_missing(t: &syn::UseTree, at: &str) -> bool {
        match t {
            syn::UseTree::Path(p) => uses_missing(&p.tree, &format!("{at}{}::", p.ident)),
            syn::UseTree::Group(g) => g.items.iter().any(|t| uses_missing(t, at)),
            syn::UseTree::Name(n) => missing_os(&format!("{at}{}", n.ident)),
            syn::UseTree::Rename(r) => missing_os(&format!("{at}{}", r.ident)),
            syn::UseTree::Glob(_) => missing_os(at.trim_end_matches("::")),
        }
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut edits: Vec<Edit> = vec![];
        for it in items {
            let syn::Item::Mod(m) = it else { continue };
            let Some((_, inner)) = &m.content else { continue };
            if off_in_rattle(&m.attrs) || !inner.iter().any(|i| matches!(i, syn::Item::Use(u) if !off_in_rattle(&u.attrs) && uses_missing(&u.tree, ""))) {
                continue;
            }
            let at = crate::sargi::start_of(&m.attrs, m.span());
            edits.push((at..at, "#[cfg(not(feature = \"rattle\"))] // rattle-tr: kullandığı `std::os` modülü Rattle'da yok\n".into()));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("Rattle'da olmayan `std::os` modülünü kullanan modül kapatılamadı"));
    }
    Some(Ok(format!("Rattle'da olmayan `std::os` modülünü kullanan {n} modül kapalı")))
}

/// `impl<T: ?Sized + Drop> Index<usize> for DetectDrop<T>` (pin-project-lite): Rattle'da her tip `Drop`, bu sınır
/// yazılamaz. Yalnız `Drop`'u elle yazılmış tipi ayırmaya yarar; Rattle'da kapanır.
fn drop_bounds(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let mut edits: Vec<Edit> = vec![];
        for it in items {
            let syn::Item::Impl(i) = it else { continue };
            let bounded = |b: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>| {
                b.iter().any(|b| matches!(b, syn::TypeParamBound::Trait(t) if t.path.segments.last().is_some_and(|s| s.ident == "Drop")))
            };
            if off_in_rattle(&i.attrs) || !i.generics.type_params().any(|p| bounded(&p.bounds)) {
                continue;
            }
            let at = crate::sargi::start_of(&i.attrs, i.span());
            edits.push((at..at, format!("{RUST} // rattle-tr: Rattle'da her tip `Drop`, sınır olarak yazılamıyor\n    ")));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    if !attempt(&texts) {
        return Some(Err("`Drop` sınırlı impl kapatılamadı"));
    }
    Some(Ok(format!("{n} `Drop` sınırlı impl Rattle'da kapalı")))
}

/// E0310 "the parameter type `T` may not live long enough": önerilen `: 'static`.
fn static_bound(dir: &Path, m: &serde_json::Value) -> Option<crate::sargi::Fix> {
    if m.get("code")?.get("code")?.as_str()? != "E0310" {
        return None;
    }
    let s = m
        .get("children")?
        .as_array()?
        .iter()
        .flat_map(|c| c.get("spans").and_then(|s| s.as_array()).cloned().unwrap_or_default())
        .find(|s| s.get("suggested_replacement").and_then(|x| x.as_str()).is_some_and(|x| x.contains("'static")))?;
    let at = (s.get("byte_start")?.as_u64()? as usize, s.get("byte_end")?.as_u64()? as usize);
    let new = s.get("suggested_replacement")?.as_str()?.replace("'static", "'static + ::core::any::Any");
    Some((crate::sargi::named(dir, s.get("file_name")?.as_str()?)?, at, new))
}

fn lasting_tables(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    if before[li].1.contains("macro_rules! __r2r_tablo") {
        return None;
    }
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut v = Tables { params: vec![], found: vec![] };
        v.visit_file(&ast);
        n += v.found.len();
        let edits = v.found.into_iter().map(|(whole, value, ty, gs)| (whole, format!("__r2r_tablo!({ty}, ({}), {})", gs.join(", "), &t[value]))).collect();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    let with = |head: String| {
        let mut x = texts.clone();
        let h = crate::kuresel::header_end(&x[li].1);
        x[li].1.insert_str(h, &head);
        x
    };
    let mac = |cfg: &str, arm: &str| format!("{cfg}\nmacro_rules! __r2r_tablo {{\n    {arm}\n}}\n");
    // Önce Rattle biçimi Rust'ta denenir (`'static` tip parametresi, `Sync` tablo).
    let trial = format!("extern crate std as __r2r_deneme;\n{}", mac("", &TABLE_ARM.replace("__r2r_std", "__r2r_deneme")));
    let failed = Some(Err("genel tipli kalıcı tablo saklanan biçime çevrilemedi"));
    if !attempt(&with(trial.clone())) {
        // Tabloyu kuran fonksiyonların tip parametresi `'static` istiyor olabilir (bytes'ın özel `owned_clone<T>`'si):
        // rustc'nin önerdiği yerlere yazılır.
        let dir = before[li].0.parent()?.parent()?.to_path_buf();
        write_all(&with(trial.clone()));
        crate::sargi::follow(&dir, &|m| static_bound(&dir, m));
        for (f, t) in &mut texts {
            *t = fs::read_to_string(f).unwrap_or_default();
        }
        texts[li].1 = texts[li].1.replacen(&trial, "", 1);
        let again = {
            let mut x = texts.clone();
            let h = crate::kuresel::header_end(&x[li].1);
            x[li].1.insert_str(h, &trial);
            x
        };
        if !attempt(&again) {
            return failed;
        }
    }
    let with = |head: String| {
        let mut x = texts.clone();
        let h = crate::kuresel::header_end(&x[li].1);
        x[li].1.insert_str(h, &head);
        x
    };
    let head = format!(
        "// rust2rattle: Rattle genel tipli değeri `'static` ödünç veremiyor; tablo her tip için bir kez kurulup saklanır.\n{}{}",
        mac(RUST, "($t:ty, ($($g:ty),*), $e:expr) => { &$e };"),
        mac(RATTLE, TABLE_ARM)
    );
    let done = with(head);
    write_all(&done);
    crate::kuresel::ensure_std_for_rattle(&done[li].0);
    let last: Texts = done.iter().map(|(f, _)| (f.clone(), fs::read_to_string(f).unwrap_or_default())).collect();
    if !attempt(&last) {
        return failed;
    }
    Some(Ok(format!("{n} genel tipli `'static` tablo Rattle'da tip başına bir kez kurulup saklanır")))
}

// ---------------------------------------------------------------- dyn gösterici saran tipler

/// `struct Ref<'a, T: ?Sized> { ptr: NonNull<T>, .. }` gibi sarmalayıcı ve yöntemlerinin ne yaptığı.
#[derive(Default)]
struct Wrappers {
    /// ad → (işaretçi alanı, ömür parametresi var mı)
    types: BTreeMap<String, (String, bool)>,
    /// `dyn` biçiminde yazılacak yöntemler
    methods: BTreeMap<String, String>,
}

fn wrappers(texts: &Texts) -> Wrappers {
    let mut w = Wrappers::default();
    let asts: Vec<syn::File> = texts.iter().filter_map(|(_, t)| syn::parse_file(t).ok()).collect();
    let mut items = vec![];
    for a in &asts {
        items_deep(&a.items, &mut items);
    }
    for it in &items {
        let syn::Item::Struct(s) = it else { continue };
        let Some(t) = s.generics.type_params().next() else { continue };
        let (gen_, wh) = (toks(&s.generics), toks(&s.generics.where_clause));
        if s.generics.type_params().count() != 1 || !(gen_.contains("? Sized") || wh.contains("? Sized")) {
            continue;
        }
        let want = format!("NonNull < {} >", t.ident);
        let field = s.fields.iter().find(|f| toks(&f.ty).ends_with(&want)).and_then(|f| f.ident.as_ref());
        if let Some(f) = field {
            w.types.insert(s.ident.to_string(), (f.to_string(), s.generics.lifetimes().count() == 1));
        }
    }
    for it in &items {
        let syn::Item::Impl(i) = it else { continue };
        if i.trait_.is_some() {
            continue;
        }
        let syn::Type::Path(p) = &*i.self_ty else { continue };
        let Some((field, _)) = p.path.segments.last().and_then(|s| w.types.get(&s.ident.to_string())).cloned() else {
            continue;
        };
        for f in &i.items {
            let syn::ImplItem::Fn(f) = f else { continue };
            if let Some(code) = dyn_method(f, &field) {
                w.methods.insert(f.sig.ident.to_string(), code);
            }
        }
    }
    w
}

/// Yöntemin gövdesi bilinen dört biçimden biriyse `dyn` yapısındaki karşılığı; değilse yazılmaz (kullanılıyorsa
/// derleme bozulur, kural geri alınır).
fn dyn_method(f: &syn::ImplItemFn, field: &str) -> Option<String> {
    if !f.sig.generics.params.is_empty() || f.block.stmts.len() != 1 {
        return None;
    }
    let mut body = match &f.block.stmts[0] {
        syn::Stmt::Expr(e, None) => e,
        _ => return None,
    };
    if let syn::Expr::Unsafe(u) = body
        && let [syn::Stmt::Expr(e, None)] = &u.block.stmts[..]
    {
        body = e;
    }
    let name = &f.sig.ident;
    let un = if f.sig.unsafety.is_some() { "unsafe " } else { "" };
    let b = toks(body);
    if f.sig.receiver().is_some_and(|r| r.reference.is_none()) && f.sig.inputs.len() == 1 {
        if let syn::Expr::Struct(s) = body
            && s.fields.iter().any(|x| toks(&x.member) == field && toks(&x.expr) == format!("self . {field}"))
        {
            return Some(format!("pub(crate) {un}fn {name}(self) -> Self {{ self }}"));
        }
        if b == format!("& * self . {field} . as_ptr ()") {
            return Some(format!("pub(crate) {un}fn {name}(self) -> &'r2r (@D) {{ unsafe {{ (self.oku)(self.veri) }} }}"));
        }
        if b == format!("& mut * self . {field} . as_ptr ()") {
            return Some(format!("pub(crate) {un}fn {name}(self) -> &'r2r mut (@D) {{ unsafe {{ (self.yaz)(self.veri) }} }}"));
        }
        return None;
    }
    if f.sig.receiver().is_none()
        && let [syn::FnArg::Typed(a)] = &f.sig.inputs.iter().collect::<Vec<_>>()[..]
        && toks(&a.ty).starts_with("NonNull <")
        && let syn::Expr::Struct(s) = body
        && s.fields.iter().any(|x| toks(&x.member) == field && toks(&x.expr) == toks(&a.pat))
    {
        return Some(format!(
            "pub(crate) {un}fn {name}<R2rE: @B>(isaretci: ::core::ptr::NonNull<R2rE>) -> Self {{\n        \
             @N {{ veri: isaretci.cast::<()>(), oku: Self::r2r_oku::<R2rE>, yaz: Self::r2r_yaz::<R2rE> }}\n    }}"
        ));
    }
    None
}

/// `Ref<dyn X>` yazılan yerler; imzasında geçen fonksiyonun içindeki `Ref::yöntem` çağrıları da yönlenir.
struct Uses<'a> {
    types: &'a BTreeMap<String, (String, bool)>,
    /// (yer, sarmalayıcı, `dyn` metni, sınırlar)
    found: Vec<(Range<usize>, String, String, String)>,
    /// (yer, sarmalayıcı, `dyn` metni)
    calls: Vec<(Range<usize>, String, String)>,
}

impl Uses<'_> {
    fn of_signature(&self, sig: &syn::Signature) -> Vec<(String, String)> {
        let mut u = Uses { types: self.types, found: vec![], calls: vec![] };
        u.visit_signature(sig);
        u.found.into_iter().map(|(_, w, d, _)| (w, d)).collect()
    }
    fn body(&mut self, sig: &syn::Signature, block: &syn::Block) {
        struct Calls<'b>(&'b [(String, String)], Vec<(Range<usize>, String, String)>);
        impl<'ast> Visit<'ast> for Calls<'_> {
            fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
                let n = p.path.segments.len();
                if n >= 2 && p.qself.is_none() {
                    let s = &p.path.segments[n - 2];
                    if let Some((w, d)) = self.0.iter().find(|(w, _)| s.ident == w && s.arguments.is_none()) {
                        self.1.push((s.span().byte_range(), w.clone(), d.clone()));
                    }
                }
            }
        }
        let known = self.of_signature(sig);
        if !known.is_empty() {
            let mut c = Calls(&known, vec![]);
            c.visit_block(block);
            self.calls.extend(c.1);
        }
    }
}

impl<'ast> Visit<'ast> for Uses<'_> {
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.body(&f.sig, &f.block);
        syn::visit::visit_item_fn(self, f);
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.body(&f.sig, &f.block);
        syn::visit::visit_impl_item_fn(self, f);
    }
    fn visit_type_path(&mut self, p: &'ast syn::TypePath) {
        if let Some(s) = p.path.segments.last()
            && self.types.get(&s.ident.to_string()).is_some_and(|(_, lt)| *lt)
            && let syn::PathArguments::AngleBracketed(a) = &s.arguments
            && let [syn::GenericArgument::Type(syn::Type::TraitObject(d))] = &a.args.iter().collect::<Vec<_>>()[..]
        {
            self.found.push((p.span().byte_range(), s.ident.to_string(), toks(d), toks(&d.bounds)));
            return;
        }
        syn::visit::visit_type_path(self, p);
    }
}

/// `Ref<dyn X>` (anyhow): veri işaretçisi ile onu `&dyn X`/`&mut dyn X` yapan iki fonksiyonu taşıyan yapı. Kaynak
/// tip (`R2rE`), işaretçinin `dyn`'e dönüştüğü yerde bilinir; yani şişman işaretçinin güvenli karşılığı.
fn dyn_pointers(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    if before.iter().any(|(_, t)| t.contains("struct __R2rDyn")) {
        return None;
    }
    let w = wrappers(before);
    if w.types.is_empty() {
        return None;
    }
    let mut n = 0;
    let build = |rust: Option<&str>, rattle: &str, n: &mut usize| {
        let mut texts = before.clone();
        for (_, t) in &mut texts {
            let Ok(ast) = syn::parse_file(t) else { continue };
            let mut u = Uses { types: &w.types, found: vec![], calls: vec![] };
            u.visit_file(&ast);
            let twins = sized_twins(&w, &ast, t, rust, rattle);
            if u.found.is_empty() {
                *t = apply(t, twins);
                continue;
            }
            *n += u.found.len();
            // (sarmalayıcı, dyn) → ad
            let mut names: BTreeMap<(String, String), (String, String)> = BTreeMap::new();
            for (_, wr, d, b) in &u.found {
                let k = names.len();
                names.entry((wr.clone(), d.clone())).or_insert_with(|| (format!("__R2rDyn{wr}{k}"), b.clone()));
            }
            let name = |wr: &str, d: &str| names.get(&(wr.to_string(), d.to_string())).map(|x| x.0.clone());
            let mut edits: Vec<Edit> = u.found.iter().filter_map(|(r, wr, d, _)| Some((r.clone(), format!("{}<'_>", name(wr, d)?)))).collect();
            edits.extend(u.calls.iter().filter_map(|(r, wr, d)| Some((r.clone(), name(wr, d)?))));
            edits.extend(twins);
            let mut nt = apply(t, edits);
            for ((wr, d), (nm, b)) in &names {
                nt.push_str(&dyn_struct(&w, rust, rattle, wr, d, nm, b));
            }
            *t = nt;
        }
        texts
    };
    // Rattle biçimi önce Rust'ta denenir; sonra Rust asıl tipe döner.
    let trial = build(None, "", &mut n);
    if n == 0 {
        return None;
    }
    let failed = Some(Err("`dyn` gösterici saran tip Rattle biçimine çevrilemedi"));
    if !attempt(&trial) {
        return failed;
    }
    let count = n;
    if !attempt(&build(Some(RUST), RATTLE, &mut n)) {
        return failed;
    }
    Some(Ok(format!("{count} yerde `dyn` gösterici saran tip Rattle'da veri + dönüştüren fonksiyonlar")))
}

/// `dyn` biçimi ayrı yapıya geçince sarmalayıcının `T: ?Sized`'ı Rattle'da gereksizdir, üstelik `Box::leak`/`NonNull::from`
/// onu kabul etmez ("the address, the size and the type's name of a `?Sized` value"). Tanım ve impl'lerin
/// `?Sized`'sız ikizi yazılır. `rust` yoksa (deneme) yalnız ikiz kalır.
fn sized_twins(w: &Wrappers, ast: &syn::File, t: &str, rust: Option<&str>, rattle: &str) -> Vec<Edit> {
    let mut items = vec![];
    items_deep(&ast.items, &mut items);
    let mut edits = vec![];
    for it in items {
        let (generics, attrs) = match it {
            syn::Item::Struct(s) if w.types.contains_key(&s.ident.to_string()) => (&s.generics, &s.attrs),
            syn::Item::Impl(i) => {
                let syn::Type::Path(p) = &*i.self_ty else { continue };
                if !p.path.segments.last().is_some_and(|s| w.types.contains_key(&s.ident.to_string())) {
                    continue;
                }
                (&i.generics, &i.attrs)
            }
            _ => continue,
        };
        let relaxed = |b: &syn::TypeParamBound| matches!(b, syn::TypeParamBound::Trait(x) if matches!(x.modifier, syn::TraitBoundModifier::Maybe(_)));
        let whole = it.span().byte_range();
        let start = attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(whole.start).min(whole.start);
        let mut cuts: Vec<Edit> = vec![];
        let shift = |r: Range<usize>| r.start - start..r.end - start;
        for p in generics.type_params() {
            if !p.bounds.is_empty() && p.bounds.iter().all(relaxed) {
                cuts.push((shift(p.ident.span().byte_range().end..p.bounds.span().byte_range().end), String::new()));
            }
        }
        if let Some(wh) = &generics.where_clause {
            let only = |p: &syn::WherePredicate| matches!(p, syn::WherePredicate::Type(x) if x.bounds.iter().all(relaxed));
            if wh.predicates.iter().all(only) {
                cuts.push((shift(wh.span().byte_range()), String::new()));
            }
        }
        if cuts.is_empty() {
            continue;
        }
        let twin = apply(&t[start..whole.end], cuts);
        match rust {
            Some(cfg) => {
                edits.push((start..start, format!("{cfg}\n")));
                edits.push((whole.end..whole.end, format!("\n{rattle}\n{twin}")));
            }
            None => edits.push((start..whole.end, twin)),
        }
    }
    edits
}

fn dyn_struct(w: &Wrappers, rust: Option<&str>, rattle: &str, wr: &str, d: &str, nm: &str, b: &str) -> String {
    let mut s = String::from("\n// rust2rattle: Rattle'da `dyn`'e ham gösterici yok; veri ve onu `dyn` yapan fonksiyonlar birlikte taşınır.\n");
    if let Some(cfg) = rust {
        s.push_str(&format!("{cfg}\ntype {nm}<'r2r> = {wr}<'r2r, {d}>;\n"));
    }
    s.push_str(&format!(
        "{rattle}\n#[derive(Clone, Copy)]\npub(crate) struct {nm}<'r2r> {{\n    \
         veri: ::core::ptr::NonNull<()>,\n    \
         oku: unsafe fn(::core::ptr::NonNull<()>) -> &'r2r ({d}),\n    \
         yaz: unsafe fn(::core::ptr::NonNull<()>) -> &'r2r mut ({d}),\n}}\n\
         {rattle}\n#[allow(dead_code)]\nimpl<'r2r> {nm}<'r2r> {{\n    \
         unsafe fn r2r_oku<R2rE: {b}>(p: ::core::ptr::NonNull<()>) -> &'r2r ({d}) {{ unsafe {{ &*p.cast::<R2rE>().as_ptr() }} }}\n    \
         unsafe fn r2r_yaz<R2rE: {b}>(p: ::core::ptr::NonNull<()>) -> &'r2r mut ({d}) {{ unsafe {{ &mut *p.cast::<R2rE>().as_ptr() }} }}\n"
    ));
    for m in w.methods.values() {
        s.push_str(&format!("    {}\n", m.replace("@D", d).replace("@B", b).replace("@N", nm)));
    }
    s.push_str("}\n");
    s
}

// ---------------------------------------------------------------- hedefi dyn olan Deref

/// `impl Deref for Error { type Target = dyn StdError .. }` → Rattle'da `DerefUnsized` (`DerefMut` → `..Mut`).
fn deref_to_dyn(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let Ok(ast) = syn::parse_file(t) else { continue };
        let mut items = vec![];
        items_deep(&ast.items, &mut items);
        let impls: Vec<(&syn::ItemImpl, String)> = items
            .iter()
            .filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None })
            .filter(|i| !off_in_rattle(&i.attrs) && !t[..i.span().byte_range().end].ends_with("DerefUnsized"))
            .filter_map(|i| Some((i, i.trait_.as_ref()?.1.segments.last()?.ident.to_string())))
            .collect();
        let target = |ty: &syn::Type| {
            impls.iter().filter(|(i, n)| n == "Deref" && toks(&i.self_ty) == toks(ty)).find_map(|(i, _)| {
                i.items.iter().find_map(|x| match x {
                    syn::ImplItem::Type(a) if matches!(a.ty, syn::Type::TraitObject(_)) => Some(toks(&a.ty)),
                    _ => None,
                })
            })
        };
        let mut edits: Vec<Edit> = vec![];
        for (i, name) in &impls {
            let (tr, assoc, method, m) = match name.as_str() {
                "Deref" => ("DerefUnsized", "Ref", "deref", ""),
                "DerefMut" => ("DerefUnsizedMut", "Mut", "deref_mut", "mut "),
                _ => continue,
            };
            let Some(d) = target(&i.self_ty) else { continue };
            let Some(body) = i.items.iter().find_map(|x| match x {
                syn::ImplItem::Fn(f) if f.sig.ident == method => t.get(f.block.span().byte_range()),
                _ => None,
            }) else {
                continue;
            };
            let gens: String = i.generics.params.iter().map(|p| format!(", {}", toks(p))).collect();
            let r = i.span().byte_range();
            let attrs = i.attrs.iter().map(toks).collect::<Vec<_>>().join("\n");
            let first = i.attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(r.start).min(r.start);
            edits.push((first..first, format!("{RUST}\n")));
            edits.push((
                r.end..r.end,
                format!(
                    "\n\n// rust2rattle: Rattle'da boyutsuz `Target` yok; aynı gövde `{tr}` ile.\n{RATTLE}\n{attrs}\n\
                     impl<'r2r{gens}> ::__r2r_std::ops::{tr}<'r2r> for {} {} {{\n    type {assoc} = &'r2r {m}({d});\n\n    \
                     fn {method}(&'r2r {m}self) -> &'r2r {m}({d}) {body}\n}}",
                    toks(&i.self_ty),
                    toks(&i.generics.where_clause)
                ),
            ));
            n += 1;
        }
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    write_all(&texts);
    crate::kuresel::ensure_std_for_rattle(&texts[li].0);
    let last: Texts = texts.iter().map(|(f, _)| (f.clone(), fs::read_to_string(f).unwrap_or_default())).collect();
    if !attempt(&last) {
        return Some(Err("hedefi `dyn` olan `Deref` Rattle biçimine çevrilemedi"));
    }
    Some(Ok(format!("hedefi `dyn` olan {n} `Deref`/`DerefMut` Rattle'da `DerefUnsized`")))
}

// ---------------------------------------------------------------- boyutsuz trait argümanı

/// `impl AsRef<dyn StdError> for Error`, `impl PartialEq<str> for Value`: "`str`, a slice or a `dyn` as an argument
/// of this trait". `AsRef<dyn ..>`/`AsMut<dyn ..>` yerine Rattle'da tipin kendi `as_ref`/`as_mut` yöntemi yazılır
/// (Rattle'ın kendi `Box`'ındaki gibi): `hata.as_ref()` aynen çalışır, sonuç daha az sınırlı `dyn`'e kendiliğinden
/// döner. `T: AsRef<dyn ..>` sınırını Rattle'da zaten hiçbir kod yazamaz. Ötekiler kapanır.
/// `AsRef<str>`/`AsRef<[T]>` Rattle'da var.
fn unsized_trait_args(before: &Texts, _li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let own_methods: HashSet<(String, String)> = before
        .iter()
        .filter_map(|(_, t)| syn::parse_file(t).ok())
        .flat_map(|ast| {
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            items
                .into_iter()
                .filter_map(|i| if let syn::Item::Impl(i) = i { Some(i) } else { None })
                .filter(|i| i.trait_.is_none())
                .flat_map(|i| {
                    let ty = toks(&i.self_ty);
                    i.items.iter().filter_map(move |x| match x {
                        syn::ImplItem::Fn(f) => Some((ty.clone(), f.sig.ident.to_string())),
                        _ => None,
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect();
    // `methods`: yöntem de yazılsın mı. Döner: metinler, yöntemi yazılanlar, yalnız kapananlar.
    let build = |rust: &str, rattle: &str, methods: bool| {
        let mut texts = before.clone();
        let (mut kept, mut closed) = (BTreeSet::new(), BTreeSet::new());
        for (_, t) in &mut texts {
            let Ok(ast) = syn::parse_file(t) else { continue };
            let mut items = vec![];
            items_deep(&ast.items, &mut items);
            let mut edits: Vec<Edit> = vec![];
            // (tip, trait) → (sınırlar, impl)
            let mut dyns: BTreeMap<(String, String), Vec<(BTreeSet<String>, &syn::ItemImpl)>> = BTreeMap::new();
            for it in items {
                let syn::Item::Impl(i) = it else { continue };
                let Some(s) = i.trait_.as_ref().and_then(|(_, p, _)| p.segments.last()) else { continue };
                let syn::PathArguments::AngleBracketed(a) = &s.arguments else { continue };
                let compares = s.ident == "PartialEq" || s.ident == "PartialOrd";
                let views = s.ident == "AsRef" || s.ident == "AsMut";
                let mut object = None;
                let refused = a.args.iter().any(|x| match x {
                    syn::GenericArgument::Type(syn::Type::TraitObject(d)) => {
                        object = Some(d);
                        true
                    }
                    syn::GenericArgument::Type(syn::Type::Slice(_)) => compares,
                    syn::GenericArgument::Type(syn::Type::Path(p)) => compares && p.path.is_ident("str"),
                    _ => false,
                });
                if !refused || off_in_rattle(&i.attrs) {
                    continue;
                }
                let ty = toks(&i.self_ty);
                let method = if s.ident == "AsRef" { "as_ref" } else { "as_mut" };
                let mut has_twin = false;
                if let Some(d) = object
                    && methods
                    && views
                    && !own_methods.contains(&(ty.clone(), method.to_string()))
                {
                    let bounds = d.bounds.iter().map(toks).filter(|b| b != "'static").collect();
                    dyns.entry((ty.clone(), method.to_string())).or_default().push((bounds, i));
                    has_twin = true;
                }
                let what = format!("`{}` for `{ty}`", toks(s).replace(" < ", "<").replace(" >", ">"));
                if has_twin {
                    kept.insert(what)
                } else {
                    closed.insert(what)
                };
                let r = i.span().byte_range().start;
                let first = i.attrs.iter().map(|a| a.span().byte_range().start).min().unwrap_or(r).min(r);
                edits.push((first..first, format!("{rust} // rattle-tr: Rattle boyutsuz tipi bu trait'in argümanı olarak almıyor\n")));
            }
            for ((ty, method), mut impls) in dyns {
                // En çok sınırı olan (`dyn Error + Send + Sync`) ötekilere de döner; dönmeyen varsa yöntem tek
                // başına yetmez, ama yine de en geniş olanı yazılır.
                impls.sort_by_key(|(b, _)| std::cmp::Reverse(b.len()));
                let widest = &impls[0].0;
                for (b, i) in &impls {
                    if !b.is_subset(widest) {
                        closed.insert(format!("`{method}` for `{ty}` ({})", toks(&i.trait_.as_ref().unwrap().1)));
                    }
                }
                let i = impls[0].1;
                let Some(f) = i.items.iter().find_map(|x| match x {
                    syn::ImplItem::Fn(f) if f.sig.ident == method.as_str() => t.get(f.sig.span().byte_range().start..f.block.span().byte_range().end),
                    _ => None,
                }) else {
                    continue;
                };
                let end = i.span().byte_range().end;
                let attrs = i.attrs.iter().map(toks).collect::<Vec<_>>().join("\n");
                edits.push((
                    end..end,
                    format!(
                        "\n\n// rust2rattle: Rattle'da aynı iş tipin kendi yöntemiyle (trait'in argümanı boyutsuz olamıyor).\n{rattle}\n{attrs}\n\
                         impl{} {ty} {} {{\n    #[allow(clippy::should_implement_trait)]\n    pub {f}\n}}",
                        toks(&i.generics),
                        toks(&i.generics.where_clause)
                    ),
                ));
            }
            *t = apply(t, edits);
        }
        (texts, kept, closed)
    };
    let list = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>().join(", ");
    let (trial, kept, closed) = build("#[cfg(any())]", "", true);
    if kept.is_empty() && closed.is_empty() {
        return None;
    }
    // Yöntemli biçim önce Rust'ta, trait impl'leri kapalıyken denenir: kullanan kod (testler dahil) derlenmeli.
    if !kept.is_empty() && attempt(&trial) && attempt(&build(RUST, RATTLE, true).0) {
        let rest = if closed.is_empty() { String::new() } else { format!("; Rattle'da yok, kapalı: {}", list(&closed)) };
        return Some(Ok(format!("Rattle'da tipin kendi yöntemiyle: {}{rest}", list(&kept))));
    }
    let (texts, _, closed) = build(RUST, RATTLE, false);
    if !attempt(&texts) {
        return Some(Err("boyutsuz tip alan trait impl'leri kapatılamadı"));
    }
    Some(Ok(format!("Rattle'da yok, kapalı: {}", list(&closed))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(t: &str) -> Texts {
        vec![("src/lib.rs".into(), t.to_string())]
    }

    const REF: &str = "use core::{marker::PhantomData, ptr::NonNull};\n\
        pub struct Ref<'a, T> where T: ?Sized { pub ptr: NonNull<T>, lifetime: PhantomData<&'a T> }\n\
        impl<'a, T> Ref<'a, T> where T: ?Sized {\n\
        pub fn from_raw(ptr: NonNull<T>) -> Self { Ref { ptr, lifetime: PhantomData } }\n\
        pub fn by_mut(self) -> Ref<'a, T> { Ref { ptr: self.ptr, lifetime: PhantomData } }\n\
        pub unsafe fn deref(self) -> &'a T { unsafe { &*self.ptr.as_ptr() } }\n\
        pub unsafe fn deref_mut(self) -> &'a mut T { unsafe { &mut *self.ptr.as_ptr() } }\n\
        pub fn as_ptr(self) -> *const T { self.ptr.as_ptr().cast_const() } }\n\
        fn r<'k, E: std::fmt::Debug + 'static>(e: NonNull<E>, _k: &'k u8) -> Ref<dyn std::fmt::Debug + 'static> { Ref::from_raw(e) }\n";

    #[test]
    fn self_siniri_aktaran_yontem() {
        let f = |t: &str| passes_self_bound(&syn::parse_str(t).unwrap(), &|name, bound| (name, bound) != ("peek", "Next"));
        assert!(f("fn fork(&mut self) -> Self where Self: Rng { Self::from_rng(self) }"));
        assert!(f("fn set<'a, A: 'a>(&mut self) where Self: Iterator<Item = &'a mut A> { self.count(); }"));
        // Değer olarak geçen, çağrılanın istemediği sınır, kurucu, aktarmayan.
        assert!(!f("fn map_ok(self) -> M<Self> where Self: Iterator<Item = u8> + Sized { map_ok(self) }"));
        assert!(!f("fn take(&mut self) -> F<'_, Self> where Self: Next { peek(self) }"));
        assert!(!f("fn frame(&mut self) -> F<'_, Self> where Self: Unpin { F(self) }"));
        assert!(!f("fn copy_to(&mut self) where Self: Buf { self.len(); }"));
    }

    #[test]
    fn dyn_gosterici_yapisi_calisir() {
        let before = one(REF);
        let w = wrappers(&before);
        assert_eq!(w.methods.keys().map(String::as_str).collect::<Vec<_>>(), ["by_mut", "deref", "deref_mut", "from_raw"]);
        let seen = std::cell::RefCell::new(vec![]);
        let r = dyn_pointers(&before, 0, &|t| {
            seen.borrow_mut().push(t[0].1.clone());
            true
        });
        assert!(r.unwrap().is_ok());
        // İlk deneme Rattle biçiminin kendisi: derle ve çalıştır.
        let src = format!(
            "#![allow(warnings)]\n{}\nfn main() {{ let mut x = 7u8; let d = r(NonNull::from(&mut x), &0); \
             assert_eq!(format!(\"{{:?}}\", unsafe {{ d.deref() }}), \"7\"); \
             assert_eq!(format!(\"{{:?}}\", unsafe {{ d.by_mut().deref_mut() }}), \"7\"); }}",
            seen.borrow()[0]
        );
        let d = std::env::temp_dir().join(format!("r2r-dyn-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.rs"), src).unwrap();
        let o = std::process::Command::new("rustc").args(["--edition", "2021", "a.rs", "-o", "a"]).current_dir(&d).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(std::process::Command::new(d.join("a")).status().unwrap().success());
        std::fs::remove_dir_all(&d).ok();
        // İkinci metin Rust'ta asıl tipi kullanır.
        assert!(seen.borrow()[1].contains("type __R2rDynRef0<'r2r> = Ref<'r2r, dyn"));
    }

    #[test]
    fn yalniz_genel_tipli_tablo() {
        let t = "fn a<E>() { let t = &T { f: g::<E>, h: k }; let u = &T { f: g::<u8>, h: k }; let v = &T { f: x(), h: g::<E> }; }";
        let mut v = Tables { params: vec![], found: vec![] };
        v.visit_file(&syn::parse_file(t).unwrap());
        assert_eq!(v.found.len(), 1);
        assert_eq!(v.found[0].3, ["E"]);
    }

    #[test]
    fn boyutsuz_arguman() {
        let t = "/// x\nimpl AsRef<dyn E> for A {}\nimpl AsRef<str> for A {}\nimpl PartialEq<str> for A {}\nimpl PartialEq<&str> for A {}\n";
        let got = std::cell::RefCell::new(String::new());
        unsized_trait_args(&one(t), 0, &|x| {
            *got.borrow_mut() = x[0].1.clone();
            true
        });
        assert_eq!(got.borrow().matches(RUST).count(), 2);
        assert!(got.borrow().contains("argümanı olarak almıyor\nimpl PartialEq<str>"));
    }

    #[test]
    fn as_ref_dyn_yontemle() {
        let t = "struct A(u8);\nimpl AsRef<dyn D + Send> for A { fn as_ref(&self) -> &(dyn D + Send + 'static) { &self.0 } }\n\
                 impl AsRef<dyn D> for A { fn as_ref(&self) -> &(dyn D + 'static) { &self.0 } }\n";
        let seen = std::cell::RefCell::new(vec![]);
        let r = unsized_trait_args(&one(t), 0, &|x| {
            seen.borrow_mut().push(x[0].1.clone());
            true
        });
        assert!(!r.unwrap().unwrap().contains("kapalı"));
        let seen = seen.borrow();
        assert_eq!(seen[0].matches("pub fn as_ref(&self) -> &(dyn D + Send + 'static)").count(), 1);
        assert_eq!((seen[1].matches(RUST).count(), seen[1].matches(RATTLE).count()), (2, 1));
        syn::parse_file(&seen[1]).unwrap();
        // Tipin zaten `as_ref`'i varsa yalnız kapanır.
        let own = format!("{t}impl A {{ fn as_ref(&self) {{}} }}");
        assert!(unsized_trait_args(&one(&own), 0, &|_| true).unwrap().unwrap().starts_with("Rattle'da yok"));
    }

    #[test]
    fn any_siniri() {
        let t = "fn a<E>() where E: 'static { TypeId::of::<E>(); } fn b<C: X + 'static>(d: Box<dyn X + 'static>) {} fn c<T: 'static + Any>() {} impl<T: 'static> Y for T {}";
        let got = std::cell::RefCell::new(String::new());
        type_id_bounds(&one(t), 0, &|x| {
            *got.borrow_mut() = x[0].1.clone();
            true
        });
        let g = got.borrow();
        assert_eq!(g.matches("'static + ::core::any::Any").count(), 3, "{g}");
        assert!(g.contains("dyn X + 'static>)"));
    }

    #[test]
    fn dize_anahtar() {
        let t = "#[cfg(test)] mod t { #[test] fn a() { let key = \"k\"; let n = 1; assert_eq!(a[key], v[n]); assert!(!a.contains_key(key)); a.insert(key, 1); } }\nfn b() { let key = \"k\"; a[key]; }";
        let got = std::cell::RefCell::new(String::new());
        str_keys_in_tests(&one(t), 0, &|x| {
            *got.borrow_mut() = x[0].1.clone();
            true
        });
        let g = got.borrow();
        assert!(g.contains("a[&key], v[n]") && g.contains("contains_key(&key)") && g.contains("insert(key") && g.ends_with("a[key]; }"), "{g}");
    }

    #[test]
    fn gosterici_genel_impl() {
        let t = "use core::ops::DerefMut;\nimpl<R: DerefMut> Tr for R where R::Target: Tr { type E = <R::Target as Tr>::E; fn n(&mut self) -> u32 { self.deref_mut().n() } }\nimpl<R: DerefMut + X> Tr2 for R where R::Target: Tr {}\nimpl<R: Tr> Tr3 for R {}\n";
        let seen = std::cell::RefCell::new(vec![]);
        // Kural son biçimi diske yazıp std bağını ekler: geçici dosya.
        let f = std::env::temp_dir().join(format!("r2r-genel-{}.rs", std::process::id()));
        pointer_blankets(&vec![(f.clone(), t.to_string())], 0, &|x| {
            seen.borrow_mut().push(x[0].1.clone());
            true
        });
        std::fs::remove_file(&f).ok();
        let first = &seen.borrow()[0];
        assert!(first.contains("impl<'r2r, R2rT: ?Sized + Tr> Tr for &'r2r mut R2rT { type E = <R2rT as Tr>::E; fn n(&mut self) -> u32 { (&mut **self).n() } }"), "{first}");
        assert!(first.contains("for ::__r2r_deneme::boxed::Box<R2rT>"));
        assert_eq!(first.matches("cfg(any())").count(), 1);
        syn::parse_file(first).unwrap();
    }
}

#[cfg(test)]
mod proof_tests {
    use super::*;

    #[test]
    fn unused_cast_is_closed() {
        let s = "impl L { pub fn cast(v: &[u8]) -> &[L] { unsafe { slice::from_raw_parts((v).as_ptr() as *const L, v.len()) } } }";
        let mut n = vec![];
        assert_eq!(unused_cast_edits(s, s, &mut n).len(), 1);
        assert_eq!(unused_cast_edits(s, &format!("{s} L::cast(b);"), &mut n).len(), 0);
    }

    #[test]
    fn hidden_constructor_is_closed() {
        let v: HashSet<String> = ["T::A".to_string()].into();
        let n = |s: &str| hidden_constructor_edits(s, &v).len();
        assert_eq!(n("impl<X> T<X> { #[doc(hidden)] pub fn c() -> K<X> { K::I(T::A) } }"), 1);
        assert_eq!(n("impl<X> T<X> { pub fn c() -> K<X> { K::I(T::A) } #[doc(hidden)] fn d(x: X) -> Self { T::A(x) } }"), 0);
    }
}
