//! Uyum (`rust2rattle uyum --rattle <rattle-deposu> <proje>`): Rattle derleyicisini beklemeden, kodun
//! Rattle'ın Rust lehçesinde (`.rs` dosyaları) takılacağı yerleri işaretler. Kaynaklar:
//! `rattle/docs/REFERENCE.md` "What is missing", `rattle/tests/dialect/README.md` "Limits" ve
//! Rattle'ın kütüphanesindeki (`rattle/library`) fonksiyon adları. Kabuk dosyalarına bakılmaz:
//! onlar Rattle'da dış kod olarak kalır.

use super::*;
use quote::ToTokens;

/// Rattle'da f64 üzerinden hesaplanıp bir kez daha yuvarlanır; Rust'ın libm sonucundan son
/// basamakta ayrılabilir (`rattle/library/core/src/num/elementary/narrow.rt`).
const ROUNDED_TWICE: &[&str] = &[
    "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "sinh", "cosh", "tanh", "asinh", "acosh",
    "atanh", "exp", "exp2", "exp_m1", "ln", "log", "log2", "log10", "ln_1p", "powf", "hypot",
    "cbrt", "sin_cos",
];
/// Rattle'ın kendi Rust lehçesi testlerinde geçen, derleyicinin bildiği derive'lar.
const DERIVES: &[&str] = &[
    "Debug",
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "Hash",
    "Default",
];

#[derive(Default)]
pub(crate) struct Findings {
    /// (dosya:satır, ne) — Rattle bunu reddeder.
    pub(crate) blockers: Vec<(String, String)>,
    /// (dosya:satır, ne) — derlenir ama dikkat.
    pub(crate) notes: Vec<(String, String)>,
}

/// Yöntem adını parametre alan makronun (`pub fn $ad(..)`) çağrılarındaki adlar: `get_single_type!(get_u16_be_err, ..)`
/// (zune-core). Metinde `fn get_u16_be_err` geçmediği için ayrıca toplanır.
fn macro_fn_names(text: &str) -> Vec<String> {
    struct V(HashSet<String>, Vec<String>);
    impl V {
        fn names(&mut self, m: &syn::Macro) {
            if !m.path.segments.last().is_some_and(|s| self.0.contains(&s.ident.to_string())) {
                return;
            }
            let args = m.tokens.to_string();
            self.1.extend(args.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| w.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') && w.len() > 1).map(String::from));
        }
    }
    impl<'a> Visit<'a> for V {
        fn visit_item_macro(&mut self, i: &'a syn::ItemMacro) {
            if i.ident.is_none() {
                self.names(&i.mac);
            }
        }
        fn visit_impl_item_macro(&mut self, i: &'a syn::ImplItemMacro) {
            self.names(&i.mac);
        }
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let makers = ast.items.iter().filter_map(|i| match i {
        syn::Item::Macro(m) if m.mac.tokens.to_string().contains("fn $") => m.ident.as_ref().map(|n| n.to_string()),
        _ => None,
    });
    let mut v = V(makers.collect(), vec![]);
    v.visit_file(&ast);
    v.1
}

/// Rattle'ın kütüphanesinde ve deponun `kutuphaneler/` klasöründe tanımlı bütün fonksiyon adları.
pub(crate) fn library_names(rattle: &Path) -> HashSet<String> {
    fn walk(d: &Path, out: &mut HashSet<String>) {
        let Ok(es) = fs::read_dir(d) else { return };
        for e in es.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rt" || x == "rs") {
                let t = fs::read_to_string(&p).unwrap_or_default();
                // Makrolar `ad!` olarak: `macro_rules! ad` ve `pub use ... as ad` takma adları
                // (Rattle'da `addr_of_mut!`, `address_of_mut`'un takma adı).
                for line in t.lines() {
                    let l = line.trim_start();
                    if let Some(r) = l.strip_prefix("macro_rules! ") {
                        let n: String = r
                            .chars()
                            .take_while(|c| c.is_alphanumeric() || *c == '_')
                            .collect();
                        if !n.is_empty() {
                            out.insert(format!("{n}!"));
                        }
                    } else if l.starts_with("pub use ") {
                        for part in l.split(" as ").skip(1) {
                            let n: String = part
                                .chars()
                                .take_while(|c| c.is_alphanumeric() || *c == '_')
                                .collect();
                            if !n.is_empty() {
                                out.insert(format!("{n}!"));
                            }
                        }
                    }
                }
                if t.contains("fn $") {
                    out.extend(macro_fn_names(&t));
                }
                let mut rest = t.as_str();
                while let Some(i) = rest.find("fn ") {
                    let before = rest[..i].chars().last();
                    rest = &rest[i + 3..];
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_') {
                        continue;
                    }
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_alphanumeric() || *c == '_')
                        .collect();
                    if !name.is_empty() {
                        out.insert(name);
                    }
                }
            }
        }
    }
    let mut out = HashSet::new();
    walk(&rattle.join("rattle/library"), &mut out);
    // Rattle'a taşıdığımız kütüphaneler (`--var` ile verilenler, örn. glam'ın skaler kopyası).
    walk(&rattle.join("kutuphaneler"), &mut out);
    // Döngüsü kesilmiş serde: yöntemlerinin bir kısmını makroyla tanımlıyor (`take_bool`), adları metinden alınır.
    let given = crate::bicim::SERDE.get().cloned();
    for d in given.into_iter().chain([rattle.join("kutuphaneler")]) {
        if crate::bicim::find_serde(&d).is_none() {
            continue;
        }
        walk(&d.join("serde/src"), &mut out);
        walk(&d.join("serde_core/src"), &mut out);
        for f in ["de/accept.rs", "de/raw.rs", "ser/emit.rs", "ser/raw.rs"] {
            let t = fs::read_to_string(d.join("serde_core/src").join(f)).unwrap_or_default();
            out.extend(t.split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| w.contains('_')).map(str::to_string));
        }
    }
    out
}

struct Scan<'a> {
    file: &'a str,
    library: &'a HashSet<String>,
    /// Projenin kendi tanımladığı fonksiyon/metot adları (bütün crate'ler).
    own: &'a HashSet<String>,
    external: &'a HashSet<String>,
    /// Varsayılanda açık özellikler: kapalı bir özelliğin altındaki kod Rattle derlemesinde yok.
    enabled: &'a [String],
    /// Dosya std'nin `Path`/`OsStr`/`CStr`'sini içe alıyor mu (crate'in aynı adlı kendi tipi olabilir: syn `Path`).
    std_unsized: bool,
    out: &'a mut Findings,
}

impl Scan<'_> {
    fn at(&self, span: proc_macro2::Span) -> String {
        format!("{}:{}", self.file, span.start().line)
    }
    fn block(&mut self, span: proc_macro2::Span, what: String) {
        let at = self.at(span);
        self.out.blockers.push((at, what));
    }
    fn note(&mut self, span: proc_macro2::Span, what: String) {
        let at = self.at(span);
        self.out.notes.push((at, what));
    }
}

impl<'ast> Visit<'ast> for Scan<'_> {
    // Kapalı özellik ya da Rattle hedefinde yanlış koşul altındaki deyim/ifade (serde_json'un
    // `#[cfg(feature = "preserve_order")]` satırı) Rattle derlemesinde yok.
    fn visit_stmt(&mut self, st: &'ast syn::Stmt) {
        // Rattle derlemesinde kapalı satırlar (ör. yalnız `debug_assert!` için kurulan ham işaretçi) denetlenmez.
        if !off_in_rattle(crate::stmt_attrs(st)) && !crate::attrs_off(crate::stmt_attrs(st), self.enabled) {
            visit::visit_stmt(self, st);
        }
    }
    fn visit_expr(&mut self, e: &'ast syn::Expr) {
        if !crate::attrs_off(crate::expr_attrs(e), self.enabled) {
            visit::visit_expr(self, e);
        }
    }
    fn visit_arm(&mut self, a: &'ast syn::Arm) {
        if !crate::attrs_off(&a.attrs, self.enabled) {
            visit::visit_arm(self, a);
        }
    }
    fn visit_item_struct(&mut self, st: &'ast syn::ItemStruct) {
        // Son alanı boyutsuz (`[u8]`, `str`, `dyn Tr`) yapı: Rattle'da "this has no size" (winnow'un `BStr([u8])`,
        // temel ölçüm 21 Ara).
        if !off_in_rattle(&st.attrs) && !crate::attrs_off(&st.attrs, self.enabled) {
            let last = match &st.fields {
                syn::Fields::Named(f) => f.named.last().map(|f| &f.ty),
                syn::Fields::Unnamed(f) => f.unnamed.last().map(|f| &f.ty),
                syn::Fields::Unit => None,
            };
            let unsized_ty = match last {
                Some(syn::Type::Slice(_)) | Some(syn::Type::TraitObject(_)) => true,
                Some(syn::Type::Path(p)) => p.path.is_ident("str") || p.path.is_ident("OsStr") || p.path.is_ident("Path") || p.path.is_ident("CStr"),
                _ => false,
            };
            if unsized_ty {
                self.block(st.ident.span(), format!("`struct {}`: son alanı boyutsuz; Rattle'da boyutsuz yapı yok", st.ident));
            }
        }
        visit::visit_item_struct(self, st);
    }
    fn visit_item_use(&mut self, u: &'ast syn::ItemUse) {
        if off_in_rattle(&u.attrs) || crate::attrs_off(&u.attrs, self.enabled) {
            return;
        }
        let t = quote::ToTokens::to_token_stream(&u.tree).to_string().replace(' ', "");
        if t.starts_with("core::arch") || t.starts_with("std::arch") {
            self.block(u.use_token.span, format!("`use {t}`: Rattle'da `core::arch` (işlemciye özgü komutlar, `asm!`) yok"));
        }
    }

    fn visit_item_type(&mut self, t: &'ast syn::ItemType) {
        if !off_in_rattle(&t.attrs) && !crate::attrs_off(&t.attrs, self.enabled) {
            visit::visit_item_type(self, t);
        }
    }
    fn visit_item_static(&mut self, s: &'ast syn::ItemStatic) {
        if matches!(s.mutability, syn::StaticMutability::Mut(_)) && !off_in_rattle(&s.attrs) {
            self.block(s.ident.span(), format!("`static mut {}`", s.ident));
        }
        visit::visit_item_static(self, s);
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        // Rattle derlemesinde kapalı kod (`#[cfg(not(feature = "rattle"))]`) denetlenmez.
        if off_in_rattle(&i.attrs) {
            return;
        }
        // `F: FnMut(&T)` gibi sınırda adı yazılmamış referans gizli bir `for<'a>`'dır (regex'te görüldü).
        struct Hidden(Vec<proc_macro2::Span>);
        impl<'b> Visit<'b> for Hidden {
            fn visit_parenthesized_generic_arguments(
                &mut self,
                p: &'b syn::ParenthesizedGenericArguments,
            ) {
                for t in &p.inputs {
                    if let syn::Type::Reference(r) = t
                        && r.lifetime.is_none()
                    {
                        self.0.push(r.and_token.span);
                    }
                }
            }
        }
        let mut h = Hidden(vec![]);
        h.visit_generics(&i.generics);
        for span in h.0 {
            self.note(
                span,
                "`impl` sınırında `Fn(&..)`: gizli `for<'a>`; kanıtsız derlenir, bu `impl`'i çağıran yerlerin kanıtı henüz üretilemiyor".into(),
            );
        }
        // Rattle kanıtı (pathfinding'de görüldü): "no proof can be generated yet for a call that needs a
        // bound between lifetimes which the function's trait doesn't have".
        if let Some(w) = &i.generics.where_clause {
            for p in &w.predicates {
                if let syn::WherePredicate::Type(t) = p
                    && let Some(b) = &t.lifetimes
                {
                    self.note(
                        b.for_token.span,
                        "`impl` sınırında `for<'a>`: kanıtsız derlenir; bu `impl`'in fonksiyonlarını çağıran yerlerin kanıtı henüz üretilemiyor".into(),
                    );
                }
            }
        }
        // Rattle: "not supported yet: an impl for `str` or a slice, of another crate's trait or with an
        // associated type" (ripgrep grep_matcher'de görüldü).
        let on_slice = match &*i.self_ty {
            syn::Type::Slice(_) => true,
            syn::Type::Path(p) => p.path.is_ident("str"),
            _ => false,
        };
        // Rattle'da `OsStr`, `CStr`, `Path` tip değil, `&` biçimi olan bir addır (`RefOsStr`); bir trait'i
        // onlar için yazmak "this has no size" ile reddedilir (clap_lex: `impl Sealed for OsStr`).
        if i.trait_.is_some()
            && let syn::Type::Path(p) = &*i.self_ty
            && p.path
                .segments
                .last()
                .is_some_and(|s| matches!(s.ident.to_string().as_str(), "OsStr" | "CStr" | "Path") && (self.std_unsized || !self.own.contains(&format!("struct {}", s.ident))))
        {
            use syn::spanned::Spanned;
            self.block(
                i.self_ty.span(),
                "trait `impl`'i `OsStr`/`CStr`/`Path` için: Rattle'da bunlar yalnız `&` biçimiyle var, trait'i ancak `str` ve dilimler alır".into(),
            );
        }
        // `rust2rattle port` bunları Rattle derlemesinde kapatır: `#[cfg(not(feature = "rattle"))]`.
        let off_in_rattle = i.attrs.iter().any(|a| {
            let t = quote_tokens(a).replace(' ', "");
            t.contains("not(feature=\"rattle\")")
        });
        if let (true, false, Some((_, t, _))) = (on_slice, off_in_rattle, &i.trait_) {
            let name = t
                .segments
                .last()
                .map(|s| s.ident.to_string())
                .unwrap_or_default();
            let assoc = i.items.iter().any(|x| matches!(x, syn::ImplItem::Type(_)));
            // Kendi trait'i de olsa imzada `Self::Owned` gibi bir ilişkili tip Rattle'da "this has no size"
            // ile reddedilir (heck: `impl ToKebabCase for str { fn to_kebab_case(&self) -> Self::Owned }`).
            let assoc_in_sig = i.items.iter().any(|x| match x {
                syn::ImplItem::Fn(f) => quote::ToTokens::to_token_stream(&f.sig)
                    .to_string()
                    .replace(" ", "")
                    .contains("Self::"),
                _ => false,
            });
            if assoc || assoc_in_sig || !self.own.contains(&name) {
                use syn::spanned::Spanned;
                self.block(
                    i.self_ty.span(),
                    format!("`impl {name} for` dilim ya da `str`: Rattle'da henüz yok (başka crate'in trait'i ya da ilişkili tip)"),
                );
            }
        }
        // Rattle: "a constant can't depend on a generic parameter, except to forward a bound's constant"
        // (memchr `const LOOP_SIZE: usize = 4 * V::BYTES`, num-traits `const ZERO: Self = Wrapping(T::ZERO)`).
        let params: Vec<String> = i
            .generics
            .type_params()
            .map(|p| p.ident.to_string())
            .collect();
        if !params.is_empty() && !off_in_rattle {
            for item in &i.items {
                let syn::ImplItem::Const(c) = item else {
                    continue;
                };
                if crate::uyum::off_in_rattle(&c.attrs) {
                    continue;
                }
                let forward = matches!(&c.expr, syn::Expr::Path(p) if p.path.segments.len() == 2);
                let text = quote::ToTokens::to_token_stream(&c.expr).to_string();
                let uses = params.iter().any(|p| text.contains(&format!("{p} ::")));
                if uses && !forward {
                    self.block(
                        c.ident.span(),
                        format!("`const {}` üreteç parametresine dayanıyor: Rattle'da yok (yalnız `T::X`'i aynen aktarmak olur)", c.ident),
                    );
                }
            }
        }
        visit::visit_item_impl(self, i);
    }
    fn visit_item(&mut self, item: &'ast syn::Item) {
        // `#[cfg(any())]` hiç derlenmez (rattle-tr kopyaları SIMD kodunu böyle kapatır).
        let attrs: &[syn::Attribute] = match item {
            syn::Item::Impl(x) => &x.attrs,
            syn::Item::Struct(x) => &x.attrs,
            syn::Item::Enum(x) => &x.attrs,
            syn::Item::Fn(x) => &x.attrs,
            syn::Item::Mod(x) => &x.attrs,
            syn::Item::Const(x) => &x.attrs,
            syn::Item::Static(x) => &x.attrs,
            syn::Item::Trait(x) => &x.attrs,
            syn::Item::Union(x) => &x.attrs,
            syn::Item::Use(x) => &x.attrs,
            syn::Item::Macro(x) => &x.attrs,
            _ => &[],
        };
        let never = attrs.iter().any(|a| {
            // `any()`: hiç derlenmez; `not(feature="rattle")`: Rattle derlemesinde kapalı; varsayılanda
            // kapalı bir özellik (`feature="arbitrary"`): Rattle derlemesi varsayılan özelliklerle yapılır.
            if !a.path().is_ident("cfg") {
                return false;
            }
            let t = quote_tokens(a).replace(' ', "");
            matches!(t.as_str(), "any()" | "not(feature=\"rattle\")")
                || t.starts_with("all(") && t.ends_with(",not(feature=\"rattle\"))")
                || t.strip_prefix("feature=\"").and_then(|r| r.strip_suffix('"')).is_some_and(|f| {
                    !f.contains('"') && f != "rattle" && !self.enabled.iter().any(|e| e == f)
                })
        });
        if !never {
            visit::visit_item(self, item);
        }
    }
    fn visit_item_enum(&mut self, e: &'ast syn::ItemEnum) {
        for a in e.attrs.iter().filter(|a| a.path().is_ident("repr")) {
            let t = a.meta.to_token_stream().to_string();
            for bad in ["C", "u128", "i128"] {
                if t.split(|c: char| !c.is_alphanumeric()).any(|w| w == bad) {
                    self.block(e.ident.span(), format!("`#[repr({bad})]` bir enum'da"));
                }
            }
        }
        visit::visit_item_enum(self, e);
    }
    fn visit_item_union(&mut self, u: &'ast syn::ItemUnion) {
        self.block(u.ident.span(), format!("`union {}`", u.ident));
        visit::visit_item_union(self, u);
    }
    fn visit_item_foreign_mod(&mut self, m: &'ast syn::ItemForeignMod) {
        let abi = m.abi.name.as_ref().map(|n| n.value()).unwrap_or_default();
        if abi == "system" {
            self.block(m.abi.extern_token.span, "`extern \"system\"`".into());
        }
        for i in &m.items {
            if let syn::ForeignItem::Static(s) = i {
                self.block(
                    s.ident.span(),
                    format!("`extern` bloğunda static `{}`", s.ident),
                );
            }
        }
        visit::visit_item_foreign_mod(self, m);
    }
    fn visit_attribute(&mut self, a: &'ast syn::Attribute) {
        let p = a.path();
        let span = p
            .segments
            .first()
            .map(|s| s.ident.span())
            .unwrap_or_else(proc_macro2::Span::call_site);
        if p.is_ident("repr") {
            let t = a.meta.to_token_stream().to_string();
            // `repr(C)` ve 128 bitlik `repr` yalnız enum'da yok (REFERENCE: "... `repr(C)` or 128-bit `repr`
            // on an enum"); onlara `visit_item_enum` bakar. Yapıda `repr(C)` olur (glam Rattle'da derlendi).
            for bad in ["packed"] {
                if t.split(|c: char| !c.is_alphanumeric()).any(|w| w == bad) {
                    self.block(span, format!("`#[repr({bad})]`"));
                }
            }
        } else if p.is_ident("link") {
            self.block(span, "`#[link]`".into());
        } else if p.is_ident("derive")
            && let Ok(list) = a.parse_args_with(
                syn::punctuated::Punctuated::<syn::Path, syn::Token![,]>::parse_terminated,
            )
        {
            for d in list {
                let name = d
                    .segments
                    .last()
                    .map(|s| s.ident.to_string())
                    .unwrap_or_default();
                if !(d.segments.len() == 1 && DERIVES.contains(&name.as_str())) {
                    let span = d.segments.first().map(|s| s.ident.span()).unwrap_or(span);
                    self.block(
                        span,
                        format!(
                            "`derive({})`: prosedürel makro, Rattle'da yok",
                            d.to_token_stream().to_string().replace(' ', "")
                        ),
                    );
                }
            }
        }
        visit::visit_attribute(self, a);
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        let name = m
            .path
            .segments
            .last()
            .map(|s| s.ident.to_string())
            .unwrap_or_default();
        let span = m
            .path
            .segments
            .last()
            .map(|s| s.ident.span())
            .unwrap_or_else(proc_macro2::Span::call_site);
        // `include!`/`include_str!`: Rattle'da yok (temel ölçüm, 21 Ara: serde_core'un `include!`'i).
        if ["asm", "global_asm", "naked_asm", "include_bytes", "include", "include_str"].contains(&name.as_str()) {
            self.block(span, format!("`{name}!`"));
        }
        visit::visit_macro(self, m);
    }
    fn visit_path(&mut self, p: &'ast syn::Path) {
        let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
        let span = p
            .segments
            .first()
            .map(|s| s.ident.span())
            .unwrap_or_else(proc_macro2::Span::call_site);
        if matches!(segs.as_slice(), [a, b, ..] if (a == "core" || a == "std") && b == "arch") {
            self.block(span, format!("`{}`", segs.join("::")));
        }
        if segs
            .last()
            .is_some_and(|l| l == "GlobalAlloc" || l == "read_volatile" || l == "write_volatile")
        {
            self.block(span, format!("`{}`", segs.join("::")));
        }
        if segs.ends_with(&["mem".into(), "discriminant".into()]) {
            self.note(
                span,
                "`mem::discriminant`: argümanı tip parametresiyse Rattle reddeder".into(),
            );
        }
        visit::visit_path(self, p);
    }
    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        // Rattle derlemesinde kapalı metot (kısmi taşıma) denetlenmez.
        if (off_in_rattle(&f.attrs) && f.sig.ident != "clone_from") || crate::attrs_off(&f.attrs, self.enabled) {
            return;
        }
        // Kapalı özelliğin metodu hiç derlenmez (quick-xml'in `serialize`'ı).
        if crate::attrs_off(&f.attrs, self.enabled) {
            return;
        }
        if f.sig.ident == "clone_from" && !off_in_rattle(&f.attrs) {
            self.block(
                f.sig.ident.span(),
                "yazılmış `clone_from` (Rattle'da `final`)".into(),
            );
        }
        visit::visit_impl_item_fn(self, f);
    }
    fn visit_expr_cast(&mut self, c: &'ast syn::ExprCast) {
        if let syn::Type::Ptr(p) = &*c.ty {
            if matches!(&*p.elem, syn::Type::Infer(_)) {
                self.block(
                    c.as_token.span,
                    "`as *const _` / `as *mut _`: hedef tip yazılmalı".into(),
                );
            } else {
                // Rattle kanıtı: "no rule proves this statement: this makes or follows a raw pointer".
                self.note(
                    c.as_token.span,
                    "ham işaretçi: kanıtsız derlenir, kanıtlı derleme elle kanıt (proofs/) ister"
                        .into(),
                );
            }
        }
        visit::visit_expr_cast(self, c);
    }
    fn visit_type_ptr(&mut self, p: &'ast syn::TypePtr) {
        // Rattle'da ham işaretçi yalnız boyutu belli tipe olur: `*const [T]`, `*const str`,
        // `*const dyn Trait` "this has no size, so it has to be behind a reference" ile reddedilir
        // (Rattle'ın kendi derleyicisinde görüldü: itoa 1.0.17, `as *const [MaybeUninit<u8>]`).
        let unsized_elem = match &*p.elem {
            syn::Type::Slice(_) | syn::Type::TraitObject(_) => true,
            syn::Type::Path(tp) => tp.qself.is_none() && tp.path.is_ident("str"),
            _ => false,
        };
        if unsized_elem {
            self.block(
                p.star_token.span,
                "boyutsuz tipe ham işaretçi (`*const [T]`, `*const str`, `*const dyn Trait`): Rattle reddeder".into(),
            );
        }
        visit::visit_type_ptr(self, p);
    }
    fn visit_expr_unsafe(&mut self, u: &'ast syn::ExprUnsafe) {
        self.note(
            u.unsafe_token.span,
            "`unsafe` blok: kanıtsız derlenir; kanıtlı derlemede ham işaretçi varsa elle kanıt (proofs/) ister".into(),
        );
        visit::visit_expr_unsafe(self, u);
    }
    fn visit_signature(&mut self, sig: &'ast syn::Signature) {
        // Rattle kanıtı fonksiyonun `for<'a>` sınırında durur ("the compiler can't yet check this item's
        // statement against its source"); trait tanımındaki `for<'a>` sorun değil (num-traits kanıtlandı).
        struct Hr(Vec<proc_macro2::Span>);
        impl<'b> Visit<'b> for Hr {
            fn visit_bound_lifetimes(&mut self, b: &'b syn::BoundLifetimes) {
                self.0.push(b.for_token.span);
            }
            fn visit_type_bare_fn(&mut self, _: &'b syn::TypeBareFn) {}
        }
        let mut hr = Hr(vec![]);
        hr.visit_generics(&sig.generics);
        for span in hr.0 {
            self.note(
                span,
                format!("`{}` içinde `for<'a>` sınırı: kanıtsız derlenir, kanıtlı derleme bu fonksiyonu henüz denetleyemiyor", sig.ident),
            );
        }
        visit::visit_signature(self, sig);
    }
    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        let name = m.method.to_string();
        if !self.library.is_empty() && !self.library.contains(&name) && !self.own.contains(&name) {
            self.block(
                m.method.span(),
                format!("`.{name}()`: Rattle'ın kütüphanesinde bu adda fonksiyon yok"),
            );
        }
        // Dilimin aynı adlı yöntemi dizin alır; argümansızı `Pin`'inki ve Rattle'da yok.
        if name == "get_unchecked_mut" && m.args.is_empty() {
            self.block(m.method.span(), "`Pin::get_unchecked_mut`: Rattle'da yok (sabitleme dilin parçası)".into());
        }
        if name == "as_ptr" || name == "as_mut_ptr" {
            self.note(
                m.method.span(),
                format!("`.{name}()` ham işaretçi: kanıtsız derlenir, kanıtlı derleme elle kanıt (proofs/) ister"),
            );
        }
        if ROUNDED_TWICE.contains(&name.as_str()) {
            self.note(
                m.method.span(),
                format!("`.{name}()`: Rattle'da sonuç Rust'tan son basamakta ayrılabilir"),
            );
        }
        visit::visit_expr_method_call(self, m);
    }
    fn visit_expr_call(&mut self, c: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = &*c.func {
            let segs: Vec<String> = p
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            if let [.., ty, f] = &segs[..]
                && ty == "Pin"
                && matches!(f.as_str(), "new_unchecked" | "get_unchecked_mut" | "map_unchecked" | "map_unchecked_mut")
            {
                self.block(p.path.segments.last().unwrap().ident.span(), format!("`Pin::{f}`: Rattle'da yok (sabitleme dilin parçası)"));
            }
            if let Some(why) = unknown_assoc(&segs, self.library, self.own, self.external) {
                self.block(p.path.segments.last().unwrap().ident.span(), why);
            }
        }
        visit::visit_expr_call(self, c);
    }
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if m.attrs
            .iter()
            .any(|a| a.path().is_ident("cfg") && quote_tokens(a).contains("test"))
        {
            return; // testler ayrı: Rattle onları da derler ama önce kod
        }
        // Rattle derlemesinde kapalı modül (foldhash'in adresle tohum üreten `global`'i) denetlenmez.
        if off_in_rattle(&m.attrs) {
            return;
        }
        visit::visit_item_mod(self, m);
    }
    fn visit_ident(&mut self, i: &'ast proc_macro2::Ident) {
        // Rattle'ın sözcük çözücüsü yalnız ASCII adları tanır: "no token starts with this character".
        if !i.to_string().is_ascii() {
            self.block(
                i.span(),
                format!("`{i}`: ASCII olmayan ad; Rattle bunu okuyamıyor"),
            );
        }
    }
    fn visit_where_predicate(&mut self, p: &'ast syn::WherePredicate) {
        // Rattle: "this has no size, so it has to be behind a reference" (hybrid-array: `[T]: Index<I>`).
        if let syn::WherePredicate::Type(t) = p
            && (matches!(t.bounded_ty, syn::Type::Slice(_))
                || matches!(&t.bounded_ty, syn::Type::Path(q) if q.path.is_ident("str")))
        {
            use syn::spanned::Spanned;
            self.block(
                t.bounded_ty.span(),
                "dilime ya da `str`'ye sınır (`[T]: Trait`): Rattle'da bunlar yalnız `&` ile var"
                    .into(),
            );
        }
        visit::visit_where_predicate(self, p);
    }
    fn visit_type_trait_object(&mut self, _: &'ast syn::TypeTraitObject) {
        // `dyn Trait<Assoc<T> = ..>` Rattle'da var; içine girilmez.
    }
    fn visit_assoc_type(&mut self, a: &'ast syn::AssocType) {
        // Rattle: "not supported yet: `Trait<Of<u8> = ..>`, except in a `dyn`" (hybrid-array:
        // `U: ArraySize<ArrayType<T> = [T; N]>`).
        if a.generics.is_some() {
            self.block(
                a.ident.span(),
                format!("`{}<..> = ..` sınırı (genel ilişkili tipe eşitlik): Rattle'da yalnız `dyn` içinde var", a.ident),
            );
        }
        visit::visit_assoc_type(self, a);
    }
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        // `#[test]` fonksiyonu geliştirme bağımlılıklarını kullanabilir (winnow: term_transcript); testler ayrı.
        if f.attrs.iter().any(|a| a.path().is_ident("test")) || off_in_rattle(&f.attrs) {
            return;
        }
        visit::visit_item_fn(self, f);
    }
}

pub(crate) fn off_in_rattle(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && (quote_tokens(a).replace(' ', "").contains("not(feature=\"rattle\")")
                // Rattle hedefinde her özellik seçiminde yanlış olan koşul (`#[cfg(windows)]`).
                || a.parse_args::<syn::Meta>().ok().and_then(|m| {
                    crate::cfg_value(&m, &[crate::FEATURES_UNKNOWN.to_string()])
                }) == Some(false))
    })
}

/// Dosyada tanımlanan fonksiyon ve metot adları (çağrılanlar değil).
/// `f32::sqrt(x)`, `Vec::with_capacity(n)` gibi kütüphane tipinin fonksiyonu Rattle'ın kütüphanesinde
/// ve projede yoksa neden (ör. `Vec::from_path_lossy`: bir kütüphanenin `Vec`'e eklediği fonksiyon).
pub(crate) fn unknown_assoc(
    segs: &[String],
    library: &HashSet<String>,
    own: &HashSet<String>,
    external: &HashSet<String>,
) -> Option<String> {
    let [.., ty, f] = segs else { return None };
    let std_ty = ty.starts_with(|c: char| c.is_uppercase())
        || [
            "f32", "f64", "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
            "str", "char", "mem", "ptr", "cmp", "iter", "array",
        ]
        .contains(&ty.as_str());
    (std_ty
        && !external.contains(&segs[0])
        && !library.is_empty()
        && !library.contains(f)
        && !own.contains(f)
        && f.starts_with(|c: char| c.is_lowercase()))
    .then(|| format!("`{ty}::{f}`: Rattle'ın kütüphanesinde bu adda fonksiyon yok"))
}

/// Dosyada std'nin boyutsuz tiplerinin yolu geçiyor mu.
pub(crate) fn names_std_unsized(text: &str) -> bool {
    // Dosya aynı adı kendisi tanımlıyorsa (clap_builder'ın `struct OsStr`'i) `impl .. for OsStr` onunkidir.
    if text.lines().any(|l| !l.trim_start().starts_with("//") && ["OsStr", "CStr", "Path"].iter().any(|n| l.contains(&format!("struct {n} ")) || l.contains(&format!("struct {n}(")))) {
        return false;
    }
    let t = text.replace(' ', "");
    ["std::path", "std::ffi", "core::ffi", "alloc::ffi", "std::{"].iter().any(|p| t.contains(p))
}

/// Crate'in kendi tanımladığı `Path`/`OsStr`/`CStr` (makro içinde de: syn `ast_struct! { pub struct Path .. }`).
pub(crate) fn own_unsized_names(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).collect();
    words
        .windows(2)
        .filter(|w| matches!(w[0], "struct" | "enum") && matches!(w[1], "OsStr" | "CStr" | "Path"))
        .map(|w| w[1].to_string())
        .collect()
}

pub(crate) fn defined(ast: &syn::File) -> HashSet<String> {
    struct D(HashSet<String>);
    impl<'ast> Visit<'ast> for D {
        fn visit_item_trait(&mut self, t: &'ast syn::ItemTrait) {
            self.0.insert(t.ident.to_string());
            visit::visit_item_trait(self, t);
        }
        fn visit_signature(&mut self, s: &'ast syn::Signature) {
            self.0.insert(s.ident.to_string());
            visit::visit_signature(self, s);
        }
    }
    let mut d = D(HashSet::new());
    d.visit_file(ast);
    d.0.extend(own_unsized_names(&quote::ToTokens::to_token_stream(ast).to_string()).into_iter().map(|n| format!("struct {n}")));
    // Makroyla üretilen fonksiyonlar (fastrand'ın `rng_integer!(u8, ...)` → `fn u8`): gövdesinde
    // `fn $ad` olan bir yerel makronun çağrılarındaki her ad, crate'in kendi adı sayılır.
    struct M(HashSet<String>);
    impl<'ast> Visit<'ast> for M {
        fn visit_item_macro(&mut self, m: &'ast syn::ItemMacro) {
            let body = m.mac.tokens.to_string();
            if let (Some(name), true) = (&m.ident, body.contains("fn $")) {
                self.0.insert(name.to_string());
            }
            visit::visit_item_macro(self, m);
        }
    }
    let mut m = M(HashSet::new());
    m.visit_file(ast);
    if !m.0.is_empty() {
        struct U<'m>(&'m HashSet<String>, HashSet<String>);
        impl<'ast> Visit<'ast> for U<'_> {
            fn visit_macro(&mut self, mac: &'ast syn::Macro) {
                if mac
                    .path
                    .get_ident()
                    .is_some_and(|i| self.0.contains(&i.to_string()))
                {
                    idents(mac.tokens.clone(), &mut self.1);
                }
                visit::visit_macro(self, mac);
            }
        }
        fn idents(ts: proc_macro2::TokenStream, out: &mut HashSet<String>) {
            for t in ts {
                match t {
                    proc_macro2::TokenTree::Ident(i) => {
                        out.insert(i.to_string());
                    }
                    proc_macro2::TokenTree::Group(g) => idents(g.stream(), out),
                    _ => {}
                }
            }
        }
        let mut u = U(&m.0, HashSet::new());
        u.visit_file(ast);
        d.0.extend(u.1);
    }
    d.0
}

/// Bağımlılıkların kodda geçen adları. Kayıttakiler `Crate::external`'dan düşer; burada onlar da var.
pub(crate) fn dependency_names(dir: &Path) -> HashSet<String> {
    std::fs::read_to_string(dir.join("Cargo.toml"))
        .ok()
        .and_then(|t| t.parse::<toml::Table>().ok())
        .and_then(|t| t.get("dependencies")?.as_table().map(|d| d.keys().map(|k| k.replace('-', "_")).collect()))
        .unwrap_or_default()
}

/// Dosyanın bağımlılıklardan adıyla aldığı her şey (`use proc_macro2::Literal`).
pub(crate) fn imported_names(ast: &syn::File, deps: &HashSet<String>, out: &mut HashSet<String>) {
    let mut items = vec![];
    crate::dilim::items_deep(&ast.items, &mut items);
    for it in items {
        if let syn::Item::Use(u) = it {
            imported(&u.tree, false, deps, out);
        }
    }
}

fn imported(t: &syn::UseTree, inside: bool, external: &HashSet<String>, out: &mut HashSet<String>) {
    match t {
        syn::UseTree::Path(p) => imported(&p.tree, inside || external.contains(&p.ident.to_string()), external, out),
        syn::UseTree::Group(g) => g.items.iter().for_each(|x| imported(x, inside, external, out)),
        syn::UseTree::Name(n) if inside => {
            out.insert(n.ident.to_string());
        }
        syn::UseTree::Rename(r) if inside => {
            out.insert(r.rename.to_string());
        }
        _ => {}
    }
}

/// Bir crate'in kabuk olmayan dosyalarını tarar.
pub(crate) fn check(
    c: &Crate,
    files: &[(String, syn::File)],
    library: &HashSet<String>,
    own: &HashSet<String>,
) -> Findings {
    let mut out = Findings::default();
    let (enabled, _, _) = crate::port::default_features(&c.dir);
    let deps = dependency_names(&c.dir);
    if c.dir.join("build.rs").exists() && !crate::betik::pinned(&c.dir) {
        out.blockers
            .push(("build.rs".into(), "derleme betiği: Rattle'da yok".into()));
    }
    for (rel, ast) in files.iter().filter(|(rel, _)| !is_shell(rel)) {
        // Bütünü kapalı dosya: başında `#![cfg(feature = "x86")]`, özellik kapalı (zune-jpeg'in işlemciye özel yolları).
        if crate::attrs_off(&ast.attrs, &enabled) || off_in_rattle(&ast.attrs) {
            continue;
        }
        // Dış crate'ten adıyla alınan tipler (`use proc_macro2::Literal`): fonksiyonları o crate'in kaydında.
        let mut external = c.external.clone();
        imported_names(ast, &deps, &mut external);
        let mut s = Scan {
            file: rel,
            library,
            own,
            external: &external,
            enabled: &enabled,
            std_unsized: names_std_unsized(&quote::ToTokens::to_token_stream(ast).to_string()),
            out: &mut out,
        };
        s.visit_file(ast);
    }
    out
}

pub(crate) fn report(results: &[(String, Findings)]) -> String {
    let mut s = String::from(
        "# Rattle uyum raporu\n\nKabuk dosyaları hariç. **Engel**: Rattle'ın Rust lehçesi bunu reddeder. **Not**: derlenir, ama dikkat.\n\n| Crate | Engel | Not |\n|---|---:|---:|\n",
    );
    for (name, f) in results {
        s.push_str(&format!(
            "| {name} | {} | {} |\n",
            f.blockers.len(),
            f.notes.len()
        ));
    }
    for (name, f) in results
        .iter()
        .filter(|(_, f)| !f.blockers.is_empty() || !f.notes.is_empty())
    {
        s.push_str(&format!("\n## {name}\n"));
        if !f.blockers.is_empty() {
            s.push_str("\n### Engel\n\n");
            for (at, what) in &f.blockers {
                s.push_str(&format!("- {at} — {what}\n"));
            }
        }
        if !f.notes.is_empty() {
            // Aynı notu tekrar tekrar yazmamak için türüne göre topla.
            let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for (at, what) in &f.notes {
                by.entry(what.as_str()).or_default().push(at.as_str());
            }
            s.push_str("\n### Not\n\n");
            for (what, ats) in by {
                s.push_str(&format!(
                    "- {what} — {} yerde: {}\n",
                    ats.len(),
                    ats.iter().take(4).cloned().collect::<Vec<_>>().join(", ")
                ));
            }
        }
    }
    s
}

/// Metindeki (makro çağrıları dahil) ilk ASCII olmayan ad: Rattle'ın sözcük çözücüsü bunları okuyamıyor
/// (bitflags'in testindeki `const 一 = 1;`).
pub(crate) fn non_ascii_ident(text: &str) -> Option<String> {
    fn walk(ts: proc_macro2::TokenStream) -> Option<String> {
        for t in ts {
            match t {
                proc_macro2::TokenTree::Ident(i) if !i.to_string().is_ascii() => {
                    return Some(i.to_string());
                }
                proc_macro2::TokenTree::Group(g) => {
                    if let Some(x) = walk(g.stream()) {
                        return Some(x);
                    }
                }
                _ => {}
            }
        }
        None
    }
    walk(text.parse().ok()?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn makroyla_uretilen_yontem_adlari() {
        let n = super::macro_fn_names("macro_rules! g { ($a:tt, $t:ty) => { impl R { pub fn $a(&self) -> $t { 0 } } } }\nmacro_rules! h { ($a:tt) => {} }\ng!(get_u16_be_err, u16);\nh!(baska);\n");
        assert_eq!(n, ["get_u16_be_err", "u16"]);
    }
}
