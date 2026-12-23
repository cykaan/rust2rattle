//! Kapı: programda kabuğun Rattle'daki karşılığı. Kabuk (internet, komut çalıştırma, komut satırı) Rattle'a girmez, ama
//! onu çağıran kod girsin diye kabuğun her fonksiyonu Rattle'da aynı imzayla durur ve işi dışarıdan bağlanan bir fonksiyon
//! göstericisine (`OnceLock<fn(..) -> ..>`) verir. Gösterici her sonucu döndürebilir: çağıran kodun kanıtı kabuğun ne
//! döndürdüğüne dayanmaz. (Gövdesi `unimplemented!()` olan bir taklit çağrıdan sonrasını ulaşılmaz yapar, kanıt boş olurdu.)
//!
//! İmzadaki dış tip (`ureq::Agent`) numaralı bir karşılığa döner. İmzasında tip parametresi ya da `impl Trait` olan fonksiyonun kapısı kurulmaz; o ve ona bağlı olanlar eskisi
//! gibi kapanır (`kismi`). Yalnız türetmesi dış olan tipler (clap'in `Parser`'ı) türetmesi olmadan yazılır.

use super::*;
use kabukla::{BUILTIN_ATTRS, STD_DERIVES};
use quote::{ToTokens, format_ident, quote};
use syn::punctuated::Punctuated;

/// Aracın yazdığı kapı dosyaları: `x_kabuk.rs`'in yanındaki `x_kapi.rs` ve komut modeli.
pub(crate) fn is_gate(file: &str) -> bool {
    file.ends_with("_kapi.rs") || file.ends_with(crate::komut::FILE) || file.ends_with(OPAQUE)
}

/// Kabuk dosyasının kapısını yazar ve asıl dosyada `mod kabuk`'u Rattle'da ona bağlar. Döner: kapı sayısı.
pub(crate) fn file(ctx: &CrateCtx, shell: &Path, ast: &syn::File, names: &mut HashSet<String>) -> usize {
    let name = shell.file_name().unwrap_or_default().to_string_lossy().to_string();
    let Some(stem) = name.strip_suffix("_kabuk.rs") else {
        return 0;
    };
    let parent = shell.with_file_name(format!("{stem}.rs"));
    let Ok(text) = fs::read_to_string(&parent) else {
        return 0;
    };
    let path_line = format!("#[path = \"{name}\"]\nmod kabuk;");
    let Ok(past) = syn::parse_file(&text) else {
        return 0;
    };
    if !text.contains(&path_line) {
        return 0;
    }
    // Kabuk, dosyanın adlarını `use super::*` ile görür.
    let (mut imports, mut globs) = super::imports(&past);
    let (own, own_globs) = super::imports(ast);
    imports.extend(own);
    globs.extend(own_globs);
    globs.retain(|g| ctx.c.external.contains(g));
    let (items, n) = gates(ctx, ast, &imports, &globs, names);
    if n == 0 {
        return 0;
    }
    let gate = shell.with_file_name(format!("{stem}_kapi.rs"));
    let body = format!(
        "{}//! Kapı: `{name}`'in Rattle'daki karşılığı (rust2rattle). Her fonksiyon işi dışarıdan bağlanan göstericiye verir.\n#![allow(unused_imports, dead_code, private_interfaces)]\n\n{}\n",
        license_head(&text),
        items
    );
    let new = text.replacen(
        &path_line,
        &format!("#[cfg_attr(not(feature = \"rattle\"), path = \"{name}\")]\n#[cfg_attr(feature = \"rattle\", path = \"{stem}_kapi.rs\")]\nmod kabuk;"),
        1,
    );
    if fs::write(&gate, body).is_err() || fs::write(&parent, new).is_err() {
        return 0;
    }
    let _ = std::process::Command::new("rustfmt").args(["--edition", "2024"]).arg(&gate).status();
    n
}

/// Türetmesi dış olan tipin türetmeden gelen parametresiz kurucusu (`Cli::parse()`, clap): kabukta küçük bir fonksiyona
/// (`cli_parse()`) alınır, onu çağıran `main` kapıyla içeride kalır. Metodun tipin kendisini döndürdüğünü derleyici
/// doğrular; derlenmezse geri alınır.
pub(crate) fn lift_constructors(root: &Path) -> Vec<String> {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let mut report = vec![];
    for c in crates.iter().filter(|c| crate::program::is_program(&c.dir)) {
        let mut files = Vec::new();
        rust_files_all(&c.dir.join("src"), &HashSet::new(), &mut files);
        for f in files.iter().filter(|f| f.to_string_lossy().ends_with("_kabuk.rs")) {
            let parent = PathBuf::from(f.to_string_lossy().replace("_kabuk.rs", ".rs"));
            let (Ok(shell), Ok(text)) = (fs::read_to_string(f), fs::read_to_string(&parent)) else {
                continue;
            };
            let Some((new_text, new_shell, names)) = lift(&text, &shell) else {
                continue;
            };
            let ok = fs::write(&parent, new_text).is_ok()
                && fs::write(f, new_shell).is_ok()
                && port::cargo_ok(root, &c.pkg, &["--all-targets"]);
            if ok {
                report.push(format!("`{}`: {} kabukta küçük bir fonksiyona alındı", c.name, names.join(", ")));
            } else {
                fs::write(&parent, text).ok();
                fs::write(f, shell).ok();
            }
        }
    }
    report
}

/// (dosyanın, kabuğun) yeni metni ve alınan çağrılar.
fn lift(text: &str, shell: &str) -> Option<(String, String, Vec<String>)> {
    let sast = syn::parse_file(shell).ok()?;
    let foreign = |attrs: &[syn::Attribute]| {
        attrs.iter().filter(|a| a.path().is_ident("derive")).any(|a| {
            a.parse_args_with(Punctuated::<syn::Path, syn::Token![,]>::parse_terminated).is_ok_and(|l| {
                l.iter().any(|p| p.get_ident().is_none_or(|i| !STD_DERIVES.contains(&i.to_string().as_str())))
            })
        })
    };
    let types: HashSet<String> = sast
        .items
        .iter()
        .filter_map(|i| match i {
            syn::Item::Struct(s) if foreign(&s.attrs) => Some(s.ident.to_string()),
            syn::Item::Enum(e) if foreign(&e.attrs) => Some(e.ident.to_string()),
            _ => None,
        })
        .collect();
    let ast = syn::parse_file(text).ok()?;
    // Tipin kendi yazılmış metotları dış değildir.
    let own: HashSet<String> = [&ast, &sast].into_iter().flat_map(uyum::defined).collect();
    struct Calls<'a>(&'a HashSet<String>, &'a HashSet<String>, Vec<(std::ops::Range<usize>, String, String)>);
    impl<'a> Visit<'a> for Calls<'_> {
        fn visit_expr_call(&mut self, e: &'a syn::ExprCall) {
            if let syn::Expr::Path(p) = &*e.func
                && e.args.is_empty()
                && p.qself.is_none()
                && let [ty, m] = p.path.segments.iter().collect::<Vec<_>>()[..]
                && m.arguments.is_none()
                && self.0.contains(&ty.ident.to_string())
                && !self.1.contains(&m.ident.to_string())
            {
                let r = ty.ident.span().byte_range().start..e.paren_token.span.close().byte_range().end;
                self.2.push((r, ty.ident.to_string(), m.ident.to_string()));
            }
            visit::visit_expr_call(self, e);
        }
    }
    let mut v = Calls(&types, &own, vec![]);
    v.visit_file(&ast);
    if v.2.is_empty() {
        return None;
    }
    let (mut new, mut shell, mut names) = (text.to_string(), shell.trim_end().to_string(), vec![]);
    v.2.sort_by_key(|c| std::cmp::Reverse(c.0.start));
    for (r, ty, m) in v.2 {
        let f = format!("{}_{m}", ty.to_lowercase());
        new.replace_range(r, &format!("{f}()"));
        let call = format!("`{ty}::{m}()`");
        if !names.contains(&call) {
            shell.push_str(&format!("\n\npub(super) fn {f}() -> {ty} {{\n    {ty}::{m}()\n}}"));
            names.push(call);
        }
    }
    shell.push('\n');
    Some((new, shell, names))
}

/// Kapı dosyasının öğeleri (metin) ve içindeki fonksiyon + tip sayısı.
fn gates(
    ctx: &CrateCtx,
    ast: &syn::File,
    imports: &HashMap<String, Vec<String>>,
    globs: &[String],
    names: &mut HashSet<String>,
) -> (String, usize) {
    let clean = |f: &dyn Fn(&mut BodyVisitor)| {
        let mut b = BodyVisitor::new(ctx, imports, globs, None);
        f(&mut b);
        b.reasons.is_empty()
    };
    let mut out = String::new();
    let mut n = 0;
    let mut push = |t: proc_macro2::TokenStream| {
        out.push_str(&t.to_string());
        out.push_str("\n\n");
    };
    // Dıştaki tipler (kapısı kurulamayan) imzada geçerse o fonksiyon da kurulamaz: derleyici söyler, `kismi` kapatır.
    for item in &ast.items {
        match item {
            syn::Item::Use(u) => {
                let root = match &u.tree {
                    syn::UseTree::Path(p) => p.ident.to_string(),
                    syn::UseTree::Name(p) => p.ident.to_string(),
                    syn::UseTree::Rename(p) => p.ident.to_string(),
                    _ => String::new(),
                };
                if !ctx.c.external.contains(&root) {
                    push(u.to_token_stream());
                }
            }
            syn::Item::Fn(f) => {
                let sig = opaque(&f.sig, ctx, imports, names);
                if clean(&|b| b.visit_signature(&sig))
                    && let Some((slot, stub)) = gate(&f.attrs, &f.vis, &sig, None)
                {
                    push(slot);
                    push(stub);
                    n += 1;
                }
            }
            syn::Item::Impl(i) if i.trait_.is_none() && i.generics.params.is_empty() => {
                let ty = &i.self_ty;
                let mut stubs = vec![];
                for m in &i.items {
                    let syn::ImplItem::Fn(f) = m else { continue };
                    let sig = opaque(&f.sig, ctx, imports, names);
                    if clean(&|b| b.visit_signature(&sig))
                        && let Some((slot, stub)) = gate(&f.attrs, &f.vis, &sig, Some(ty))
                    {
                        push(slot);
                        stubs.push(stub);
                        n += 1;
                    }
                }
                if !stubs.is_empty() {
                    push(quote! { impl #ty { #(#stubs)* } });
                }
            }
            syn::Item::Struct(s) if clean(&|b| s.fields.iter().for_each(|f| b.visit_type(&f.ty))) => {
                let mut s = s.clone();
                plain(&mut s.attrs);
                s.fields.iter_mut().for_each(|f| plain(&mut f.attrs));
                push(s.to_token_stream());
                n += 1;
            }
            syn::Item::Enum(e)
                if clean(&|b| e.variants.iter().flat_map(|v| &v.fields).for_each(|f| b.visit_type(&f.ty))) =>
            {
                let mut e = e.clone();
                plain(&mut e.attrs);
                for v in &mut e.variants {
                    plain(&mut v.attrs);
                    v.fields.iter_mut().for_each(|f| plain(&mut f.attrs));
                }
                push(e.to_token_stream());
                n += 1;
            }
            _ => {}
        }
    }
    (out, n)
}

/// Dış tiplerin Rattle'daki karşılığı (`ureq::Agent` → `crate::r2r_dis::UreqAgent`): içi bilinmeyen bir numara. Çekirdek
/// onu yalnız kapıdan alıp kapıya verebilir; içine bakan kod derlenmez, kapanır.
pub(crate) const OPAQUE: &str = "r2r_dis.rs";

/// İmzadaki dış tipleri numaralı karşılıklarına çevirir; kullanılan adları `names`'e ekler. Tip parametresi alan dış tip
/// (`Response<Body>`) ve `*`'la gelen ad çevrilmez.
fn opaque(sig: &syn::Signature, ctx: &CrateCtx, imports: &HashMap<String, Vec<String>>, names: &mut HashSet<String>) -> syn::Signature {
    use syn::visit_mut::VisitMut;
    struct V<'a>(&'a CrateCtx<'a>, &'a HashMap<String, Vec<String>>, &'a mut HashSet<String>);
    impl VisitMut for V<'_> {
        fn visit_type_path_mut(&mut self, t: &mut syn::TypePath) {
            syn::visit_mut::visit_type_path_mut(self, t);
            let segs: Vec<String> = t.path.segments.iter().map(|s| s.ident.to_string()).collect();
            let full: Vec<String> = match self.1.get(&segs[0]) {
                Some(p) => p.iter().chain(&segs[1..]).cloned().collect(),
                None => segs,
            };
            let plain = t.qself.is_none() && t.path.segments.iter().all(|s| s.arguments.is_none());
            if plain && full.len() > 1 && self.0.c.external.contains(&full[0]) {
                let camel = |s: &String| {
                    s.split('_').map(|w| w[..1].to_uppercase() + &w[1..]).collect::<String>()
                };
                let last = full.last().map(camel).unwrap_or_default();
                let name = camel(&full[0]) + &last;
                let id = format_ident!("{name}");
                *t = syn::parse_quote!(crate::r2r_dis::#id);
                self.2.insert(name);
            }
        }
    }
    let mut sig = sig.clone();
    V(ctx, imports, names).visit_signature_mut(&mut sig);
    sig
}

/// Bütün kabuklar bitince: numaralı tiplerin modülü. Kaynağı başka crate'ten `#[path]` ile alan crate'e
/// (fl0wers-cli, fl0wers-mcp'nin dosyalarını) aynı modül bağlanır.
pub(crate) fn write_opaque(root: &Path, used: &HashMap<PathBuf, HashSet<String>>) {
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let line = |path: &str| {
        let at = if path.is_empty() { String::new() } else { format!("#[path = \"{path}\"]\n") };
        format!("\n#[cfg(feature = \"rattle\")]\n{at}mod r2r_dis;\n")
    };
    let add = |lib: &Path, text: String| {
        if let Ok(t) = fs::read_to_string(lib)
            && !t.contains("mod r2r_dis;")
        {
            let _ = fs::write(lib, t.trim_end().to_string() + "\n" + &text);
        }
    };
    for (dir, names) in used.iter().filter(|(_, n)| !n.is_empty()) {
        let lib = dir.join("src/lib.rs");
        let mut names: Vec<&String> = names.iter().collect();
        names.sort();
        let mut text = license_head(&fs::read_to_string(&lib).unwrap_or_default())
            + "//! Dış tiplerin Rattle'daki karşılığı (rust2rattle): kapıdan gelen, kapıya verilen bir numara.\n#![allow(dead_code)]\n";
        for n in names {
            text.push_str(&format!("\n#[derive(Clone, Debug)]\npub(crate) struct {n} {{\n    pub(crate) no: u64,\n}}\n"));
        }
        if fs::write(dir.join("src").join(OPAQUE), text).is_err() {
            continue;
        }
        add(&lib, line(""));
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().to_string()) else { continue };
        for c in crates.iter().filter(|c| c.dir != *dir && crate::program::is_program(&c.dir)) {
            let other = c.dir.join("src/lib.rs");
            let text = fs::read_to_string(&other).unwrap_or_default();
            // `#[path = "../../fl0wers-mcp/src/osmfetch.rs"]` → aynı klasör.
            let at = text.lines().find_map(|l| {
                let p = l.trim().strip_prefix("#[path = \"")?.strip_suffix("\"]")?;
                let i = p.find(&format!("{name}/src/"))?;
                Some(p[..i + name.len() + 5].to_string())
            });
            if let Some(at) = at {
                add(&other, line(&format!("{at}{OPAQUE}")));
            }
        }
    }
}

/// Dış türetmeleri ve yardımcı öznitelikleri (`#[arg(..)]`) çıkarır; std'ninkiler kalır.
fn plain(attrs: &mut Vec<syn::Attribute>) {
    attrs.retain_mut(|a| {
        if a.path().is_ident("derive") {
            let Ok(list) = a.parse_args_with(Punctuated::<syn::Path, syn::Token![,]>::parse_terminated) else {
                return false;
            };
            let keep: Vec<&syn::Path> =
                list.iter().filter(|p| p.get_ident().is_some_and(|i| STD_DERIVES.contains(&i.to_string().as_str()))).collect();
            if keep.is_empty() {
                return false;
            }
            *a = syn::parse_quote!(#[derive(#(#keep),*)]);
            return true;
        }
        !a.path().is_ident("cfg_attr") && a.path().get_ident().is_some_and(|i| BUILTIN_ATTRS.contains(&i.to_string().as_str()))
    });
}

/// Kapı bağlı değilken ne olur. `Result<_, String>` dönen iş hatasını söyler, program sürer (fl0wers: harita indirilemezse
/// tahminle devam eder). Dış tip (`ureq::Agent`) içi boş bir numara olarak döner; onu kullanan iş de kapıdadır. Gerisi durur.
fn unwired_arm(ret: &syn::ReturnType, id: &str) -> proc_macro2::TokenStream {
    let stop = format!("kapı bağlı değil: {id}");
    if let syn::ReturnType::Type(_, t) = ret
        && let syn::Type::Path(p) = &**t
        && let Some(last) = p.path.segments.last()
    {
        if last.ident == "Result"
            && let syn::PathArguments::AngleBracketed(a) = &last.arguments
            && a.args.len() == 2
            && a.args[1].to_token_stream().to_string() == "String"
        {
            let say = format!("not in the Rattle build yet: {id} (kapı bağlı değil)");
            return quote!(Err(#say.to_string()));
        }
        if p.path.segments.iter().any(|s| s.ident == "r2r_dis") {
            return quote!(#p { no: 0 });
        }
    }
    quote!(panic!(#stop))
}

/// Fonksiyonun göstericisi ve onu çağıran gövdesi.
fn gate(
    attrs: &[syn::Attribute],
    vis: &syn::Visibility,
    sig: &syn::Signature,
    ty: Option<&syn::Type>,
) -> Option<(proc_macro2::TokenStream, proc_macro2::TokenStream)> {
    struct Opaque(bool);
    impl<'a> Visit<'a> for Opaque {
        fn visit_type_impl_trait(&mut self, _: &'a syn::TypeImplTrait) {
            self.0 = true;
        }
        fn visit_type_never(&mut self, _: &'a syn::TypeNever) {
            self.0 = true;
        }
    }
    let mut o = Opaque(false);
    o.visit_signature(sig);
    let lifetimes_only = sig.generics.params.iter().all(|p| matches!(p, syn::GenericParam::Lifetime(l) if l.bounds.is_empty()));
    if o.0 || !lifetimes_only || sig.asyncness.is_some() || sig.unsafety.is_some() || sig.constness.is_some() || sig.variadic.is_some() {
        return None;
    }
    let cfgs: Vec<&syn::Attribute> = attrs.iter().filter(|a| a.path().is_ident("cfg")).collect();
    let (mut types, mut names, mut params) = (vec![], vec![], vec![]);
    for (n, a) in sig.inputs.iter().enumerate() {
        match a {
            syn::FnArg::Receiver(r) => {
                let ty = ty?;
                if r.colon_token.is_some() {
                    return None;
                }
                let lt = r.reference.as_ref().and_then(|(_, l)| l.as_ref());
                types.push(match (&r.reference, &r.mutability) {
                    (Some(_), Some(_)) => quote!(&#lt mut #ty),
                    (Some(_), None) => quote!(&#lt #ty),
                    _ => quote!(#ty),
                });
                names.push(quote!(self));
                let mut r = r.clone();
                if r.reference.is_none() {
                    r.mutability = None;
                }
                params.push(r.to_token_stream());
            }
            syn::FnArg::Typed(t) => {
                // Örüntülü parametre (`(m, a): (&M, &A)`) tek adla geçer.
                let (id, t) = (format_ident!("a{n}"), &t.ty);
                types.push(self_as(t, ty));
                names.push(quote!(#id));
                params.push(quote!(#id: #t));
            }
        }
    }
    let ret = match &sig.output {
        syn::ReturnType::Default => quote!(),
        syn::ReturnType::Type(_, t) => {
            let t = self_as(t, ty);
            quote!(-> #t)
        }
    };
    let (id, out, generics) = (&sig.ident, &sig.output, &sig.generics);
    let owner = ty.map(|t| t.to_token_stream().to_string().replace(|c: char| !c.is_alphanumeric(), "_").to_uppercase() + "_");
    let slot = format_ident!("KAPI_{}{}", owner.unwrap_or_default(), id.to_string().trim_start_matches("r#").to_uppercase());
    let binder = if generics.params.is_empty() { quote!() } else { quote!(for #generics) };
    let unwired = unwired_arm(&sig.output, &id.to_string());
    Some((
        quote! {
            #(#cfgs)*
            pub(crate) static #slot: std::sync::OnceLock<#binder fn(#(#types),*) #ret> = std::sync::OnceLock::new();
        },
        quote! {
            #(#cfgs)*
            #vis fn #id #generics (#(#params),*) #out {
                match #slot.get() {
                    Some(f) => f(#(#names),*),
                    None => #unwired,
                }
            }
        },
    ))
}

/// Göstericinin tipi `impl`'in dışında: `Self` tipin kendisi olur.
fn self_as(t: &syn::Type, ty: Option<&syn::Type>) -> proc_macro2::TokenStream {
    fn walk(ts: proc_macro2::TokenStream, ty: &proc_macro2::TokenStream) -> proc_macro2::TokenStream {
        ts.into_iter()
            .flat_map(|t| match t {
                proc_macro2::TokenTree::Ident(i) if i == "Self" => ty.clone(),
                proc_macro2::TokenTree::Group(g) => {
                    let inner = proc_macro2::Group::new(g.delimiter(), walk(g.stream(), ty));
                    proc_macro2::TokenTree::from(inner).into()
                }
                t => t.into(),
            })
            .collect()
    }
    match ty {
        Some(ty) => walk(t.to_token_stream(), &ty.to_token_stream()),
        None => t.to_token_stream(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kapi_imzayi_korur() {
        let c = Crate {
            name: "p".into(),
            pkg: "p".into(),
            web: false,
            dir: PathBuf::new(),
            external: HashSet::from(["ureq".to_string(), "clap".to_string()]),
        };
        let ctx = CrateCtx {
            c: &c,
            local_macros: HashSet::new(),
            local_types: HashSet::new(),
            ext_fields: HashMap::new(),
            enabled: vec![],
            from_deps: HashSet::new(),
        };
        let ast = syn::parse_file(
            "use super::*;\nuse clap::Parser;\nimpl Repo { pub fn git(&self, (a, b): (&str, u8)) -> Option<Self> { ureq::x() } }\nfn agent() -> ureq::Agent { x() }\nfn g<F: Fn()>(f: F) { ureq::y(f) }\n#[derive(clap::Args, Clone)]\n#[command(name = \"p\")]\nstruct Cli {\n    /// Ad.\n    #[arg(long)]\n    ad: String,\n}\n",
        )
        .unwrap();
        let mut names = HashSet::new();
        let (text, n) = gates(&ctx, &ast, &HashMap::new(), &[], &mut names);
        assert_eq!(n, 3, "{text}");
        assert_eq!(names, HashSet::from(["UreqAgent".to_string()]));
        let flat = text.replace([' ', '\n'], "");
        assert!(flat.contains("staticKAPI_REPO_GIT:std::sync::OnceLock<fn(&Repo,(&str,u8))->Option<Repo>>"), "{text}");
        assert!(flat.contains("pubfngit(&self,a1:(&str,u8))->Option<Self>{matchKAPI_REPO_GIT.get(){Some(f)=>f(self,a1)"), "{text}");
        assert!(flat.contains("#[derive(Clone)]structCli{") && !flat.contains("arg(") && !flat.contains("clap"), "{text}");
        assert!(flat.contains("fnagent()->crate::r2r_dis::UreqAgent{") && !flat.contains("fng<"), "{text}");
        assert!(syn::parse_file(&text).is_ok());
    }

    #[test]
    fn dis_kurucu_kabuga_alinir() {
        let shell = "use super::*;\n#[derive(Parser)]\npub(super) struct Cli { a: u8 }\n";
        let (t, s, n) = lift("fn main() {\n    let c = Cli::parse();\n    Cli::yeni();\n    Baska::parse();\n}\nimpl Cli { fn yeni() {} }\n", shell).unwrap();
        assert!(t.contains("let c = cli_parse();\n    Cli::yeni();\n    Baska::parse();"), "{t}");
        assert!(s.ends_with("pub(super) fn cli_parse() -> Cli {\n    Cli::parse()\n}\n"), "{s}");
        assert_eq!(n, ["`Cli::parse()`"]);
        assert!(lift("fn main() {}", shell).is_none());
    }
}
