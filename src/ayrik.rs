//! Aynı dilimden birden çok `&mut` veren ham kod (slab). Kanıtlı hedefte dilim, yerlerin arasından bölünür (`split_at_mut`):
//! aynı yerler aynı sırayla döner. Öbür hedeflerde kod değişmez.

use crate::dilim::Texts;
use crate::soyut::{Edit, PROOF_FEATURE, apply, each_crate, proof_feature, toks};
use std::path::Path;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

pub(crate) fn run(root: &Path) -> Vec<String> {
    each_crate(root, split_slices)
}

fn split_slices(before: &Texts, li: usize, attempt: &dyn Fn(&Texts) -> bool) -> Option<Result<String, &'static str>> {
    let mut texts = before.clone();
    let mut n = 0;
    for (_, t) in &mut texts {
        let edits = split_edits(t);
        n += edits.len();
        *t = apply(t, edits);
    }
    if n == 0 {
        return None;
    }
    proof_feature(before, li)?;
    if !attempt(&texts) {
        return Some(Err("ayrık `&mut`ler kanıtlı hedef için dilim bölünerek yazılamadı"));
    }
    Some(Ok(format!("{n} yöntem ayrık `&mut`leri kanıtlı hedefte dilimi bölerek veriyor (ham gösterici yerine)")))
}

fn squeeze(t: &impl quote::ToTokens) -> String {
    toks(t).replace(' ', "")
}

fn split_edits(text: &str) -> Vec<Edit> {
    struct Find<'a> {
        text: &'a str,
        out: Vec<Edit>,
    }
    impl<'ast> Visit<'ast> for Find<'_> {
        fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
            let new = two_places(self.text, f).or_else(|| many_places(self.text, f));
            if let Some(new) = new {
                let r = f.block.span().byte_range();
                let old = &self.text[r.clone()];
                self.out.push((r, format!("{{\n#[cfg(not(feature = \"{PROOF_FEATURE}\"))]\n{old}\n#[cfg(feature = \"{PROOF_FEATURE}\")]\n{new}\n}}")));
            }
            visit::visit_impl_item_fn(self, f);
        }
    }
    if !text.contains(".as_mut_ptr()") || text.contains(PROOF_FEATURE) {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut f = Find { text, out: vec![] };
    f.visit_file(&ast);
    f.out
}

/// `let ad = değer;`
fn let_of(s: &syn::Stmt) -> Option<(String, String)> {
    let syn::Stmt::Local(l) = s else { return None };
    let syn::Pat::Ident(p) = &l.pat else { return None };
    Some((p.ident.to_string(), squeeze(&l.init.as_ref()?.expr)))
}

/// `let p = X.as_mut_ptr(); let a = p.add(i); let b = p.add(j);`: gerisi (`&mut *a`) başvuruyla da aynı yazılır.
fn two_places(text: &str, f: &syn::ImplItemFn) -> Option<String> {
    let at = f.block.stmts.windows(3).position(|w| {
        let (Some((p, x)), Some((_, a)), Some((_, b))) = (let_of(&w[0]), let_of(&w[1]), let_of(&w[2])) else { return false };
        x.ends_with(".as_mut_ptr()") && a.starts_with(&format!("{p}.add(")) && b.starts_with(&format!("{p}.add("))
    })?;
    let s = &f.block.stmts[at..at + 3];
    let ((p, x), (a, i), (b, j)) = (let_of(&s[0])?, let_of(&s[1])?, let_of(&s[2])?);
    let key = |t: &str| t.strip_prefix(&format!("{p}.add("))?.strip_suffix(')').map(str::to_string);
    let (x, i, j) = (x.strip_suffix(".as_mut_ptr()")?, key(&i)?, key(&j)?);
    let whole = f.block.span().byte_range();
    let (from, to) = (s[0].span().byte_range().start - whole.start, s[2].span().byte_range().end - whole.start);
    let mut new = text[whole].to_string();
    new.replace_range(
        from..to,
        &format!("let ({a}, {b}) = if {i} < {j} {{\nlet (low, high) = {x}.split_at_mut({j});\n(&mut low[{i}], &mut high[0])\n}} else {{\nlet (low, high) = {x}.split_at_mut({i});\n(&mut high[0], &mut low[{j}])\n}};"),
    );
    Some(new)
}

/// slab'ın `get_disjoint_mut`'u: önce anahtarlar denetlenir (aynı hatalar, aynı sıra), sonra dilim küçükten büyüğe bölünür.
fn many_places(text: &str, f: &syn::ImplItemFn) -> Option<String> {
    const TAIL: &str = "letmutres=MaybeUninit::<[&mutT;N]>::uninit();letres_ptr=res.as_mut_ptr()as*mut&mutT;for(i,&key)inkeys.iter().enumerate(){ifkey>=entries_len{returnErr(GetDisjointMutError::IndexOutOfBounds);}matchunsafe{&mut*entries_ptr.add(key)}{Entry::Vacant(_)=>returnErr(GetDisjointMutError::IndexVacant),Entry::Occupied(entry)=>{unsafe{res_ptr.add(i).write(entry)};}}}Ok(unsafe{res.assume_init()})";
    let at = f.block.stmts.iter().position(|s| let_of(s).is_some_and(|(n, x)| n == "entries_ptr" && x == "self.entries.as_mut_ptr()"))?;
    let rest: String = f.block.stmts.get(at + 2..)?.iter().map(squeeze).collect();
    if let_of(&f.block.stmts[at + 1])?.1 != "self.entries.len()" || rest != TAIL {
        return None;
    }
    let whole = f.block.span().byte_range();
    let from = f.block.stmts[at].span().byte_range().start;
    let head = &text[whole.start..from];
    Some(format!(
        "{head}for &key in keys.iter() {{
            match self.entries.get(key) {{
                None => return Err(GetDisjointMutError::IndexOutOfBounds),
                Some(Entry::Vacant(_)) => return Err(GetDisjointMutError::IndexVacant),
                Some(Entry::Occupied(_)) => {{}}
            }}
        }}
        let mut order: [usize; N] = core::array::from_fn(|i| i);
        order.sort_unstable_by_key(|&i| keys[i]);
        let mut found: [Option<&mut T>; N] = core::array::from_fn(|_| None);
        let mut rest: &mut [Entry<T>] = &mut self.entries[..];
        let mut start = 0;
        for i in order {{
            let (_, tail) = rest.split_at_mut(keys[i] - start);
            match tail.split_first_mut() {{
                Some((Entry::Occupied(value), after)) => {{
                    found[i] = Some(value);
                    rest = after;
                }}
                _ => unreachable!(),
            }}
            start = keys[i] + 1;
        }}
        Ok(found.map(|value| match value {{
            Some(value) => value,
            None => unreachable!(),
        }}))
    }}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_places_split_the_slice() {
        let src = "impl S { unsafe fn two(&mut self, a: usize, b: usize) -> (&mut T, &mut T) { check(a); let p = self.v.as_mut_ptr(); let x = p.add(a); let y = p.add(b); (&mut *x, &mut *y) } }";
        let t = apply(src, split_edits(src));
        syn::parse_file(&t).unwrap();
        assert!(t.contains("let (x, y) = if a < b {\nlet (low, high) = self.v.split_at_mut(b);\n(&mut low[a], &mut high[0])") && t.contains("; (&mut *x, &mut *y) }"), "{t}");
        // Başka göstericiden sayılan yere dokunulmaz.
        assert!(split_edits(&src.replace("p.add(b)", "q.add(b)")).is_empty());
    }
}
