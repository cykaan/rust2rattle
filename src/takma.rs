//! `pub type RcOrArc<T> = std::sync::Arc<T>;` gibi bir takma adın boyutsuz tiple kullanılması (`RcOrArc<str>`, sea-query).
//! Rattle takma adın parametresini boyutlu sayar; `Arc<str>`'in kendisini tanır. Kullanılan her boyutsuz tip için takma
//! adın yanına parametresiz bir takma ad yazılır (`__R2rRcOrArc_str`), kullanan yer ona döner. İki dilde de aynı tiptir.

use crate::dilim::Texts;
use crate::esit::each_edit;
use crate::metinsi::{Attempt, Outcome};
use crate::soyut::{Edit, each_crate, toks};
use std::collections::BTreeSet;
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, rule)
}

/// Parametresini olduğu gibi geçiren takma adlar: (ad, hedefin yolu, satırın yeri).
fn aliases(ast: &syn::File) -> Vec<(String, String, std::ops::Range<usize>)> {
    struct V(Vec<(String, String, std::ops::Range<usize>)>);
    impl<'a> Visit<'a> for V {
        fn visit_item_type(&mut self, t: &'a syn::ItemType) {
            let ps: Vec<_> = t.generics.params.iter().collect();
            if let [syn::GenericParam::Type(p)] = ps.as_slice()
                && let syn::Type::Path(to) = &*t.ty
                && let Some(last) = to.path.segments.last()
                && let syn::PathArguments::AngleBracketed(a) = &last.arguments
                && a.args.len() == 1
                && p.ident == toks(&a.args[0])
            {
                let path = toks(&to.path).replace(' ', "");
                self.0.push((t.ident.to_string(), path[..path.rfind('<').unwrap_or(path.len())].to_string(), t.span().byte_range()));
            }
        }
    }
    let mut v = V(vec![]);
    v.visit_file(ast);
    v.0
}

fn unsized_arg(t: &syn::Type) -> bool {
    match t {
        syn::Type::Path(p) => p.path.is_ident("str"),
        syn::Type::Slice(_) | syn::Type::TraitObject(_) => true,
        _ => false,
    }
}

/// `Ad<boyutsuz>` geçen yerler: (yer, ad, tip).
fn uses(ast: &syn::File, names: &BTreeSet<String>) -> Vec<(std::ops::Range<usize>, String, String)> {
    struct V<'n>(&'n BTreeSet<String>, Vec<(std::ops::Range<usize>, String, String)>);
    impl<'a> Visit<'a> for V<'_> {
        fn visit_path(&mut self, p: &'a syn::Path) {
            for s in &p.segments {
                if let syn::PathArguments::AngleBracketed(a) = &s.arguments
                    && self.0.contains(&s.ident.to_string())
                    && a.args.len() == 1
                    && let syn::GenericArgument::Type(t) = &a.args[0]
                    && unsized_arg(t)
                {
                    let from = p.segments.first().map_or(s.span(), |f| f.ident.span()).byte_range().start;
                    self.1.push((from..s.span().byte_range().end, s.ident.to_string(), toks(t)));
                }
            }
            visit::visit_path(self, p);
        }
    }
    let mut v = V(names, vec![]);
    v.visit_file(ast);
    v.1
}

fn fixed(name: &str, arg: &str) -> String {
    let words: Vec<&str> = arg.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    format!("__R2r{name}_{}", words.join("_"))
}

fn rule(before: &Texts, _: usize, attempt: Attempt) -> Outcome {
    let asts: Vec<Option<syn::File>> = before.iter().map(|(_, t)| if t.contains("type ") || t.contains('<') { syn::parse_file(t).ok() } else { None }).collect();
    let defs: Vec<_> = asts.iter().map(|a| a.as_ref().map(aliases).unwrap_or_default()).collect();
    let names: BTreeSet<String> = defs.iter().flatten().map(|d| d.0.clone()).collect();
    if names.is_empty() {
        return None;
    }
    let used: Vec<_> = asts.iter().map(|a| a.as_ref().map(|a| uses(a, &names)).unwrap_or_default()).collect();
    let args: BTreeSet<(String, String)> = used.iter().flatten().map(|u| (u.1.clone(), u.2.clone())).collect();
    if args.is_empty() {
        return None;
    }
    // Takma adın durduğu modül: kökten yolu.
    let src = before[0].0.ancestors().find(|p| p.ends_with("src"))?.to_path_buf();
    let edits = |i: usize| -> Vec<Edit> {
        let mut out: Vec<Edit> = vec![];
        for (name, to, at) in &defs[i] {
            // Öznitelikler (`#[cfg(feature = ..)]`) yeni satıra da gelir: hangisi açıksa onunki.
            let t = &before[i].1[at.clone()];
            let head = &t[..t.find("type ").unwrap_or(0)];
            for (_, arg) in args.iter().filter(|(n, _)| n == name) {
                out.push((at.end..at.end, format!("\n#[doc(hidden)]\n#[allow(non_camel_case_types)]\n{head}type {} = {to}<{arg}>;", fixed(name, arg))));
            }
        }
        for (at, name, arg) in &used[i] {
            let Some(home) = defs.iter().position(|d| d.iter().any(|x| &x.0 == name)) else { continue };
            let module = crate::turet::module_path(&src, &before[home].0).join("::");
            let module = if module.is_empty() { String::new() } else { format!("{module}::") };
            out.push((at.clone(), format!("crate::{module}{}", fixed(name, arg))));
        }
        out.sort_by_key(|e| e.0.start);
        out
    };
    let all: Vec<(&str, Vec<Edit>)> = before.iter().enumerate().map(|(i, (_, t))| (t.as_str(), edits(i))).collect();
    each_edit(before, attempt, |t| all.iter().find(|(x, _)| *x == t).map(|(_, e)| e.clone()).unwrap_or_default(), "boyutsuz tipli takma ad kendi adıyla yazıldı")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takma_adlar() {
        let a = syn::parse_file("#[cfg(x)]\npub type R<T> = std::rc::Rc<T>;\ntype N = R<str>;\ntype M = R<u8>;\ntype P<T> = Vec<Option<T>>;").unwrap();
        let d = aliases(&a);
        assert_eq!((d.len(), d[0].1.as_str()), (1, "std::rc::Rc"));
        let u = uses(&a, &["R".to_string()].into());
        assert_eq!(u.len(), 1);
        assert_eq!(fixed("R", &u[0].2), "__R2rR_str");
    }
}
