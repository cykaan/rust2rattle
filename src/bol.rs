//! Uzun işlevleri böler: kanıt aracının tek işlev için adım ve bellek sınırı var (`exceeds antt's step or memory limit`);
//! fl0wers'ın 28 bin parçalık (token) `build_map`'i onu aşıyor, 20 bin parçalık `features::build` aşmıyor. Kapanışın gövdesi
//! ayrı kanıtlanır ve yakaladığı değişkenlerin tipi yazılmaz; işlevin parçaları yerinde çağrılan kapanış olur:
//!
//! - büyük deyim: `for .. {}` → `(|| for .. {})();`
//! - dışarı çıkan deyim (`return`, `?`, `break`, `continue`): kapanış `ControlFlow` döndürür, çıkış çağrıldığı yerde yapılır
//! - küçük deyimler dizisi: `let (a, mut b) = (|| { let a = ..; let mut b = ..; (a, b) })();`
//!
//! Sıra ve değerler aynıdır. Derlenmeyen parça (ödünç, taşıma, sonradan verilen ilk değer) bölünmeden kalır, başka yerden
//! denenir. Sınırın altındaki işleve dokunulmaz.

use crate::dilim::Texts;
use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens;
use std::ops::Range;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

type Edit = (usize, usize, String);

/// Bir gövdede kalabilecek en çok parça.
const LIMIT: usize = 12_000;
/// Bundan küçük deyim tek başına ayrılmaz.
const SMALL: usize = 150;
/// Ayrılan deyimin yerinde kalan çağrının payı.
const CALL: usize = 40;

pub(crate) fn run(root: &std::path::Path) -> Vec<String> {
    // Sınırı boy kadar karmaşıklık da belirler: kısa olduğu hâlde takılan işlev için eşik düşürülür.
    let limit = std::env::var("R2R_BOL").ok().and_then(|n| n.parse().ok()).unwrap_or(LIMIT).max(500);
    crate::soyut::each_target(root, |before, _, attempt| split_crate(before, attempt, limit))
}

fn split_crate(before: &Texts, attempt: &dyn Fn(&Texts) -> bool, limit: usize) -> Option<Result<String, &'static str>> {
    if before.iter().all(|(_, t)| long_functions(t, limit).is_empty()) {
        return None;
    }
    let mut texts = before.clone();
    let mut done = 0;
    // Her turda gruplar küçülür ve başka yerden başlar: bir turda derlenmeyen dizi sonrakinde başka sınırla denenir.
    for round in 0..5 {
        let pieces: Vec<(usize, Vec<Edit>)> = texts.iter().enumerate().flat_map(|(i, (_, t))| find(t, limit, round).into_iter().map(move |p| (i, p))).collect();
        if pieces.is_empty() {
            continue;
        }
        let with = |keep: &[usize]| -> Texts {
            let mut out = texts.clone();
            for (i, (_, t)) in out.iter_mut().enumerate() {
                *t = insert(t, keep.iter().filter(|k| pieces[**k].0 == i).flat_map(|k| pieces[*k].1.clone()).collect());
            }
            out
        };
        let mut good = vec![];
        grow(&mut good, &(0..pieces.len()).collect::<Vec<_>>(), &|k| attempt(&with(k)));
        done += good.len();
        texts = with(&good);
    }
    crate::dilim::write_all(&texts);
    let left: Vec<String> = texts.iter().flat_map(|(_, t)| long_functions(t, limit)).collect();
    if done == 0 {
        return Some(Err("uzun işlev bölünemedi (kanıt sınırını aşabilir)"));
    }
    let left = if left.is_empty() { String::new() } else { format!("; hâlâ uzun, kanıt sınırını aşabilir: {}", left.join(", ")) };
    Some(Ok(format!("uzun işlevlerden {done} parça ayrıldı, her biri ayrı kanıtlanır{left}")))
}

/// Birlikte derlenenleri ikiye bölerek toplar.
fn grow(good: &mut Vec<usize>, more: &[usize], ok: &dyn Fn(&[usize]) -> bool) {
    if more.is_empty() {
        return;
    }
    let all: Vec<usize> = good.iter().chain(more).copied().collect();
    if ok(&all) {
        *good = all;
    } else if more.len() > 1 {
        let (a, b) = more.split_at(more.len() / 2);
        grow(good, a, ok);
        grow(good, b, ok);
    }
}

/// İç içe düzenlemeler yalnız ekleme ve küçük değişikliktir; aynı yerdekiler verildiği sırada kalır (dıştaki önce açılır).
fn insert(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|e| e.0);
    let (mut out, mut at) = (String::new(), 0);
    for (a, z, new) in edits {
        out.push_str(&text[at..a]);
        out.push_str(&new);
        at = z;
    }
    out + &text[at..]
}

fn count(t: TokenStream) -> usize {
    t.into_iter().map(|t| if let TokenTree::Group(g) = t { 2 + count(g.stream()) } else { 1 }).sum()
}

fn size(t: &impl ToTokens) -> usize {
    count(t.to_token_stream())
}

/// Gövdenin kendi boyu: içindeki kapanışlar ve işlevler ayrı kanıtlanır.
fn own(t: &impl ToTokens, visit: impl FnOnce(&mut Inner)) -> usize {
    let mut i = Inner::default();
    visit(&mut i);
    size(t).saturating_sub(i.0)
}

#[derive(Default)]
struct Inner(usize);
impl<'a> Visit<'a> for Inner {
    fn visit_expr_closure(&mut self, c: &'a syn::ExprClosure) {
        self.0 += size(c);
    }
    fn visit_item(&mut self, i: &'a syn::Item) {
        self.0 += size(i);
    }
}

fn own_block(b: &syn::Block) -> usize {
    own(b, |i| i.visit_block(b))
}

fn own_expr(e: &syn::Expr) -> usize {
    own(e, |i| i.visit_expr(e))
}

/// Gövdeler: işlevler, yöntemler ve onların içindeki kapanışlar. Test kodu kanıtlanmaz.
struct Bodies<'a> {
    name: String,
    ret: Return,
    out: Vec<(String, &'a syn::Block, Return)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Return {
    Result,
    Option,
    Other,
}

fn returns(o: &syn::ReturnType) -> Return {
    if let syn::ReturnType::Type(_, t) = o
        && let syn::Type::Path(p) = &**t
        && let Some(s) = p.path.segments.last()
    {
        let s = s.ident.to_string();
        if s.ends_with("Result") {
            return Return::Result;
        }
        if s == "Option" {
            return Return::Option;
        }
    }
    Return::Other
}

fn for_tests(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") || a.path().is_ident("cfg") && a.to_token_stream().to_string().contains("test"))
}

impl<'a> Bodies<'a> {
    fn function(&mut self, attrs: &[syn::Attribute], sig: &'a syn::Signature, b: &'a syn::Block) {
        if for_tests(attrs) || sig.constness.is_some() || sig.asyncness.is_some() {
            return;
        }
        let before = (std::mem::replace(&mut self.name, sig.ident.to_string()), std::mem::replace(&mut self.ret, returns(&sig.output)));
        self.out.push((self.name.clone(), b, self.ret));
        visit::visit_block(self, b);
        (self.name, self.ret) = before;
    }
}

impl<'a> Visit<'a> for Bodies<'a> {
    fn visit_item_mod(&mut self, m: &'a syn::ItemMod) {
        if !for_tests(&m.attrs) {
            visit::visit_item_mod(self, m);
        }
    }
    fn visit_item_fn(&mut self, f: &'a syn::ItemFn) {
        self.function(&f.attrs, &f.sig, &f.block);
    }
    fn visit_impl_item_fn(&mut self, f: &'a syn::ImplItemFn) {
        self.function(&f.attrs, &f.sig, &f.block);
    }
    fn visit_expr_closure(&mut self, c: &'a syn::ExprClosure) {
        let before = std::mem::replace(&mut self.ret, returns(&c.output));
        if let syn::Expr::Block(b) = &*c.body {
            self.out.push((self.name.clone(), &b.block, self.ret));
        } else {
            // `|| for .. {}`, `|| match .. {}`: bu aracın ayırdığı deyim hâlâ uzunsa içine bakılır.
            let mut i = Blocks(vec![]);
            i.visit_expr(&c.body);
            let ret = self.ret;
            let name = &self.name;
            self.out.extend(i.0.into_iter().map(|b| (name.clone(), b, ret)));
        }
        visit::visit_expr_closure(self, c);
        self.ret = before;
    }
    fn visit_expr_async(&mut self, _: &'a syn::ExprAsync) {}
}

/// Bir ifadenin en dıştaki blokları.
struct Blocks<'a>(Vec<&'a syn::Block>);
impl<'a> Visit<'a> for Blocks<'a> {
    fn visit_block(&mut self, b: &'a syn::Block) {
        self.0.push(b);
    }
    fn visit_expr_closure(&mut self, _: &'a syn::ExprClosure) {}
    fn visit_item(&mut self, _: &'a syn::Item) {}
}

fn bodies(ast: &syn::File) -> Vec<(String, &syn::Block, Return)> {
    let mut b = Bodies { name: String::new(), ret: Return::Other, out: vec![] };
    b.visit_file(ast);
    b.out
}

fn long_functions(text: &str, limit: usize) -> Vec<String> {
    // Parça en az bir bayttır; kısa dosyayı ayrıştırmaya gerek yok.
    if text.len() < limit {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut out: Vec<String> = bodies(&ast).into_iter().filter(|(_, b, _)| own_block(b) > limit).map(|(n, ..)| n).collect();
    out.dedup();
    out
}

fn find(text: &str, limit: usize, round: usize) -> Vec<Vec<Edit>> {
    if text.len() < limit {
        return vec![];
    }
    let Ok(ast) = syn::parse_file(text) else { return vec![] };
    let mut c = Cutter { text, limit, round, out: vec![] };
    for (_, b, ret) in bodies(&ast) {
        let n = own_block(b);
        if n > limit {
            c.block(b, n, ret);
        }
    }
    c.out
}

struct Cutter<'t> {
    text: &'t str,
    limit: usize,
    round: usize,
    out: Vec<Vec<Edit>>,
}

impl Cutter<'_> {
    /// `n`: gövdenin boyu. Önce büyük deyimler ayrılır; yetmezse kalan küçükler gruplanır.
    fn block(&mut self, b: &syn::Block, mut n: usize, ret: Return) {
        let small = SMALL.min(self.limit / 8);
        let mut big: Vec<(usize, usize)> = b.stmts.iter().enumerate().filter_map(|(i, s)| whole(s).map(|e| (own_expr(e), i))).filter(|(k, _)| *k > small).collect();
        big.sort_by_key(|(k, i)| (std::cmp::Reverse(*k), *i));
        let mut cut = vec![false; b.stmts.len()];
        for (k, i) in big {
            if n <= self.limit {
                break;
            }
            let e = whole(&b.stmts[i]).unwrap();
            let last = i + 1 == b.stmts.len();
            let semi = matches!(&b.stmts[i], syn::Stmt::Expr(_, None)) && !last;
            let mut deeper = true;
            if let Some(edits) = carve(e.span().byte_range(), &|v| v.visit_expr(e), ret, None, semi) {
                // Çıkışı olan parçanın içi bir sonraki turda bölünür: aynı `return` iki kez çevrilmez.
                deeper = edits.len() == 2;
                self.out.push(edits);
                cut[i] = true;
                n = n - k + CALL;
            }
            if deeper && k > self.limit {
                self.nested(e, k, ret);
            }
        }
        if n > self.limit {
            self.runs(b, &cut, ret);
        }
    }

    /// Ayrılan ya da ayrılamayan büyük deyimin içindeki bloklar.
    fn nested(&mut self, e: &syn::Expr, n: usize, ret: Return) {
        let mut inner = Blocks(vec![]);
        inner.visit_expr(e);
        for b in inner.0 {
            let k = own_block(b);
            // Blok sınırın altındaysa bile kardeşleriyle birlikte aşıyordur.
            if k > self.limit || n > self.limit && k > self.limit / 2 {
                self.block(b, n, ret);
            }
        }
    }

    /// Ardışık küçük deyimler, sonradan kullanılan adları döndüren tek kapanışa girer.
    fn runs(&mut self, b: &syn::Block, cut: &[bool], ret: Return) {
        let most = (self.limit / 3) >> self.round;
        let (mut from, mut n) = (0, 0);
        // Tek turlarda ilk grup yarım: sınırlar öncekilerle çakışmaz.
        let mut room = if self.round % 2 == 1 { most / 2 } else { most };
        // Son deyim bloğun değeridir, dışarıda kalır.
        let end = b.stmts.len().saturating_sub(1);
        for i in 0..=end {
            let fits = i < end && !cut[i] && plain(&b.stmts[i]);
            let k = if i < end { size(&b.stmts[i]) } else { 0 };
            if fits && n + k <= room {
                n += k;
                continue;
            }
            if n > SMALL.min(self.limit / 8) {
                self.run(b, from..i, ret);
                room = most;
            }
            (from, n) = if fits && k <= most { (i, k) } else { (i + 1, 0) };
        }
    }

    fn run(&mut self, b: &syn::Block, r: Range<usize>, ret: Return) {
        let stmts = &b.stmts[r.clone()];
        let (a, z) = (stmts[0].span().byte_range().start, stmts[stmts.len() - 1].span().byte_range().end);
        let rest: std::collections::HashSet<&str> = self.text[z..b.span().byte_range().end].split(|c: char| !(c.is_alphanumeric() || c == '_')).collect();
        // Aynı ad iki kez bağlanırsa sonuncusu geçerli.
        let mut names: Vec<(String, bool)> = vec![];
        for s in stmts {
            let syn::Stmt::Local(l) = s else { continue };
            let mut p = Bound(vec![]);
            p.visit_pat(&l.pat);
            for (n, m) in p.0 {
                names.retain(|x| x.0 != n);
                if rest.contains(n.trim_start_matches("r#")) {
                    names.push((n, m));
                }
            }
        }
        let one = |f: &dyn Fn(&(String, bool)) -> String| match &names[..] {
            [x] => f(x),
            all => format!("({})", all.iter().map(f).collect::<Vec<_>>().join(", ")),
        };
        let out = one(&|x| if x.1 { format!("mut {}", x.0) } else { x.0.clone() });
        let value = one(&|x| x.0.clone());
        let see = |v: &mut Exits| stmts.iter().for_each(|s| v.visit_stmt(s));
        if let Some(e) = carve(a..z, &see, ret, Some((out, value)), true) {
            self.out.push(e);
        }
    }
}

/// Tek başına ayrılabilen deyimin ifadesi.
fn whole(s: &syn::Stmt) -> Option<&syn::Expr> {
    use syn::Expr::*;
    let e = match s {
        syn::Stmt::Expr(e, _) => e,
        syn::Stmt::Local(l) => match &l.init {
            Some(i) if i.diverge.is_none() => &*i.expr,
            _ => return None,
        },
        _ => return None,
    };
    let attrs = match e {
        ForLoop(x) => &x.attrs,
        While(x) => &x.attrs,
        Loop(x) => &x.attrs,
        If(x) => &x.attrs,
        // `match (|| ..)() {`: önceki turda ayrılmış parça.
        Match(x) if matches!(&*x.expr, Call(c) if matches!(&*c.func, Paren(p) if matches!(&*p.expr, Closure(_)))) => return None,
        Match(x) => &x.attrs,
        Block(x) => &x.attrs,
        _ => return None,
    };
    attrs.is_empty().then_some(e)
}

/// Gruba girebilen deyim: iç öğe (`const`, `use`, `fn`) ve makro tanımı bloğun tamamında görünür, ilk değeri olmayan `let`
/// sonradan doldurulur.
fn plain(s: &syn::Stmt) -> bool {
    match s {
        syn::Stmt::Local(l) => l.attrs.is_empty() && l.init.is_some(),
        syn::Stmt::Item(_) => false,
        syn::Stmt::Expr(..) => true,
        syn::Stmt::Macro(m) => m.attrs.is_empty() && !m.mac.path.is_ident("macro_rules"),
    }
}

/// Bir desenin bağladığı adlar ve `mut` olup olmadıkları.
struct Bound(Vec<(String, bool)>);
impl<'a> Visit<'a> for Bound {
    fn visit_pat_ident(&mut self, p: &'a syn::PatIdent) {
        let n = p.ident.to_string();
        // `None`, `SABIT`: ad bağlamaz.
        if !n.chars().next().is_some_and(char::is_uppercase) {
            self.0.push((n, p.mutability.is_some()));
        }
        visit::visit_pat_ident(self, p);
    }
    fn visit_expr(&mut self, _: &'a syn::Expr) {}
}

#[derive(Clone, PartialEq)]
enum Exit {
    Return,
    Break(String),
    Continue(String),
}

/// Parçanın dışına çıkan yerler.
#[derive(Default)]
struct Exits {
    /// `return [e]`, `break ['a]`, `continue ['a]`: bütünü ve varsa değeri.
    jumps: Vec<(Range<usize>, Exit, Option<Range<usize>>)>,
    /// `e?`: ifadenin başı, `?`'nin yeri.
    tries: Vec<(usize, Range<usize>)>,
    loops: usize,
    labels: Vec<String>,
    /// Ayrılamaz: `await`, değerli dış `break`, makro içinde çıkış.
    bad: bool,
}

impl Exits {
    fn jump(&mut self, at: Range<usize>, l: Option<&syn::Lifetime>, exit: fn(String) -> Exit, value: bool) {
        let label = l.map(|l| l.to_string()).unwrap_or_default();
        if if label.is_empty() { self.loops > 0 } else { self.labels.contains(&label) } {
            return;
        }
        self.bad |= value;
        self.jumps.push((at, exit(label), None));
    }
    fn inside(&mut self, l: Option<&syn::Label>, f: impl FnOnce(&mut Self)) {
        self.loops += 1;
        self.labels.extend(l.map(|l| l.name.to_string()));
        f(self);
        if l.is_some() {
            self.labels.pop();
        }
        self.loops -= 1;
    }
}

impl<'a> Visit<'a> for Exits {
    fn visit_expr_return(&mut self, r: &'a syn::ExprReturn) {
        self.jumps.push((r.span().byte_range(), Exit::Return, r.expr.as_ref().map(|e| e.span().byte_range())));
        visit::visit_expr_return(self, r);
    }
    fn visit_expr_try(&mut self, t: &'a syn::ExprTry) {
        self.tries.push((t.expr.span().byte_range().start, t.question_token.span().byte_range()));
        visit::visit_expr_try(self, t);
    }
    fn visit_expr_break(&mut self, b: &'a syn::ExprBreak) {
        self.jump(b.span().byte_range(), b.label.as_ref(), Exit::Break, b.expr.is_some());
        visit::visit_expr_break(self, b);
    }
    fn visit_expr_continue(&mut self, c: &'a syn::ExprContinue) {
        self.jump(c.span().byte_range(), c.label.as_ref(), Exit::Continue, false);
    }
    fn visit_expr_for_loop(&mut self, l: &'a syn::ExprForLoop) {
        self.visit_expr(&l.expr);
        self.inside(l.label.as_ref(), |s| s.visit_block(&l.body));
    }
    fn visit_expr_while(&mut self, l: &'a syn::ExprWhile) {
        self.inside(l.label.as_ref(), |s| {
            s.visit_expr(&l.cond);
            s.visit_block(&l.body);
        });
    }
    fn visit_expr_loop(&mut self, l: &'a syn::ExprLoop) {
        self.inside(l.label.as_ref(), |s| s.visit_block(&l.body));
    }
    fn visit_expr_block(&mut self, b: &'a syn::ExprBlock) {
        self.labels.extend(b.label.as_ref().map(|l| l.name.to_string()));
        self.visit_block(&b.block);
        if b.label.is_some() {
            self.labels.pop();
        }
    }
    fn visit_expr_await(&mut self, _: &'a syn::ExprAwait) {
        self.bad = true;
    }
    fn visit_expr_closure(&mut self, _: &'a syn::ExprClosure) {}
    fn visit_expr_async(&mut self, _: &'a syn::ExprAsync) {}
    fn visit_item(&mut self, _: &'a syn::Item) {}
    fn visit_macro(&mut self, m: &'a syn::Macro) {
        fn leaves(t: TokenStream) -> bool {
            t.into_iter().any(|t| match t {
                TokenTree::Group(g) => leaves(g.stream()),
                TokenTree::Punct(p) => p.as_char() == '?',
                TokenTree::Ident(i) => ["return", "break", "continue", "await"].iter().any(|w| i == w),
                TokenTree::Literal(_) => false,
            })
        }
        self.bad |= leaves(m.tokens.clone());
    }
}

const FLOW: &str = "::core::ops::ControlFlow";

/// `r`'yi yerinde çağrılan kapanış yapar. `names`: gruptan çıkan adların deseni ve değeri; `semi`: sona `;`.
fn carve(r: Range<usize>, see: &dyn Fn(&mut Exits), ret: Return, names: Option<(String, String)>, semi: bool) -> Option<Vec<Edit>> {
    let mut x = Exits::default();
    see(&mut x);
    if x.bad || !x.tries.is_empty() && ret == Return::Other {
        return None;
    }
    let mut kinds: Vec<Exit> = vec![];
    if !x.tries.is_empty() {
        kinds.push(Exit::Return);
    }
    for (_, k, _) in &x.jumps {
        if !kinds.contains(k) {
            kinds.push(k.clone());
        }
    }
    // Dönüş ilk sırada: değeri yalnız o taşır.
    kinds.sort_by_key(|k| *k != Exit::Return);
    let returning = kinds.first() == Some(&Exit::Return);
    // Tek tür çıkışta değerin kendisi (ya da `()`), birkaç türde (sıra, dönüş değeri).
    let payload = |k: &Exit| -> (String, String) {
        let i = kinds.iter().position(|o| o == k).unwrap();
        match (kinds.len(), returning, *k == Exit::Return) {
            (1, _, true) => (String::new(), String::new()),
            (1, _, false) => ("()".into(), String::new()),
            (_, true, true) => ("(0u8, Some(".into(), "))".into()),
            (_, true, false) => (format!("({i}u8, None)"), String::new()),
            (_, false, _) => (format!("{i}u8"), String::new()),
        }
    };
    let (open, close) = names.as_ref().map_or((String::new(), String::new()), |(out, value)| {
        let bind = if value == "()" { String::new() } else { format!("let {out} = ") };
        (bind, if value == "()" { String::new() } else { format!(" {value}") })
    });
    let end = if semi { ";" } else { "" };
    let block = names.is_some();
    let mut out = vec![];
    if kinds.is_empty() {
        out.push((r.start, r.start, if block { format!("{open}(|| {{ ") } else { "(|| ".into() }));
        out.push((r.end, r.end, if block { format!("{close} }})(){end}") } else { format!(")(){end}") }));
        return Some(out);
    }
    out.push((r.start, r.start, if block { format!("{open}match (|| {{ ") } else { format!("match (|| {FLOW}::Continue(") }));
    // Açılış başta kalsın diye içeridekilerden önce, kapanış sonda kalsın diye onlardan sonra eklenir.
    for (at, k, value) in &x.jumps {
        let (a, z) = payload(k);
        match value {
            Some(v) => {
                out.push((at.start, v.start, format!("return {FLOW}::Break({a}")));
                out.push((v.end, at.end, format!("{z})")));
            }
            None if *k == Exit::Return => out.push((at.start, at.end, format!("return {FLOW}::Break({a}(){z})"))),
            None => out.push((at.start, at.end, format!("return {FLOW}::Break({a})"))),
        }
    }
    let (a, z) = if x.tries.is_empty() { Default::default() } else { payload(&Exit::Return) };
    for (start, q) in &x.tries {
        out.push((*start, *start, "(match ".into()));
        out.push((
            q.start,
            q.end,
            match ret {
                Return::Option => format!(" {{ Some(__v) => __v, None => return {FLOW}::Break({a}None{z}) }})"),
                _ => format!(" {{ Ok(__v) => __v, Err(__e) => return {FLOW}::Break({a}Err(::core::convert::From::from(__e)){z}) }})"),
            },
        ));
    }
    let leave = |k: &Exit| match k {
        Exit::Return => "return __r".to_string(),
        Exit::Break(l) => format!("break {l}").trim_end().to_string(),
        Exit::Continue(l) => format!("continue {l}").trim_end().to_string(),
    };
    let last = kinds.len() - 1;
    let arms: String = kinds
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let p = match (last, *k == Exit::Return, i == last) {
                (0, true, _) => "__r".to_string(),
                (0, false, _) => "()".to_string(),
                (_, true, _) => "(_, Some(__r))".to_string(),
                (_, _, true) => "_".to_string(),
                (_, _, false) if returning => format!("({i}u8, _)"),
                _ => format!("{i}u8"),
            };
            format!(" {FLOW}::Break({p}) => {},", leave(k))
        })
        .collect();
    let body = if block { format!(" {FLOW}::Continue({})", if close.is_empty() { "()" } else { close.trim() }) } else { ")".into() };
    out.push((r.end, r.end, format!("{body}{})() {{ {FLOW}::Continue(__v) => __v,{arms} }}{end}", if block { " }" } else { "" })));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Derleme denetimi yerine hepsi kabul: metnin kendisi.
    fn rounds(text: &str, limit: usize) -> String {
        let mut t = text.to_string();
        for round in 0..5 {
            let e: Vec<Edit> = find(&t, limit, round).into_iter().flatten().collect();
            t = insert(&t, e);
            syn::parse_file(&t).unwrap_or_else(|e| panic!("{e}\n{t}"));
        }
        t
    }

    #[test]
    fn short_functions_stay() {
        let t = "fn f(v: &[u8]) -> u32 { let mut n = 0; for x in v { n += *x as u32; } n }";
        assert_eq!(rounds(t, 60), t);
    }

    #[test]
    fn loops_and_exits() {
        let long = "n += 1; ".repeat(18);
        let filled = |t: &str| t.replace("LONG", long.trim_end());
        let t = "fn f(v: &[u8]) -> u32 { let mut n = 0; for x in v { LONG } n }";
        assert_eq!(rounds(&filled(t), 100), filled("fn f(v: &[u8]) -> u32 { let mut n = 0; (|| for x in v { LONG })(); n }"));
        let t = "fn f(v: &[u8]) -> Result<u32, E> { for x in v { LONG if *x == 0 { return Ok(1); } g(*x)?; } Ok(2) }";
        assert_eq!(
            insert(&filled(t), find(&filled(t), 118, 0).into_iter().flatten().collect()),
            filled(
                "fn f(v: &[u8]) -> Result<u32, E> { match (|| ::core::ops::ControlFlow::Continue(for x in v { LONG if *x == 0 { \
             return ::core::ops::ControlFlow::Break(Ok(1)); } (match g(*x) { Ok(__v) => __v, Err(__e) => return \
             ::core::ops::ControlFlow::Break(Err(::core::convert::From::from(__e))) }); }))() { ::core::ops::ControlFlow::Continue(__v) \
             => __v, ::core::ops::ControlFlow::Break(__r) => return __r, }; Ok(2) }"
            )
        );
        // `?` hangi tipten çıktığı bilinmeyen yerde kalır; makro içindeki çıkış da.
        for t in [
            "fn f(v: &[u8]) -> Sonuc { for x in v { if *x == 0 { return Ok(1); } g(*x)?; } Ok(2) }",
            "fn f(v: &[u8]) -> Result<u32, E> { for x in v { if *x == 0 { m!(return Ok(1)); } } Ok(2) }",
        ] {
            assert!(!find(t, 30, 0).iter().flatten().any(|e| e.2.contains("for")), "{t}");
        }
    }

    /// Büyük bloğu olmayan 4.000 satır: gruplar sınırın altına indirir.
    #[test]
    fn many_small_statements() {
        let lines: String = (0..4000).map(|i| format!("let mut a{i} = g(a{}, {i}); a{i} += h(&a{i});\n", if i == 0 { "x".into() } else { format!("{}", i - 1) })).collect();
        let t = format!("fn f(ax: u32) -> u32 {{\n{lines}a3999 }}");
        assert_eq!(long_functions(&t, LIMIT), ["f"]);
        let new = rounds(&t, LIMIT);
        assert!(long_functions(&new, LIMIT).is_empty());
        assert!(new.contains("let mut a"), "{}", &new[..400]);
    }

    /// Bölünmüş program aynı çıktıyı verir: her çıkış türü, gölgelenen adlar, ödünç, taşıma, iç içe döngü.
    #[test]
    fn same_output() {
        let program = r##"
use std::collections::BTreeMap;
fn parse(s: &str) -> Result<i64, Box<dyn std::error::Error>> { Ok(s.parse::<i64>()?) }
fn all(input: &[&str], stop: i64) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let mut out = Vec::new();
    let mut seen: BTreeMap<i64, usize> = BTreeMap::new();
    let base = 3;
    let base = base * 2 + input.len() as i64;
    let (mut lo, hi) = (i64::MAX, base + 1);
    let label = format!("{base}/{hi}");
    let names: Vec<String> = input.iter().map(|s| s.to_uppercase()).collect();
    let owned = names.join("-");
    'dis: for (i, s) in input.iter().enumerate() {
        let Some(first) = s.chars().next() else { continue };
        if first == '#' { continue 'dis; }
        if first == '!' { break; }
        let n = parse(s)?;
        lo = lo.min(n);
        for k in 0..n {
            if k == 4 { continue; }
            if k > 6 { break; }
            if n == 13 { continue 'dis; }
            if n == 14 { break 'dis; }
            if k * n == stop { return Ok(vec![format!("dur {i} {k}"), owned]); }
            *seen.entry(k).or_default() += 1;
        }
        out.push(format!("{i}:{n}:{lo}"));
    }
    let total: usize = seen.values().sum();
    let kind = match total { 0 => "bos", 1..=5 => "az", _ => { if stop == 99 { return Err("doksan dokuz".into()); } "cok" } };
    let mut tail = String::new();
    while tail.len() < 6 { tail.push_str(kind); if tail.len() == 4 { break; } }
    out.push(tail); out.push(label); out.push(owned);
    Ok(out)
}
fn pick(v: &[Option<u8>]) -> Option<u8> {
    let mut best = 0;
    for x in v { let y = (*x)?; if y == 7 { return Some(70); } best = best.max(y); }
    let extra = v.first().copied()??;
    Some(best + extra)
}
fn main() {
    for stop in [-1, 0, 10, 99] {
        for i in [&["5", "", "#a", "8"][..], &["3", "x"], &[], &["1", "!", "2"], &["13", "2", "14", "3"], &["9", "9"]] {
            println!("{:?}", all(i, stop).map_err(|e| e.to_string()));
        }
    }
    println!("{:?} {:?} {:?} {:?}", pick(&[Some(1), Some(4)]), pick(&[Some(1), None]), pick(&[Some(7)]), pick(&[]));
}
"##;
        let dir = std::env::temp_dir().join(format!("r2r_bol_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let build = |t: &str| {
            std::fs::write(dir.join("m.rs"), t).unwrap();
            let o = std::process::Command::new("rustc").args(["--edition=2024", "-Awarnings", "-o"]).args([dir.join("m"), dir.join("m.rs")]).output().unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
        };
        let run = || String::from_utf8(std::process::Command::new(dir.join("m")).output().unwrap().stdout).unwrap();
        assert!(build(program).0);
        let expected = run();
        for limit in [200, 120, 70, 40] {
            let before: Texts = vec![(dir.join("m.rs"), program.to_string())];
            let said = split_crate(&before, &|t| build(&t[0].1).0, limit).unwrap().unwrap();
            let new = std::fs::read_to_string(dir.join("m.rs")).unwrap();
            assert!(new.contains("ControlFlow"), "{limit}: {said}");
            let (ok, e) = build(&new);
            assert!(ok, "{e}");
            assert_eq!(run(), expected, "{limit}\n{new}");
            println!("{limit}: {said}");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
