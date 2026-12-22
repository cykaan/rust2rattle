//! Genel `Cow<'a, T>` / `Box<T>` (`T: ?Sized`) impl'i → Rattle'da biçim biçim impl'ler (`rust2rattle port`).
//!
//! `Box` için de aynı: Rattle'da `Box<str>` (`BoxStr`), `Box<[U]>` (`BoxSlice`), `Box<Path>`/`OsStr`/`CStr`
//! ayrı tipler; genel `impl<T: ?Sized> Tr for Box<T>` yalnız boyutlu `T`'yi kapsar.
//!
//! `&'a T` için de: `T: ?Sized` olsa bile Rattle'da tip parametresi `str` ya da dilim olamaz, o yüzden `&str` ve `&[U]`
//! kendi impl'ini alır (serde'nin `Serialize for &T`'si).
//!
//! Rattle'da `Cow` tek genel tip değil: `T`'nin biçimine göre ayrı (`Cow<'a, str>` → `CowStr`, `Cow<'a, [U]>` →
//! `CowSlice`, boyutlu `T` → `CowSized`, `Cow<'a, Path>` → `CowPath`, `OsStr`, `CStr` aynı yolla). Bu yüzden
//! `impl<'a, T: ?Sized + ToOwned + ..> Tr for Cow<'a, T>` Rattle'da yazılamaz. Kural: asıl impl Rattle derlemesinde
//! kapanır, her biçim için aynı gövdeyle bir impl yazılır; `T` biçimle, `T::Owned` sahibiyle (`String`, `Vec<U>`,
//! `T`, `PathBuf` …) değişir. Rust'ta da derlenir (her biri asıl impl'in bir örneği); derlenmezse önce yalnız
//! çekirdek biçimlerle (str, dilim, boyutlu) denenir, o da olmazsa geri alınır (serde_core'un `Cow` impl'leri).

use super::*;
use syn::spanned::Spanned;
use syn::visit_mut::VisitMut;

/// Biçim: (ad, `T`'nin yerine, `T::Owned`'ın yerine, std gerekir mi).
const FORMS: [(&str, &str, &str, bool); 6] = [
    ("str", "str", "::__r2r_std::string::String", false),
    ("dilim", "[__R2rU]", "::__r2r_std::vec::Vec<__R2rU>", false),
    ("boyutlu", "__R2rT", "__R2rT", false),
    ("Path", "::__r2r_std::path::Path", "::__r2r_std::path::PathBuf", true),
    ("OsStr", "::__r2r_std::ffi::OsStr", "::__r2r_std::ffi::OsString", true),
    ("CStr", "::__r2r_std::ffi::CStr", "::__r2r_std::ffi::CString", true),
];

pub(crate) fn run(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let crate_dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    for c in &crates {
        let mut files = Vec::new();
        rust_files(&c.dir.join("src"), &crate_dirs, &mut files);
        let originals: Vec<(PathBuf, String)> = files
            .iter()
            .filter(|f| !is_shell(&f.display().to_string()))
            .filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t)))
            .filter(|(_, t)| t.contains("Cow<") || t.contains("Box<") || t.contains("?Sized"))
            .collect();
        if originals.is_empty() {
            continue;
        }
        // Biçim tipleri Rattle derlemesinin std'sinden (`extern crate std as __r2r_std`, yalnız `rattle`'da).
        let lib = c.dir.join("src/lib.rs");
        let lib_before = fs::read_to_string(&lib).ok();
        crate::kuresel::ensure_std_for_rattle(&lib);
        // Önce bütün biçimler, sonra yalnız çekirdek biçimler.
        let tries: [&[usize]; 2] = [&[0, 1, 2, 3, 4, 5], &[0, 1, 2]];
        // Crate'in kendi makroları (`macro_rules!`): genel `Cow` impl'ini makroyla yazanlar önce açılır.
        let macros = crate::acici::crate_macros(&files);
        let crate_text: String = files.iter().filter_map(|f| fs::read_to_string(f).ok()).collect::<Vec<_>>().join("\n");
        let mut done = None;
        let mut tried = false;
        for forms in tries {
            let mut n = 0;
            for (f, text) in &originals {
                let (opened, _) = open_cow_macros(text, &macros);
                let (new, k) = rewrite(&opened, forms, &crate_text);
                if k > 0 {
                    fs::write(f, new).ok();
                    n += k;
                }
            }
            if n == 0 {
                break;
            }
            tried = true;
            crate::kapat::ensure_rattle_feature(&c.dir.join("Cargo.toml"));
            if std::env::var("R2R_GERI_ALMA").is_ok() || crate::sabit::checks_ok(root, &c.pkg) {
                done = Some((n, forms.len()));
                break;
            }
            for (f, t) in &originals {
                fs::write(f, t).ok();
            }
        }
        if done.is_none()
            && let Some(t) = &lib_before
        {
            fs::write(&lib, t).ok();
        }
        match done {
            Some((n, k)) => out.push(format!("{}: {n} genel `Cow`/`Box`/`&T` impl'i (`T: ?Sized`) Rattle'da {k} biçime ayrıldı", c.name)),
            None if tried => {
                out.push(format!("{}: genel `Cow`/`Box`/`&T` impl'i biçimlere ayrılamadı (derlenmedi), dokunulmadı", c.name))
            }
            None => {}
        }
    }
    out
}

/// Öğe yerindeki, genel `Cow`/`Box`/`&T` impl'i üreten yerel makro çağrılarını açar.
fn open_cow_macros(text: &str, macros: &HashMap<String, crate::acici::Macro>) -> (String, usize) {
    crate::acici::open_calls(text, macros, "Rattle'ın `Cow`/`Box` biçimleri için", &|tokens, file| {
        (tokens.contains("forCow<") || tokens.contains("forBox<") || tokens.contains("for&"))
            && !impls(&quote::ToTokens::to_token_stream(file).to_string()).is_empty()
    })
}

/// Dosyadaki genel `Cow` impl'leri: (impl, `T` adı).
fn impls(text: &str) -> Vec<(syn::ItemImpl, String)> {
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut v = vec![];
    collect(&ast.items, &mut v);
    v
}

fn collect(items: &[syn::Item], v: &mut Vec<(syn::ItemImpl, String)>) {
    for item in items {
        match item {
            syn::Item::Impl(i) if !crate::uyum::off_in_rattle(&i.attrs) => {
                if let Some(t) = cow_param(i) {
                    v.push((i.clone(), t));
                }
            }
            syn::Item::Mod(m) if !crate::uyum::off_in_rattle(&m.attrs) => {
                if let Some((_, items)) = &m.content {
                    collect(items, v);
                }
            }
            _ => {}
        }
    }
}

/// `Cow<'a, T>`, `Box<T>` ya da `&'a T` (T impl'in tip parametresi, `?Sized`) ise `T`.
fn cow_param(i: &syn::ItemImpl) -> Option<String> {
    let ty = match &*i.self_ty {
        syn::Type::Path(p) => {
            let last = p.path.segments.last()?;
            if last.ident != "Cow" && last.ident != "Box" {
                return None;
            }
            let syn::PathArguments::AngleBracketed(a) = &last.arguments else { return None };
            a.args.iter().find_map(|g| if let syn::GenericArgument::Type(t) = g { Some(t) } else { None })?
        }
        syn::Type::Reference(r) => &*r.elem,
        _ => return None,
    };
    let syn::Type::Path(tp) = ty else { return None };
    let name = tp.path.get_ident()?.to_string();
    let param = i.generics.type_params().find(|t| t.ident == name)?;
    let unsized_ok = |bs: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>| {
        bs.iter().any(|b| matches!(b, syn::TypeParamBound::Trait(t) if matches!(t.modifier, syn::TraitBoundModifier::Maybe(_))))
    };
    let in_where = i.generics.where_clause.iter().flat_map(|w| &w.predicates).any(|p| {
        matches!(p, syn::WherePredicate::Type(t) if quote::ToTokens::to_token_stream(&t.bounded_ty).to_string() == name && unsized_ok(&t.bounds))
    });
    (unsized_ok(&param.bounds) || in_where).then_some(name)
}

/// Dosyayı yeniden yazar; biçimlere ayrılan impl sayısıyla.
fn rewrite(text: &str, forms: &[usize], crate_text: &str) -> (String, usize) {
    let found = impls(text);
    if found.is_empty() {
        return (text.to_string(), 0);
    }
    let mut lines: Vec<String> = text.lines().map(String::from).collect();
    let mut spans: Vec<(usize, usize, String)> = vec![];
    for (imp, t) in &found {
        let mut twins = vec![];
        let traits = bound_traits(imp, t);
        // `&T`: tip parametresi Rattle'da `str` ya da dilim olamaz, `&str` ve `&[U]` ayrı yazılır. `&Path`, `&OsStr` ve
        // `&CStr`'ı `rewrite_unsized_impls` yazar. Crate'te ikisinden birinin impl'i yoksa asıl impl yeter.
        let by_ref = matches!(&*imp.self_ty, syn::Type::Reference(_));
        if by_ref && !["str", "["].iter().any(|tok| !traits.is_empty() && traits.iter().all(|tr| has_impl(crate_text, tr, tok))) {
            continue;
        }
        for &k in forms {
            let (name, form, owned, ref_only) = FORMS[k];
            // `&mut str` Rattle'da yok.
            if by_ref && (ref_only || name == "str" && matches!(&*imp.self_ty, syn::Type::Reference(r) if r.mutability.is_some())) {
                continue;
            }
            // Somut biçim yalnız `T`'nin sınırları o biçim için crate'te gerçekten uygulanmışsa (log'un
            // `impl<T: ?Sized + Log> Log for Box<T>`'i: `str: Log` yok → `Box<str>` biçimi yazılmaz).
            let tok = match name { "str" => Some("str"), "dilim" => Some("["), "Path" => Some("Path"), "OsStr" => Some("OsStr"), "CStr" => Some("CStr"), _ => None };
            if let Some(tok) = tok
                && !traits.iter().all(|tr| has_impl(crate_text, tr, tok))
            {
                continue;
            }
            let cow = matches!(&*imp.self_ty, syn::Type::Path(p) if p.path.segments.last().is_some_and(|s| s.ident == "Cow"));
            if let Some(tw) = instance(imp, t, name, form, owned, cow) {
                twins.push(tw);
            }
        }
        if twins.is_empty() {
            continue;
        }
        let start = imp.attrs.first().map_or(imp.impl_token.span.start().line, |a| a.span().start().line);
        let start = start.min(imp.impl_token.span.start().line);
        let end = imp.span().end().line;
        spans.push((start, end, twins.join("\n")));
    }
    spans.sort_by_key(|s| std::cmp::Reverse(s.0));
    let n = spans.len();
    for (start, end, twins) in spans {
        lines.insert(end, twins);
        lines.insert(start - 1, "#[cfg(not(feature = \"rattle\"))]".to_string());
    }
    (lines.join("\n") + "\n", n)
}

/// `T`'nin (ToOwned/Clone/Sized dışındaki) trait sınırlarının adları.
fn bound_traits(imp: &syn::ItemImpl, t: &str) -> Vec<String> {
    let mut out = vec![];
    let mut take = |bs: &syn::punctuated::Punctuated<syn::TypeParamBound, syn::Token![+]>| {
        for b in bs {
            if let syn::TypeParamBound::Trait(tb) = b
                && !matches!(tb.modifier, syn::TraitBoundModifier::Maybe(_))
                && let Some(last) = tb.path.segments.last()
                && !["ToOwned", "Clone", "Sized"].contains(&last.ident.to_string().as_str())
            {
                out.push(last.ident.to_string());
            }
        }
    };
    for p in imp.generics.type_params().filter(|p| p.ident == t) {
        take(&p.bounds);
    }
    if let Some(w) = &imp.generics.where_clause {
        for pr in &w.predicates {
            if let syn::WherePredicate::Type(pt) = pr
                && quote::ToTokens::to_token_stream(&pt.bounded_ty).to_string() == t
            {
                take(&pt.bounds);
            }
        }
    }
    out
}

/// Crate metninde `impl .. Tr .. for <tok>` satırı var mı (`tok`: `str`, `[`, `Path` …).
fn has_impl(crate_text: &str, tr: &str, tok: &str) -> bool {
    let pat = format!("for {tok}");
    crate_text.lines().any(|l| {
        let l = l.trim_start();
        (l.starts_with("impl") || l.starts_with("unsafe impl")) && l.contains(tr) && l.contains(&pat)
    })
}

/// Bir biçimin impl'i (metin).
fn instance(imp: &syn::ItemImpl, t: &str, name: &str, form: &str, owned: &str, cow: bool) -> Option<String> {
    let mut i = imp.clone();
    let form_ty: syn::Type = syn::parse_str(form).ok()?;
    let owned_ty: syn::Type = syn::parse_str(owned).ok()?;
    // `T` için yazılmış sınırlar: biçime göre taşınır ya da düşer.
    let mut bounds: Vec<syn::TypeParamBound> = vec![];
    let mut owned_bounds: Vec<syn::TypeParamBound> = vec![];
    let is_t = |ty: &syn::Type| quote::ToTokens::to_token_stream(ty).to_string() == t;
    let is_owned = |ty: &syn::Type| {
        let s = quote::ToTokens::to_token_stream(ty).to_string().replace(' ', "");
        s == format!("{t}::Owned") || s == format!("<{t}asToOwned>::Owned") || s.ends_with(&format!("<{t}asToOwned>::Owned"))
    };
    let keep = |b: &syn::TypeParamBound| match b {
        syn::TypeParamBound::Trait(tb) => {
            !matches!(tb.modifier, syn::TraitBoundModifier::Maybe(_)) && tb.path.segments.last().is_none_or(|s| s.ident != "ToOwned")
        }
        _ => true,
    };
    let mut params = syn::punctuated::Punctuated::<syn::GenericParam, syn::Token![,]>::new();
    for p in std::mem::take(&mut i.generics.params) {
        if let syn::GenericParam::Type(tp) = &p
            && tp.ident == t
        {
            bounds.extend(tp.bounds.iter().filter(|b| keep(b)).cloned());
            continue;
        }
        params.push(p);
    }
    if let Some(w) = &mut i.generics.where_clause {
        let mut preds = syn::punctuated::Punctuated::<syn::WherePredicate, syn::Token![,]>::new();
        for p in std::mem::take(&mut w.predicates) {
            if let syn::WherePredicate::Type(pt) = &p {
                if is_t(&pt.bounded_ty) {
                    bounds.extend(pt.bounds.iter().filter(|b| keep(b)).cloned());
                    continue;
                }
                if is_owned(&pt.bounded_ty) {
                    owned_bounds.extend(pt.bounds.iter().cloned());
                    continue;
                }
            }
            preds.push(p);
        }
        w.predicates = preds;
    }
    // Biçime özgü parametre ve sınırlar.
    let mut extra_preds: Vec<String> = vec![];
    let bstr = |bs: &[syn::TypeParamBound]| bs.iter().map(|b| quote::ToTokens::to_token_stream(b).to_string()).collect::<Vec<_>>().join(" + ");
    match name {
        "dilim" => {
            params.push(syn::parse_str("__R2rU").ok()?);
            let mut u: Vec<String> = if cow { vec!["::core::clone::Clone".to_string()] } else { vec![] };
            if !bounds.is_empty() {
                u.push(bstr(&bounds)); // `[U]: B` yerine `U: B` (dilim impl'leri öğeye dayanır)
            }
            if !u.is_empty() {
                extra_preds.push(format!("__R2rU: {}", u.join(" + ")));
            }
            if !owned_bounds.is_empty() {
                extra_preds.push(format!("{owned}: {}", bstr(&owned_bounds)));
            }
        }
        "boyutlu" => {
            params.push(syn::parse_str("__R2rT").ok()?);
            let mut u: Vec<String> = if cow { vec!["::core::clone::Clone".to_string()] } else { vec![] };
            if !bounds.is_empty() {
                u.push(bstr(&bounds));
            }
            if !u.is_empty() {
                extra_preds.push(format!("__R2rT: {}", u.join(" + ")));
            }
            if !owned_bounds.is_empty() {
                extra_preds.push(format!("{owned}: {}", bstr(&owned_bounds)));
            }
        }
        _ => {} // somut biçim: sınırları Rust'ın denetimi doğrular
    }
    i.generics.params = params;
    // `T` → biçim, `T::Owned` → sahip (impl'in her yerinde).
    struct Sub<'s> {
        t: &'s str,
        form: syn::Type,
        owned: syn::Type,
    }
    impl VisitMut for Sub<'_> {
        fn visit_type_mut(&mut self, ty: &mut syn::Type) {
            let s = quote::ToTokens::to_token_stream(&*ty).to_string().replace(' ', "");
            if s == self.t {
                *ty = self.form.clone();
                return;
            }
            if s == format!("{}::Owned", self.t) || s.ends_with(&format!("<{}asToOwned>::Owned", self.t)) {
                *ty = self.owned.clone();
                return;
            }
            syn::visit_mut::visit_type_mut(self, ty);
        }
        fn visit_expr_path_mut(&mut self, e: &mut syn::ExprPath) {
            // `T::Owned::deserialize(..)` → `<Sahip>::deserialize(..)`
            let s = quote::ToTokens::to_token_stream(&*e).to_string().replace(' ', "");
            let pre = format!("{}::Owned::", self.t);
            if let Some(rest) = s.strip_prefix(&pre)
                && let Ok(p) = syn::parse_str::<syn::ExprPath>(&format!(
                    "<{}>::{rest}",
                    quote::ToTokens::to_token_stream(&self.owned)
                ))
            {
                *e = p;
                return;
            }
            syn::visit_mut::visit_expr_path_mut(self, e);
        }
    }
    let mut sub = Sub { t, form: form_ty, owned: owned_ty };
    sub.visit_item_impl_mut(&mut i);
    let mut wc = i.generics.where_clause.take().unwrap_or_else(|| syn::parse_quote!(where));
    for p in &extra_preds {
        wc.predicates.push(syn::parse_str(p).ok()?);
    }
    if !wc.predicates.is_empty() {
        i.generics.where_clause = Some(wc);
    }
    i.attrs.retain(|a| !a.path().is_ident("doc"));
    i.attrs.insert(0, syn::parse_quote!(#[cfg(feature = "rattle")]));
    let mut body = quote::ToTokens::to_token_stream(&i).to_string();
    if FORMS.iter().any(|f| f.0 == name && f.3) {
        // Rattle'da `Path`/`OsStr`/`CStr` tip değil, impl'leri referansta (`rewrite_unsized_impls`):
        // `(**self).m()` → `(&**self).m()` (Rust'ta da `&T` impl'iyle aynı sonuç).
        // Rattle'da `Cow<OsStr>`'ın `Deref`'i yok: iki hâli ayrı ayrı açılır.
        let form = if cow && name == "OsStr" {
            "(& match self { Cow :: Borrowed (it) => * it , Cow :: Owned (it) => it . as_os_str () , }) ."
        } else {
            "(& * * self) ."
        };
        body = body.replace("(* * self) .", form);
    }
    Some(format!("// rattle-tr: Rattle'da `Cow`/`Box` biçim biçim ayrı tip; asıl genel impl'in `{name}` biçimi (rust2rattle).\n{body}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_impl_is_split_for_str_and_slices() {
        let base = "impl Tr for str {}\nimpl<U: Tr> Tr for [U] {}\n";
        let src = "impl<'a, T> Tr for &'a T where T: ?Sized + Tr { fn go(&self) { (**self).go() } }\n";
        let (out, n) = rewrite(src, &[0, 1, 2, 3, 4, 5], &format!("{base}{src}"));
        assert_eq!(n, 1);
        for form in ["& 'a str", "& 'a [__R2rU]", "& 'a __R2rT"] {
            assert!(out.contains(&format!("Tr for {form} ")), "{form}: {out}");
        }
        assert!(!out.contains("Path"), "{out}");
        assert_eq!(rewrite(src, &[0, 1, 2], src).1, 0); // `str`'ın kendi impl'i yok: ayırmaya gerek yok
    }

    #[test]
    fn serde_cow() {
        let src = "impl<'a, T> Serialize for Cow<'a, T>\nwhere\n    T: ?Sized + Serialize + ToOwned,\n{\n    fn serialize<S>(&self, s: S) -> Result<S::Ok, S::Error> where S: Serializer { (**self).serialize(s) }\n}\n";
        let (out, n) = rewrite(src, &[0, 1, 2], "impl Serialize for str {}\nimpl<T> Serialize for [T] {}");
        assert_eq!(n, 1, "{out}");
        assert!(out.contains("Cow < 'a , str >"), "{out}");
        assert!(out.contains("Cow < 'a , [__R2rU] >"), "{out}");
        assert!(out.contains("__R2rU : :: core :: clone :: Clone + Serialize"), "{out}");
        let de = "impl<'de, 'a, T> Deserialize<'de> for Cow<'a, T>\nwhere\n    T: ?Sized + ToOwned,\n    T::Owned: Deserialize<'de>,\n{\n    fn deserialize<D>(d: D) -> Result<Self, D::Error> where D: Deserializer<'de> { T::Owned::deserialize(d).map(Cow::Owned) }\n}\n";
        let (out, n) = rewrite(de, &[0, 2], "");
        assert_eq!(n, 1);
        assert!(out.contains("< :: __r2r_std :: string :: String > :: deserialize"), "{out}");
        assert!(out.contains("__R2rT : Deserialize < 'de >"), "{out}");
    }
}
