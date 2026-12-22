//! İnceltme (`rust2rattle incelt`): `rust2rattle kabukla`nın kabuğa taşıdığı fonksiyonların içindeki saf hesabı
//! geri alır. Kabuk fonksiyonunda dışa dokunmayan art arda satırları bulur, rust-analyzer'ın
//! "Extract into function" düzeltmesiyle yeni fonksiyona çıkarır (tipleri o yazar); yeni fonksiyon
//! gerçekten safsa asıl dosyaya taşır, değilse geri alır.

use super::kabukla::{Text, after_attrs, fn_reasons, idents, leading_attrs};
use super::*;
use proc_macro2::TokenTree;
use quote::ToTokens;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Kısa parçaya fonksiyon açmaya değmez: en az bu kadar satır, ifade ise bu kadar karakter.
const MIN_LINES: usize = 3;
const MIN_EXPR_CHARS: usize = 60;
pub(crate) const FOOTER: &str = "\n// Dış kütüphanelere dokunan kısım";

/// rust-analyzer ile LSP konuşması.
pub(crate) struct Ra {
    _child: Child,
    inp: ChildStdin,
    out: BufReader<ChildStdout>,
    id: i64,
    docs: HashMap<PathBuf, i64>,
    /// Yapılmış çıkarmalar: bir parça elenince tur baştan başlar, aynı metinde aynı yer yeniden sorulmaz (uzun
    /// fonksiyonda tek çıkarma ~12 sn: fl0wers'ın `build_map`'i).
    made: HashMap<(PathBuf, String, usize, usize), Option<String>>,
}

impl Ra {
    pub(crate) fn start(root: &Path, target: Option<&str>) -> Ra {
        let bin = std::env::var("RUST2RATTLE_RA").unwrap_or_else(|_| "rust-analyzer".into());
        let mut child = Command::new(&bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("{bin} çalıştırılamadı ({e}); `rustup component add rust-analyzer` ya da RUST2RATTLE_RA"));
        let (inp, out) = (
            child.stdin.take().unwrap(),
            BufReader::new(child.stdout.take().unwrap()),
        );
        let mut ra = Ra {
            _child: child,
            inp,
            out,
            id: 0,
            docs: HashMap::new(),
            made: HashMap::new(),
        };
        let root = fs::canonicalize(root).unwrap();
        ra.request(
            "initialize",
            json!({
                "processId": null,
                "rootUri": uri(&root),
                "capabilities": {
                    "experimental": {"serverStatusNotification": true, "hoverRange": true},
                    "textDocument": {"codeAction": {
                        "codeActionLiteralSupport": {"codeActionKind": {"valueSet": ["refactor.extract"]}},
                        "resolveSupport": {"properties": ["edit"]}, "dataSupport": true}},
                    "workspace": {"workspaceEdit": {"documentChanges": true}}
                },
                "initializationOptions": {
                    "cargo": {"target": target, "features": "all", "buildScripts": {"enable": false}},
                    "procMacro": {"enable": true}, "checkOnSave": false, "cachePriming": {"enable": false}
                }
            }),
        );
        ra.notify("initialized", json!({}));
        // Yükleme bitene kadar bekle: "quiescent" yükleme başlamadan da gelebiliyor, o yüzden
        // önce sağlıklı bir yüklemenin ardından gelen sessizliği bekliyoruz.
        let mut loaded = false;
        loop {
            let m = ra.recv();
            if m["method"] == "experimental/serverStatus" {
                if std::env::var("RUST2RATTLE_DEBUG").is_ok() {
                    eprintln!("  RA: {}", m["params"]);
                }
                if m["params"]["quiescent"] == true && loaded {
                    break;
                }
                loaded |= m["params"]["quiescent"] == false;
            }
            ra.answer(&m);
        }
        ra
    }

    fn send(&mut self, v: Value) {
        let b = v.to_string();
        write!(self.inp, "Content-Length: {}\r\n\r\n{b}", b.len()).unwrap();
        self.inp.flush().unwrap();
    }

    fn recv(&mut self) -> Value {
        let mut len = 0;
        loop {
            let mut line = String::new();
            if self.out.read_line(&mut line).unwrap() == 0 {
                panic!("rust-analyzer kapandı");
            }
            let line = line.trim();
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.strip_prefix("Content-Length: ") {
                len = n.parse().unwrap();
            }
        }
        let mut buf = vec![0; len];
        self.out.read_exact(&mut buf).unwrap();
        serde_json::from_slice(&buf).unwrap()
    }

    /// Sunucunun bize sorduğu sorulara (ayar, ilerleme) boş yanıt.
    fn answer(&mut self, m: &Value) {
        if m.get("method").is_some() && m.get("id").is_some() {
            self.send(json!({"jsonrpc": "2.0", "id": m["id"], "result": null}));
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let m = self.recv();
            if m["id"] == id && m.get("method").is_none() {
                return m["result"].clone();
            }
            self.answer(&m);
        }
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    /// Dosyanın güncel metnini bildirir (diske bakmaz).
    fn set(&mut self, path: &Path, text: &str) {
        let u = uri(path);
        match self.docs.get_mut(path) {
            Some(v) => {
                *v += 1;
                let v = *v;
                self.notify("textDocument/didChange", json!({"textDocument": {"uri": u, "version": v}, "contentChanges": [{"text": text}]}));
            }
            None => {
                self.docs.insert(path.to_path_buf(), 1);
                self.notify("textDocument/didOpen", json!({"textDocument": {"uri": u, "languageId": "rust", "version": 1, "text": text}}));
            }
        }
    }

    /// `at` baytındaki adın (değişken, alan) üzerinde hover'ın düz metni.
    pub(crate) fn hover_at(&mut self, path: &Path, text: &str, at: usize) -> Option<String> {
        self.set(path, text);
        let r = self.request(
            "textDocument/hover",
            json!({"textDocument": {"uri": uri(path)}, "position": lsp_pos(text, at)}),
        );
        if std::env::var("RUST2RATTLE_DEBUG").is_ok() {
            eprintln!("  hover@ {:?}: {}", &text[at..(at + 12).min(text.len())], r);
        }
        Some(r["contents"]["value"].as_str()?.to_string())
    }

    /// `start..end` baytlarındaki ifadenin tipi (rust-analyzer'ın aralık üzerindeki hover'ı).
    pub(crate) fn expr_type(
        &mut self,
        path: &Path,
        text: &str,
        start: usize,
        end: usize,
    ) -> Option<String> {
        self.set(path, text);
        let (a, b) = (lsp_pos(text, start), lsp_pos(text, end));
        let r = self.request(
            "textDocument/hover",
            json!({"textDocument": {"uri": uri(path)}, "position": {"start": a, "end": b}}),
        );
        if std::env::var("RUST2RATTLE_DEBUG").is_ok() {
            eprintln!("  hover {:?}: {}", &text[start..end], r);
        }
        // Makro içinde rust-analyzer sorulan aralığın değil, çevresindeki ifadenin (bütün makronun) tipini
        // verebilir; cevaptaki aralık sorulanla aynı değilse bu tip bizim ifademizin değildir.
        if r.get("range")
            .is_some_and(|g| g["start"] != a || g["end"] != b)
        {
            return None;
        }
        let md = r["contents"]["value"].as_str()?;
        // İstemci markdown istemediği için düz metin gelir; gelirse kod bloğunu al.
        let body = match md.split("```rust\n").nth(1) {
            Some(b) => b.split("\n```").next()?,
            None => md,
        };
        // Zorlamada iki satır gelir ("Type: *mut A" / "Coerced to: *const A"): ifadenin kendi tipi ilki.
        let body = body
            .lines()
            .find_map(|l| l.trim().strip_prefix("Type:"))
            .unwrap_or(body);
        Some(body.trim().to_string())
    }

    /// `at` baytındaki adın tanımı: dosya ve o dosyadaki bayt konumu (rust-analyzer'ın goto-definition'ı).
    pub(crate) fn definition(
        &mut self,
        path: &Path,
        text: &str,
        at: usize,
    ) -> Option<(PathBuf, usize)> {
        self.set(path, text);
        let r = self.request(
            "textDocument/definition",
            json!({"textDocument": {"uri": uri(path)}, "position": lsp_pos(text, at)}),
        );
        // Cevap tek Location, Location dizisi ya da LocationLink dizisi olabilir.
        let l = if r.is_array() { r.get(0)?.clone() } else { r };
        let u = l.get("targetUri").or_else(|| l.get("uri"))?.as_str()?;
        let range = l.get("targetSelectionRange").or_else(|| l.get("range"))?;
        let file = PathBuf::from(u.strip_prefix("file://")?);
        let t = fs::read_to_string(&file).ok()?;
        Some((file, from_lsp(&t, &range["start"])?))
    }

    /// `start..end` baytlarını fonksiyona çıkarır; dosyanın yeni metnini döndürür.
    fn extract(&mut self, path: &Path, text: &str, start: usize, end: usize) -> Option<String> {
        self.set(path, text);
        let (a, b) = (lsp_pos(text, start), lsp_pos(text, end));
        let acts = self.request(
            "textDocument/codeAction",
            json!({"textDocument": {"uri": uri(path)}, "range": {"start": a, "end": b},
                   "context": {"diagnostics": [], "only": ["refactor.extract"]}}),
        );
        let act = acts
            .as_array()?
            .iter()
            .find(|a| {
                a["title"]
                    .as_str()
                    .is_some_and(|t| t.starts_with("Extract into function"))
            })?
            .clone();
        let edit = match act.get("edit") {
            Some(e) => e.clone(),
            None => self.request("codeAction/resolve", act)["edit"].clone(),
        };
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        for dc in edit["documentChanges"].as_array()? {
            if dc["textDocument"]["uri"] != uri(path) {
                return None; // başka dosyaya dokunuyorsa vazgeç
            }
            for e in dc["edits"].as_array()? {
                let s = from_lsp(text, &e["range"]["start"])?;
                let t = from_lsp(text, &e["range"]["end"])?;
                edits.push((s, t, e["newText"].as_str()?.to_string()));
            }
        }
        edits.sort_by_key(|e| std::cmp::Reverse(e.0));
        let mut out = text.to_string();
        for (s, t, n) in edits {
            out.replace_range(s..t, &n);
        }
        Some(out)
    }
}

fn uri(p: &Path) -> String {
    format!("file://{}", p.display())
}

/// Bayt → LSP konumu (satır, UTF-16 sütun).
fn lsp_pos(text: &str, byte: usize) -> Value {
    let line = text[..byte].matches('\n').count();
    let ls = text[..byte].rfind('\n').map_or(0, |i| i + 1);
    json!({"line": line, "character": text[ls..byte].encode_utf16().count()})
}

fn from_lsp(text: &str, p: &Value) -> Option<usize> {
    let (line, col) = (
        p["line"].as_u64()? as usize,
        p["character"].as_u64()? as usize,
    );
    let ls = if line == 0 {
        0
    } else {
        text.match_indices('\n').nth(line - 1)?.0 + 1
    };
    let (mut units, mut at) = (0, ls);
    for ch in text[ls..].chars() {
        if units >= col || ch == '\n' {
            break;
        }
        units += ch.len_utf16();
        at += ch.len_utf8();
    }
    Some(at)
}

/// Kabuk fonksiyonundaki aday aralık: dışa dokunmayan art arda satırlar.
struct Cand {
    host: String,
    /// Ana fonksiyonun (ve impl'inin) `#[cfg]`leri: çıkan parça da onlarla korunur.
    cfg: String,
    start: usize,
    end: usize,
}

struct Finder<'a> {
    ctx: &'a CrateCtx<'a>,
    imports: &'a HashMap<String, Vec<String>>,
    globs: &'a [String],
    t: &'a Text<'a>,
    impl_ty: Option<String>,
    host: String,
    cfg: String,
    /// Dış tipte değer tutan yerel adlar (parametreler, dışa dokunan `let`ler).
    tainted: HashSet<String>,
    /// `self`'ten ödünç alınmış bir değerin kapsamındayız (`for c in &mut self.x`, `if let .. = self.y`):
    /// `self`'i kullanan parça çıkarılırsa ikinci bir ödünç alma olur, derlenmez.
    self_held: bool,
    out: Vec<Cand>,
}

/// Parçanın, kendisi dışında tanımlı bir yerel değişkene yazıp yazmadığı (`i += 1`, `x = ..`).
/// rust-analyzer onu `&mut` geçirir ve çoğu zaman yanlış kod yazar (`dizi[i]` ile `&mut usize`).
fn writes_outside(ts: &[proc_macro2::TokenStream]) -> bool {
    struct Muts(HashSet<String>, HashSet<String>);
    impl<'ast> Visit<'ast> for Muts {
        fn visit_local(&mut self, l: &'ast syn::Local) {
            idents(l.pat.to_token_stream(), &mut self.1);
            visit::visit_local(self, l);
        }
        fn visit_expr_assign(&mut self, a: &'ast syn::ExprAssign) {
            if let syn::Expr::Path(p) = &*a.left
                && let Some(i) = p.path.get_ident()
            {
                self.0.insert(i.to_string());
            }
            visit::visit_expr_assign(self, a);
        }
        fn visit_expr_binary(&mut self, b: &'ast syn::ExprBinary) {
            if assigns(&b.op)
                && let syn::Expr::Path(p) = &*b.left
                && let Some(i) = p.path.get_ident()
            {
                self.0.insert(i.to_string());
            }
            visit::visit_expr_binary(self, b);
        }
        fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
            for i in &c.inputs {
                idents(i.to_token_stream(), &mut self.1);
            }
            visit::visit_expr_closure(self, c);
        }
    }
    let mut m = Muts(HashSet::new(), HashSet::new());
    for t in ts {
        if let Ok(b) = syn::parse2::<syn::Block>(quote::quote!({ #t })) {
            m.visit_block(&b);
        }
    }
    m.0.difference(&m.1).next().is_some()
}

/// İfade `self`'i anıyor mu.
fn mentions_self(ts: proc_macro2::TokenStream) -> bool {
    let mut ids = HashSet::new();
    idents(ts, &mut ids);
    ids.contains("self")
}

/// `+=` gibi: sol taraf yer gösterir.
fn assigns(op: &syn::BinOp) -> bool {
    use syn::BinOp as B;
    matches!(
        op,
        B::AddAssign(_)
            | B::SubAssign(_)
            | B::MulAssign(_)
            | B::DivAssign(_)
            | B::RemAssign(_)
            | B::BitXorAssign(_)
            | B::BitAndAssign(_)
            | B::BitOrAssign(_)
            | B::ShlAssign(_)
            | B::ShrAssign(_)
    )
}

/// `#[cfg(...)]` gibi özniteliği olan satır.
fn has_attrs(s: &syn::Stmt) -> bool {
    matches!(s.to_token_stream().into_iter().next(), Some(TokenTree::Punct(p)) if p.as_char() == '#')
}

/// `#[cfg]` öznitelikleri, metin olarak.
fn cfgs(attrs: &[syn::Attribute]) -> String {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("cfg"))
        .map(|a| a.to_token_stream().to_string() + "\n")
        .collect()
}

/// Akışı dışarı taşıyan ifadeler: çıkarılınca anlamı değişir.
struct Flow(bool);
impl<'ast> Visit<'ast> for Flow {
    fn visit_expr_return(&mut self, _: &'ast syn::ExprReturn) {
        self.0 = true;
    }
    fn visit_expr_try(&mut self, _: &'ast syn::ExprTry) {
        self.0 = true;
    }
    fn visit_expr_break(&mut self, _: &'ast syn::ExprBreak) {
        self.0 = true;
    }
    fn visit_expr_continue(&mut self, _: &'ast syn::ExprContinue) {
        self.0 = true;
    }
    fn visit_expr_await(&mut self, _: &'ast syn::ExprAwait) {
        self.0 = true;
    }
    fn visit_expr_closure(&mut self, _: &'ast syn::ExprClosure) {} // kapanışın içindeki return dışarı çıkmaz
    fn visit_item(&mut self, _: &'ast syn::Item) {
        self.0 = true;
    }
}

impl Finder<'_> {
    fn pure(&self, s: &syn::Stmt) -> bool {
        if has_attrs(s) {
            return false;
        }
        let mut b = BodyVisitor::new(self.ctx, self.imports, self.globs, self.impl_ty.clone());
        b.visit_stmt(s);
        let mut f = Flow(false);
        f.visit_stmt(s);
        let mut ids = HashSet::new();
        idents(s.to_token_stream(), &mut ids);
        b.reasons.is_empty() && !b.os && !f.0 && ids.is_disjoint(&self.tainted)
    }

    fn taint(&mut self, s: &syn::Stmt) {
        let mut ids = HashSet::new();
        match s {
            syn::Stmt::Local(l) => idents(l.pat.to_token_stream(), &mut ids),
            // Gövdenin içinde tanımlı fonksiyon/tip/`use`: dışarı çıkan parça onları göremez.
            syn::Stmt::Item(syn::Item::Use(u)) => {
                let f = syn::File { shebang: None, attrs: Vec::new(), items: vec![syn::Item::Use(u.clone())] };
                ids.extend(super::imports(&f).0.into_keys());
            }
            syn::Stmt::Item(i) => {
                if let Some(TokenTree::Ident(id)) = i.to_token_stream().into_iter().find(|t| matches!(t, TokenTree::Ident(x) if !["pub", "fn", "struct", "enum", "const", "static", "type", "trait", "unsafe", "async"].contains(&x.to_string().as_str()))) {
                    ids.insert(id.to_string());
                }
            }
            _ => {}
        }
        self.tainted
            .extend(ids.into_iter().filter(|i| i != "mut" && i != "ref"));
    }

    fn block(&mut self, b: &syn::Block) {
        let mut run: Vec<&syn::Stmt> = Vec::new();
        for s in &b.stmts {
            if self.pure(s) {
                run.push(s);
                continue;
            }
            self.flush(&mut run);
            self.taint(s);
            self.inner(s);
        }
        self.flush(&mut run);
    }

    /// Saf olmayan satırın içi de aranır: `for`/`if`/`while`/`match` gövdeleri ve büyük saf alt
    /// ifadeler. `#[cfg]`li satırın içine de girilir; oradan çıkan parça o korumayı taşır.
    fn inner(&mut self, s: &syn::Stmt) {
        let attrs = leading_attrs(s.to_token_stream());
        if attrs.iter().any(|g| {
            !g.stream()
                .into_iter()
                .next()
                .is_some_and(|x| x.to_string() == "cfg")
        }) {
            return;
        }
        let e = match s {
            syn::Stmt::Expr(e, _) => e,
            syn::Stmt::Local(l) => match &l.init {
                Some(i) => &*i.expr,
                None => return,
            },
            _ => return,
        };
        let saved = self.cfg.clone();
        for g in &attrs {
            self.cfg.push_str(&format!("#[{}]\n", g.stream()));
        }
        self.bodies(e);
        self.exprs(e);
        self.cfg = saved;
    }

    fn bodies(&mut self, e: &syn::Expr) {
        let held = self.self_held;
        match e {
            syn::Expr::If(i) => {
                self.self_held |= matches!(&*i.cond, syn::Expr::Let(l) if mentions_self(l.expr.to_token_stream()));
                self.block(&i.then_branch);
                self.self_held = held;
                if let Some((_, e)) = &i.else_branch {
                    match &**e {
                        syn::Expr::Block(b) => self.block(&b.block),
                        other => self.bodies(other), // else if
                    }
                }
            }
            syn::Expr::ForLoop(f) => {
                self.self_held |= mentions_self(f.expr.to_token_stream());
                self.block(&f.body);
            }
            syn::Expr::While(w) => {
                self.self_held |= matches!(&*w.cond, syn::Expr::Let(l) if mentions_self(l.expr.to_token_stream()));
                self.block(&w.body);
            }
            syn::Expr::Loop(l) => self.block(&l.body),
            syn::Expr::Block(b) => self.block(&b.block),
            syn::Expr::Match(m) => {
                self.self_held |= mentions_self(m.expr.to_token_stream());
                for arm in &m.arms {
                    match &*arm.body {
                        syn::Expr::Block(b) => self.block(&b.block),
                        other => {
                            self.bodies(other);
                            self.exprs(other);
                        }
                    }
                }
            }
            _ => {}
        }
        self.self_held = held;
    }

    /// Saf olmayan ifadenin büyük saf alt ifadeleri. Yalnız değer olarak kullanılan yerlerden:
    /// argümanlar, işlenenler, sağ taraf, koşul. Yer gösteren ifadeye (`self.v`, `&mut x`, alıcı,
    /// `match`/`if let`'in konusu) dokunulmaz: çıkarılırsa kopya olur, anlamı değişir.
    fn exprs(&mut self, e: &syn::Expr) {
        use syn::Expr as E;
        let kids: Vec<&syn::Expr> = match e {
            E::Call(c) => c.args.iter().collect(),
            E::MethodCall(m) => m.args.iter().collect(),
            E::Binary(b) if assigns(&b.op) => vec![&b.right],
            E::Binary(b) => vec![&b.left, &b.right],
            E::Unary(u) if !matches!(u.op, syn::UnOp::Deref(_)) => vec![&u.expr],
            E::Cast(c) => vec![&c.expr],
            E::Paren(p) => vec![&p.expr],
            E::Struct(s) => s.fields.iter().map(|f| &f.expr).collect(),
            E::Array(a) => a.elems.iter().collect(),
            E::Tuple(t) => t.elems.iter().collect(),
            E::Assign(a) => vec![&a.right],
            E::Return(r) => r.expr.iter().map(|x| &**x).collect(),
            E::If(i) => vec![&i.cond],
            E::While(w) => vec![&w.cond],
            E::ForLoop(f) => vec![&f.expr],
            E::Index(i) => vec![&i.index],
            _ => Vec::new(),
        };
        for k in kids {
            if let Some((start, end)) = self.big_pure(k) {
                self.out.push(Cand {
                    host: self.host.clone(),
                    cfg: self.cfg.clone(),
                    start,
                    end,
                });
            } else {
                self.exprs(k);
            }
        }
    }

    /// Ayrı fonksiyon olmaya değecek kadar büyük ve saf mı; öyleyse yeri.
    fn big_pure(&self, e: &syn::Expr) -> Option<(usize, usize)> {
        use syn::Expr as E;
        if matches!(
            e,
            E::Path(_)
                | E::Lit(_)
                | E::Reference(_)
                | E::Field(_)
                | E::Index(_)
                | E::Macro(_)
                | E::Closure(_)
                | E::Let(_)
                | E::Unsafe(_)
                | E::Async(_)
                | E::Paren(_)
        ) {
            return None;
        }
        let toks: Vec<TokenTree> = e.to_token_stream().into_iter().collect();
        let start = self.t.at(toks.first()?.span().start());
        let end = self.t.at(toks.last()?.span().end());
        let text = &self.t.s[start..end];
        if text.chars().filter(|c| !c.is_whitespace()).count() < MIN_EXPR_CHARS {
            return None;
        }
        let mut b = BodyVisitor::new(self.ctx, self.imports, self.globs, self.impl_ty.clone());
        b.visit_expr(e);
        let mut f = Flow(false);
        f.visit_expr(e);
        let mut ids = HashSet::new();
        idents(e.to_token_stream(), &mut ids);
        let borrows = self.self_held && ids.contains("self");
        let writes = writes_outside(&[e.to_token_stream()]);
        (b.reasons.is_empty()
            && !b.os
            && !f.0
            && ids.is_disjoint(&self.tainted)
            && !borrows
            && !writes)
            .then_some((start, end))
    }

    fn flush(&mut self, run: &mut Vec<&syn::Stmt>) {
        if let (Some(first), Some(last)) = (run.first(), run.last()) {
            let toks: Vec<TokenTree> = first.to_token_stream().into_iter().collect();
            let start = self.t.at(toks[0].span().start());
            let toks: Vec<TokenTree> = last.to_token_stream().into_iter().collect();
            let end = self.t.at(toks[toks.len() - 1].span().end());
            let ts: Vec<proc_macro2::TokenStream> =
                run.iter().map(|s| s.to_token_stream()).collect();
            let borrows = self.self_held && ts.iter().any(|t| mentions_self(t.clone()));
            if self.t.s[start..end]
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.trim().starts_with("//"))
                .count()
                >= MIN_LINES
                && !borrows
                && !writes_outside(&ts)
            {
                self.out.push(Cand {
                    host: self.host.clone(),
                    cfg: self.cfg.clone(),
                    start,
                    end,
                });
            }
        }
        run.clear();
    }

    fn func(&mut self, sig: &syn::Signature, body: &syn::Block) {
        self.host = sig.ident.to_string();
        self.tainted.clear();
        self.self_held = false;
        for input in &sig.inputs {
            if let syn::FnArg::Typed(pt) = input {
                let mut b =
                    BodyVisitor::new(self.ctx, self.imports, self.globs, self.impl_ty.clone());
                b.visit_type(&pt.ty);
                if !b.reasons.is_empty() {
                    let mut ids = HashSet::new();
                    idents(pt.pat.to_token_stream(), &mut ids);
                    self.tainted.extend(ids);
                }
            }
        }
        self.block(body);
    }
}

fn candidates(
    ctx: &CrateCtx,
    imports: &HashMap<String, Vec<String>>,
    globs: &[String],
    ast: &syn::File,
    t: &Text,
) -> Vec<Cand> {
    let mut f = Finder {
        ctx,
        imports,
        globs,
        t,
        impl_ty: None,
        host: String::new(),
        cfg: String::new(),
        tainted: HashSet::new(),
        self_held: false,
        out: Vec::new(),
    };
    for item in &ast.items {
        match item {
            syn::Item::Fn(x) => {
                f.impl_ty = None;
                f.cfg = cfgs(&x.attrs);
                f.func(&x.sig, &x.block);
            }
            syn::Item::Impl(i) => {
                f.impl_ty = match &*i.self_ty {
                    syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                };
                for m in &i.items {
                    if let syn::ImplItem::Fn(x) = m {
                        f.cfg = cfgs(&i.attrs) + &cfgs(&x.attrs);
                        f.func(&x.sig, &x.block);
                    }
                }
            }
            _ => {}
        }
    }
    f.out
}

/// RA'nın yazdığı `fun_name`: yeri, saf mı, içinde olduğu `impl`'in başlığı.
struct Made {
    start: usize,
    end: usize,
    pure: bool,
    impl_head: Option<String>,
}

fn find_made(
    ctx: &CrateCtx,
    imports: &HashMap<String, Vec<String>>,
    globs: &[String],
    ast: &syn::File,
    t: &Text,
    name: &str,
) -> Option<Made> {
    for item in &ast.items {
        match item {
            syn::Item::Fn(f) if f.sig.ident == name => {
                let (start, end) = t.extent(item.to_token_stream());
                let pure =
                    fn_reasons(ctx, imports, globs, None, &f.attrs, &f.sig, &f.block).is_empty();
                return Some(Made {
                    start,
                    end,
                    pure,
                    impl_head: None,
                });
            }
            syn::Item::Impl(i) => {
                let ty = match &*i.self_ty {
                    syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
                    _ => None,
                };
                for m in &i.items {
                    if let syn::ImplItem::Fn(f) = m
                        && f.sig.ident == name
                    {
                        let (start, end) = t.extent(m.to_token_stream());
                        let pure = i.trait_.is_none()
                            && fn_reasons(
                                ctx,
                                imports,
                                globs,
                                ty.clone(),
                                &f.attrs,
                                &f.sig,
                                &f.block,
                            )
                            .is_empty();
                        let ts = item.to_token_stream();
                        let head = t.at(after_attrs(ts)?.span().start());
                        let open = t.at(i.brace_token.span.open().start());
                        return Some(Made {
                            start,
                            end,
                            pure,
                            impl_head: Some(t.s[head..open].trim_end().to_string()),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn replace_word(text: &str, from: &str, to: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(from) {
        let before = rest[..i].chars().last();
        let after = rest[i + from.len()..].chars().next();
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        out.push_str(&rest[..i]);
        out.push_str(if word(before) || word(after) {
            from
        } else {
            to
        });
        rest = &rest[i + from.len()..];
    }
    out.push_str(rest);
    out
}

/// Geri alınmış bir parça: hangi kabuk fonksiyonundan, hangi adla.
struct Done {
    key: String,
    name: String,
    host: String,
}

/// Bir crate'in `<ad>_kabuk.rs` dosyalarını inceltir; kaç fonksiyon geri alındığını döndürür.
/// rust-analyzer'ın çıkarması bazen derlenmez (ödünç alma, eksik `use`): her turdan sonra
/// `cargo check` çalışır, hatanın düştüğü parça yasaklanır ve crate baştan inceltilir.
pub(crate) fn crate_files(
    ra: &mut Ra,
    ctx: &CrateCtx,
    shells: &[PathBuf],
    target: Option<&str>,
) -> usize {
    // Tarayıcı crate'i tarayıcı hedefiyle, diğerleri bilgisayar hedefiyle: öbür hedefte kod kapalı
    // (cfg) kalır, rust-analyzer tipleri bilemez.
    if ctx.c.web != target.is_some_and(|t| t.starts_with("wasm32")) {
        return 0;
    }
    let mut files: Vec<(PathBuf, String)> = Vec::new();
    for sh in shells {
        let sh = fs::canonicalize(sh).unwrap();
        let parent = sh.with_file_name(
            sh.file_name()
                .unwrap()
                .to_string_lossy()
                .replace("_kabuk.rs", ".rs"),
        );
        for p in [sh, parent] {
            if let Ok(t) = fs::read_to_string(&p) {
                files.push((p, t));
            }
        }
    }
    if files.is_empty() {
        return 0;
    }
    // Parça çıkarmadan önce de derlenmiyorsa her parça suçlu görünürdü: hiç başlanmaz.
    if !cargo_check(&ctx.c.dir, &ctx.c.pkg, target).0.is_empty() {
        eprintln!("{}: inceltmeden önce derlenmiyor, atlandı", ctx.c.name);
        return 0;
    }
    let mut blocked = HashSet::new();
    for round in 1..=30 {
        for (p, t) in &files {
            fs::write(p, t).unwrap();
            ra.set(p, t);
        }
        let done = thin_files(ra, ctx, shells, &blocked);
        if done.is_empty() {
            return 0;
        }
        let (mut errors, warnings, fixes) = cargo_check(&ctx.c.dir, &ctx.c.pkg, target);
        // Yeni parçanın kendi uyarısı (örn. hiç kullanılmıyor) da hata sayılır; dışarıdakiler sayılmaz.
        errors.extend(
            warnings
                .into_iter()
                .filter(|(f, l)| fn_at(f, *l).is_some_and(|n| done.iter().any(|d| d.name == n))),
        );
        if errors.is_empty() {
            apply_fixes(&fixes);
            return done.len();
        }
        // Hata yeni fonksiyonun kendi içindeyse o parça bozuktur: hepsi birden yasaklanır. Yoksa
        // hata çağrı satırında ya da kabuk fonksiyonunda: sonrakiler çoğu zaman öncekinin sonucu,
        // o yüzden suçlananların yalnız en erkeni.
        let mut inside: HashSet<String> = HashSet::new();
        let mut named: HashSet<String> = HashSet::new();
        let mut host: HashSet<String> = HashSet::new();
        for (file, line) in &errors {
            let text = fs::read_to_string(file).unwrap_or_default();
            let src = text.lines().nth(line.saturating_sub(1)).unwrap_or("");
            let at = fn_at(file, *line);
            if std::env::var("RUST2RATTLE_DEBUG").is_ok() {
                eprintln!(
                    "  hata {}:{line}: {} → {:?}",
                    file.display(),
                    src.trim(),
                    at
                );
            }
            inside.extend(
                done.iter()
                    .filter(|d| at.as_deref() == Some(d.name.as_str()))
                    .map(|d| d.key.clone()),
            );
            named.extend(
                done.iter()
                    .filter(|d| src.contains(&format!("{}(", d.name)))
                    .map(|d| d.key.clone()),
            );
            host.extend(
                done.iter()
                    .filter(|d| at.as_deref() == Some(d.host.as_str()))
                    .map(|d| d.key.clone()),
            );
        }
        let earliest = |set: &HashSet<String>| {
            done.iter()
                .find(|d| set.contains(&d.key))
                .map(|d| d.key.clone())
        };
        let bad: HashSet<String> = if !inside.is_empty() {
            inside
        } else if let Some(k) = earliest(&named).or_else(|| earliest(&host)) {
            HashSet::from([k])
        } else {
            done.iter().map(|d| d.key.clone()).collect() // hata bir parçaya bağlanamadı: hepsinden vazgeç
        };
        if std::env::var("RUST2RATTLE_DEBUG").is_ok() {
            for d in done.iter().filter(|d| bad.contains(&d.key)) {
                eprintln!(
                    "  yasak: {} ← {}",
                    d.name,
                    d.key.lines().nth(1).unwrap_or("").trim()
                );
            }
        }
        eprintln!(
            "{}: {}. tur derlenmedi ({} hata), {} parça yasaklandı",
            ctx.c.name,
            round,
            errors.len(),
            bad.len()
        );
        blocked.extend(bad);
    }
    for (p, t) in &files {
        fs::write(p, t).unwrap();
        ra.set(p, t);
    }
    0
}

pub(crate) type Fix = (PathBuf, usize, usize, String);
/// Derleyici iletisinin yeri: dosya, satır.
pub(crate) type At = (PathBuf, usize);

/// Gereksiz `mut` gibi derleyicinin kesin önerdiği düzeltmeleri uygular (sondan başa).
fn apply_fixes(fixes: &[Fix]) {
    let mut by_file: HashMap<&PathBuf, Vec<&Fix>> = HashMap::new();
    for f in fixes {
        by_file.entry(&f.0).or_default().push(f);
    }
    for (file, mut fs_) in by_file {
        fs_.sort_by_key(|f| std::cmp::Reverse(f.1));
        fs_.dedup_by(|a, b| a.1 == b.1 && a.2 == b.2);
        let mut text = fs::read_to_string(file).unwrap();
        for (_, s, e, r) in fs_ {
            if *e <= text.len() {
                text.replace_range(*s..*e, r);
            }
        }
        fs::write(file, text).unwrap();
    }
}

/// Rattle'ın özellikleri (`rattle`, `kopru`, `kopru-dene`) dışındaki bütün özellikler. Onlar açılınca Rust'ta da
/// Rattle için kapatılan kod düşer, sağlam parça hatalı görünürdü.
fn all_but_rattle(dir: &Path) -> Vec<String> {
    let manifest: toml::Table = fs::read_to_string(dir.join("Cargo.toml"))
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or_default();
    let own = |f: &str| ["rattle", "kopru", "kopru-dene"].contains(&f);
    let features = manifest.get("features").and_then(|f| f.as_table());
    let Some(features) = features.filter(|f| f.keys().any(|k| own(k))) else {
        return vec!["--all-features".into()];
    };
    let mut names: Vec<String> = features.keys().filter(|k| !own(k)).cloned().collect();
    // İsteğe bağlı bağımlılığın örtük özelliği: hiçbir yerde `dep:ad` yazmıyorsa vardır.
    let listed = toml::to_string(features).unwrap_or_default();
    let mut tables: Vec<&toml::Value> = manifest.get("dependencies").into_iter().collect();
    if let Some(t) = manifest.get("target").and_then(|t| t.as_table()) {
        tables.extend(t.values().filter_map(|c| c.get("dependencies")));
    }
    for (name, spec) in tables.iter().filter_map(|t| t.as_table()).flatten() {
        let optional = spec.get("optional").and_then(|o| o.as_bool()) == Some(true);
        if optional && !names.contains(name) && !listed.contains(&format!("\"dep:{name}\"")) {
            names.push(name.clone());
        }
    }
    if names.is_empty() {
        return vec![];
    }
    vec!["--features".into(), names.join(",")]
}

/// rust-analyzer çıkardığı fonksiyonun dönüşüne ömür yazmaz; Rust onu yalnız tek ödünç parametre varsa kendisi bulur.
/// Ödünç parametre yoksa `'static`, birden çoksa hepsine tek bir ömür yazılır. Tahmin yanlışsa derleyici reddeder,
/// parça eskisi gibi elenir.
fn name_lifetimes(body: &str) -> String {
    struct Refs(Vec<proc_macro2::LineColumn>);
    impl<'a> Visit<'a> for Refs {
        fn visit_type_reference(&mut self, r: &'a syn::TypeReference) {
            if r.lifetime.is_none() {
                self.0.push(r.and_token.span.end());
            }
            visit::visit_type_reference(self, r);
        }
        // `impl Fn(&str) -> &str`: kendi içinde çözülür.
        fn visit_parenthesized_generic_arguments(&mut self, _: &'a syn::ParenthesizedGenericArguments) {}
        fn visit_type_bare_fn(&mut self, _: &'a syn::TypeBareFn) {}
    }
    let Ok(f) = syn::parse_str::<syn::ItemFn>(body) else {
        return body.to_string();
    };
    if f.sig.generics.lt_token.is_some() {
        return body.to_string();
    }
    let (mut inputs, mut output) = (Refs(vec![]), Refs(vec![]));
    f.sig.inputs.iter().for_each(|i| inputs.visit_fn_arg(i));
    output.visit_return_type(&f.sig.output);
    if output.0.is_empty() || inputs.0.len() == 1 {
        return body.to_string();
    }
    let t = Text::new(body);
    let mut at: Vec<(usize, &str)> = vec![];
    if inputs.0.is_empty() {
        at.extend(output.0.iter().map(|l| (t.at(*l), "'static ")));
    } else {
        at.extend(inputs.0.iter().chain(&output.0).map(|l| (t.at(*l), "'a ")));
        at.push((t.at(f.sig.ident.span().end()), "<'a>"));
    }
    at.sort();
    let mut out = body.to_string();
    for (i, s) in at.into_iter().rev() {
        out.insert_str(i, s);
    }
    out
}

/// Varsayılan ve tüm özelliklerle derler. Döndürür: hatalar, uyarılar (dosya, satır) ve
/// `unused_mut` düzeltmeleri.
pub(crate) fn cargo_check(
    dir: &Path,
    pkg: &str,
    target: Option<&str>,
) -> (Vec<At>, Vec<At>, Vec<Fix>) {
    let cargo = std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into());
    let (mut errors, mut warnings, mut fixes) = (Vec::new(), Vec::new(), Vec::new());
    let spec = crate::pkg_spec(dir, pkg);
    // Önce tüm özellikler: hata varsa ikinci derlemeye gerek yok (tur yarı sürede biter).
    for all in [true, false] {
        if !errors.is_empty() {
            break;
        }
        let mut cmd = Command::new(&cargo);
        cmd.args(["check", "-q", "--message-format=json", "-p", &spec])
            .current_dir(dir);
        if all {
            cmd.args(all_but_rattle(dir));
        }
        match target {
            Some(t) => drop(cmd.args(["--target", t])),
            None => drop(cmd.arg("--all-targets")),
        }
        let out = cmd
            .stderr(Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("{cargo} çalıştırılamadı: {e}"));
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Ok(m) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if m["reason"] != "compiler-message" {
                continue;
            }
            let level = m["message"]["level"].as_str().unwrap_or("");
            if level != "error" && level != "warning" {
                continue;
            }
            let root = PathBuf::from(m["manifest_path"].as_str().unwrap_or(""))
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_default();
            for sp in m["message"]["spans"].as_array().into_iter().flatten() {
                // Yol çalışma alanının kökünden yazılır: paketin klasöründen yukarı doğru ara.
                let name = sp["file_name"].as_str().unwrap_or("");
                let Some(f) = root.ancestors().map(|a| a.join(name)).find(|f| f.exists()) else {
                    continue;
                };
                let f = fs::canonicalize(&f).unwrap_or(f);
                let at = (f.clone(), sp["line_start"].as_u64().unwrap_or(0) as usize);
                if level == "error" {
                    if std::env::var("RUST2RATTLE_DEBUG").is_ok() && sp["is_primary"] == true {
                        eprintln!(
                            "  derleyici {}:{}: {}",
                            at.0.file_name().unwrap_or_default().to_string_lossy(),
                            at.1,
                            m["message"]["message"].as_str().unwrap_or("")
                        );
                    }
                    errors.push(at);
                } else if m["message"]["code"]["code"] == "unused_mut" {
                    for ch in m["message"]["children"].as_array().into_iter().flatten() {
                        for cs in ch["spans"].as_array().into_iter().flatten() {
                            if let Some(r) = cs["suggested_replacement"].as_str() {
                                fixes.push((
                                    f.clone(),
                                    cs["byte_start"].as_u64().unwrap_or(0) as usize,
                                    cs["byte_end"].as_u64().unwrap_or(0) as usize,
                                    r.to_string(),
                                ));
                            }
                        }
                    }
                } else {
                    warnings.push(at);
                }
            }
        }
    }
    (errors, warnings, fixes)
}

/// Dosyada bu satırı içeren fonksiyonun adı (impl içindeyse metot adı).
fn fn_at(file: &Path, line: usize) -> Option<String> {
    let ast = syn::parse_file(&fs::read_to_string(file).ok()?).ok()?;
    let inside = |ts: proc_macro2::TokenStream| {
        let toks: Vec<TokenTree> = ts.into_iter().collect();
        let (a, b) = (
            toks.first()?.span().start().line,
            toks.last()?.span().end().line,
        );
        Some((a..=b).contains(&line))
    };
    for item in &ast.items {
        match item {
            syn::Item::Fn(f) if inside(item.to_token_stream())? => {
                return Some(f.sig.ident.to_string());
            }
            syn::Item::Impl(i) => {
                for m in &i.items {
                    if let syn::ImplItem::Fn(f) = m
                        && inside(m.to_token_stream())?
                    {
                        return Some(f.sig.ident.to_string());
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Bir dosyanın `use` adları: (ad, yol). `a::b::{self}` ad olarak `b`'dir.
pub(crate) fn use_names(ast: &syn::File) -> Vec<(String, Vec<String>)> {
    let mut v: Vec<_> = super::imports(ast)
        .0
        .into_iter()
        .filter_map(|(mut n, mut path)| {
            if path.last().is_some_and(|l| l == "self") {
                path.pop();
                if n == "self" {
                    n = path.last()?.clone();
                }
            }
            Some((n, path))
        })
        .collect();
    v.sort();
    v
}

/// Kabuktaki `use`'dan, kullanılan ve dosyada olmayan adların satırları. Aynı ad iki kez tanımlanmasın:
/// kabuktaki satır başka görünürlükte (`pub(super) use ..`) ya da başka gruplanmış olabilir.
fn missing_use(
    text: &str,
    u: &syn::ItemUse,
    used: &HashSet<String>,
    have: &HashSet<String>,
) -> String {
    let names = use_names(&syn::File {
        shebang: None,
        attrs: Vec::new(),
        items: vec![syn::Item::Use(u.clone())],
    });
    let attrs: String = u
        .attrs
        .iter()
        .map(|a| {
            let end = a.bracket_token.span.close().byte_range().end;
            format!("{}\n", &text[a.pound_token.span.byte_range().start..end])
        })
        .collect();
    let lead = if u.leading_colon.is_some() { "::" } else { "" };
    names
        .into_iter()
        .filter(|(n, _)| used.contains(n) && !have.contains(n))
        .map(|(n, path)| {
            let alias = match path.last() {
                Some(l) if *l != n => format!(" as {n}"),
                _ => String::new(),
            };
            format!("{attrs}use {lead}{}{alias};\n", path.join("::"))
        })
        .collect()
}

fn thin_files(
    ra: &mut Ra,
    ctx: &CrateCtx,
    shells: &[PathBuf],
    blocked: &HashSet<String>,
) -> Vec<Done> {
    let mut done = Vec::new();
    for shell in shells {
        let shell = &fs::canonicalize(shell).unwrap();
        let stem = shell.file_stem().unwrap().to_string_lossy().to_string();
        let Some(base) = stem.strip_suffix("_kabuk") else {
            continue;
        };
        let parent_path = shell.with_file_name(format!("{base}.rs"));
        let Ok(mut parent) = fs::read_to_string(&parent_path) else {
            continue;
        };
        if !parent.contains(&format!("#[path = \"{stem}.rs\"]")) {
            continue;
        }
        let mut text = fs::read_to_string(shell).unwrap();
        let mut tried: HashSet<String> = blocked.clone();
        let mut n = 0;
        loop {
            let Ok(ast) = syn::parse_file(&text) else {
                break;
            };
            // Kabuk, dosyanın adlarını `use super::*` ile görür: onun `use` satırları da sayılır.
            let (mut imports, mut globs) = syn::parse_file(&parent)
                .map(|p| super::imports(&p))
                .unwrap_or_default();
            let (own, own_globs) = super::imports(&ast);
            imports.extend(own);
            globs.extend(own_globs);
            let globs: Vec<String> = globs
                .into_iter()
                .filter(|g| ctx.c.external.contains(g))
                .collect();
            let t = Text::new(&text);
            if std::env::var("RUST2RATTLE_DEBUG").is_ok() && n == 0 && tried.is_empty() {
                eprintln!(
                    "  {}: {} aday",
                    shell.display(),
                    candidates(ctx, &imports, &globs, &ast, &t).len()
                );
            }
            let Some(c) = candidates(ctx, &imports, &globs, &ast, &t)
                .into_iter()
                .find(|c| !tried.contains(&format!("{}\n{}", c.host, &text[c.start..c.end])))
            else {
                break;
            };
            tried.insert(format!("{}\n{}", c.host, &text[c.start..c.end]));
            let debug = std::env::var("RUST2RATTLE_DEBUG").is_ok();
            let ask = (shell.clone(), text.clone(), c.start, c.end);
            let new = match ra.made.get(&ask) {
                Some(new) => new.clone(),
                None => {
                    let new = ra.extract(shell, &text, c.start, c.end);
                    ra.made.insert(ask, new.clone());
                    new
                }
            };
            let Some(new) = new else {
                if debug {
                    eprintln!(
                        "  RA çıkaramadı: {} {}..",
                        c.host,
                        text[c.start..c.end].lines().next().unwrap_or("")
                    );
                }
                continue;
            };
            let key = format!("{}\n{}", c.host, &text[c.start..c.end]);
            let mut name = format!("{}_saf", c.host);
            let mut k = 1;
            while parent.contains(&format!("{name}{k}")) || new.contains(&format!("{name}{k}")) {
                k += 1;
            }
            name = format!("{name}{k}");
            let new = replace_word(&new, "fun_name", &name);
            let Ok(nast) = syn::parse_file(&new) else {
                if debug {
                    eprintln!("  RA'nın çıktısı ayrıştırılamadı: {}", c.host);
                }
                continue;
            };
            let nt = Text::new(&new);
            let Some(made) = find_made(ctx, &imports, &globs, &nast, &nt, &name) else {
                if debug {
                    eprintln!("  yeni fonksiyon bulunamadı: {} ({name})", c.host);
                }
                continue;
            };
            if !made.pure {
                if debug {
                    eprintln!(
                        "  saf değil: {}",
                        new[made.start..made.end]
                            .lines()
                            .find(|l| l.contains("fn "))
                            .unwrap_or("")
                    );
                }
                continue; // RA'nın açtığı parametreler dış tipte: geri al (metin eskisi gibi kalır)
            }
            // Yeni fonksiyonu kabuktan kesip dosyaya koy; kullandığı (dış olmayan) `use` satırlarını da.
            let body = match &made.impl_head {
                None => name_lifetimes(&new[made.start..made.end]),
                Some(_) => new[made.start..made.end].to_string(),
            };
            let mut used = HashSet::new();
            if let Ok(f) = syn::parse_file(&format!("fn _x() {{}}\n{body}")) {
                idents(f.to_token_stream(), &mut used);
            }
            let mut extra = String::new();
            let mut have: HashSet<String> = syn::parse_file(&parent)
                .map(|p| use_names(&p).into_iter().map(|(n, _)| n).collect())
                .unwrap_or_default();
            for item in &nast.items {
                if let syn::Item::Use(u) = item {
                    let f = syn::File {
                        shebang: None,
                        attrs: Vec::new(),
                        items: vec![item.clone()],
                    };
                    let root = u
                        .tree
                        .to_token_stream()
                        .into_iter()
                        .next()
                        .map(|t| t.to_string())
                        .unwrap_or_default();
                    if super::imports(&f).1.is_empty()
                        && !ctx.c.external.contains(&root)
                        && root != "super"
                        && root != "self"
                    {
                        extra.push_str(&missing_use(&new, u, &used, &have));
                        have.extend(use_names(&f).into_iter().map(|(n, _)| n));
                    }
                }
            }
            let moved = match &made.impl_head {
                Some(h) => format!("{}{h} {{\n{body}}}\n", c.cfg),
                None => format!("{}{}", c.cfg, body.trim_start_matches('\n')),
            };
            let at = parent.find(FOOTER).unwrap_or(parent.len());
            parent.insert_str(
                at,
                &format!(
                    "\n{extra}{}",
                    moved.trim_end_matches('\n').to_string() + "\n"
                ),
            );
            text = format!("{}{}", &new[..made.start], &new[made.end..]);
            ra.set(&parent_path, &parent);
            ra.set(shell, &text);
            fs::write(&parent_path, &parent).unwrap();
            fs::write(shell, &text).unwrap();
            eprintln!(
                "{}: {name} dosyaya geri alındı ({} satır)",
                parent_path.display(),
                body.lines().count()
            );
            n += 1;
            done.push(Done {
                key,
                name,
                host: c.host.clone(),
            });
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cikan_fonksiyonun_omru_yazilir() {
        assert_eq!(
            name_lifetimes("fn a(f: impl Fn(&str) -> bool) -> &str { \"\" }"),
            "fn a(f: impl Fn(&str) -> bool) -> &'static str { \"\" }"
        );
        assert_eq!(
            name_lifetimes("fn b(r: &R, p: &String) -> [&str; 2] { x }"),
            "fn b<'a>(r: &'a R, p: &'a String) -> [&'a str; 2] { x }"
        );
        for same in ["fn c(r: &R) -> &str { x }", "fn d(r: &R, p: &R) -> u8 { x }"] {
            assert_eq!(name_lifetimes(same), same);
        }
    }

    #[test]
    fn denetimde_rattle_ozelligi_acilmaz() {
        let dir = std::env::temp_dir().join("r2r-ozellik");
        fs::create_dir_all(&dir).unwrap();
        let set = |t: &str| fs::write(dir.join("Cargo.toml"), t).unwrap();
        set("[features]\na = []\n");
        assert_eq!(all_but_rattle(&dir), ["--all-features"]);
        set("[features]\na = [\"dep:x\"]\nrattle = []\n[dependencies]\nx = { version = \"1\", optional = true }\ny = { version = \"1\", optional = true }\n");
        assert_eq!(all_but_rattle(&dir), ["--features", "a,y"]);
        set("[features]\nrattle = []\n");
        assert!(all_but_rattle(&dir).is_empty());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn dosyada_olan_ad_yeniden_yazilmaz() {
        let src = "#[allow(unused_imports)]\npub(super) use crate::review::{self, Review, Oteki as O};\n";
        let f = syn::parse_file(src).unwrap();
        let syn::Item::Use(u) = &f.items[0] else {
            panic!()
        };
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
        let used = set(&["review", "Review", "O"]);
        assert_eq!(missing_use(src, u, &used, &set(&["review", "Review", "O"])), "");
        assert_eq!(
            missing_use(src, u, &used, &set(&["Review"])),
            "#[allow(unused_imports)]\nuse crate::review::Oteki as O;\n#[allow(unused_imports)]\nuse crate::review;\n"
        );
    }


    #[test]
    fn konum_ve_ad_değiştirme() {
        let t = "ab\nçş𝄞x\n";
        let at = t.find('x').unwrap();
        assert_eq!(lsp_pos(t, at), json!({"line": 1, "character": 4})); // 𝄞 UTF-16'da iki birim
        assert_eq!(from_lsp(t, &json!({"line": 1, "character": 4})), Some(at));
        assert_eq!(
            replace_word("fun_name(x); my_fun_name; fun_name2", "fun_name", "f_saf1"),
            "f_saf1(x); my_fun_name; fun_name2"
        );
    }
}
