//! Kendi biçimini yazan crate'i (toml, ron, bincode …) döngüsü kesilmiş serde'ye bağlar (`rust2rattle port`,
//! ya da tek başına `rust2rattle bicim <proje> --serde <klasör>`).
//!
//! Neden: Rattle'ın ispatlayıcısı sınırları birbirine dönen genel metotları reddediyor. Kesilmiş serde'de
//! `Serializer` ailesi `T: Serialize` yerine `T: Emit<Self::Raw>`, `Deserializer` ile `VariantAccess` ise `V: Visitor`
//! yerine `V: Accept<'de, Self::Raw>` ister. Tür yazan ya da türeten kod değişmez; biçim yazan kodun imzası değişir.
//!
//! Bağlama: imzalar yenilenir, gövdenin başına `let value = &ByRef(value);` ya da `let visitor = Host(visitor);` gelir.
//! İkisi de eski sınırı sağlar, bu yüzden gövdenin kendisi değişmez. `type Raw = NoRaw<Self::Error>;` ile değerler
//! yedek yoldan (`dyn`) geçer. Hızlı yol `duz_yol` modülünde.
//!
//! Token ağacı üzerinde çalışır: `macro_rules!` gövdelerindeki metotlar da aynı yoldan geçer.

use super::*;
use proc_macro2::{Delimiter, Group, TokenStream, TokenTree};

/// `--serde <klasör>`: döngüsü kesilmiş serde. Verilmezse `kutuphaneler`'deki, o da kesilmişse kullanılır.
pub(crate) static SERDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(crate) const SER: [&str; 8] =
    ["Serializer", "SerializeSeq", "SerializeTuple", "SerializeTupleStruct", "SerializeTupleVariant", "SerializeMap", "SerializeStruct", "SerializeStructVariant"];
pub(crate) const DE: [&str; 2] = ["Deserializer", "VariantAccess"];

/// Biçim uygulamalarının gövdesinde çağrılan makrolar.
#[derive(Clone, Copy, Default)]
pub(crate) struct Used {
    /// Yazma tarafı (`Serializer` ailesi) mı.
    ser: bool,
    /// Biçim uygulamalarının gövdesindeki ve toplam çağrı sayısı. Farklıysa makro başka yerde de kullanılıyor:
    /// aslı kalır, bağlı bir kopyası (`ad__bagli`) yazılır (serde_json'un `deserialize_numeric_key!`'i).
    inside: usize,
    all: usize,
    /// Crate'te tanımlı ve gövdesinde metot var.
    defined: bool,
}
type Macros = HashMap<String, Used>;

pub(crate) type Edit = (usize, usize, String);

/// Yerleri çakışmayan değişiklikleri sondan başa uygular.
pub(crate) fn apply(text: &str, mut edits: Vec<Edit>) -> String {
    edits.sort_by_key(|e| (e.0, e.1));
    let mut out = text.to_string();
    for (a, z, new) in edits.into_iter().rev() {
        out.replace_range(a..z, &new);
    }
    out
}

pub(crate) fn is_p(t: &TokenTree, c: char) -> bool {
    matches!(t, TokenTree::Punct(p) if p.as_char() == c)
}
pub(crate) fn is_i(t: &TokenTree, s: &str) -> bool {
    matches!(t, TokenTree::Ident(i) if i == s)
}
pub(crate) fn group(t: &TokenTree, d: Delimiter) -> Option<&Group> {
    match t {
        TokenTree::Group(g) if g.delimiter() == d => Some(g),
        _ => None,
    }
}
pub(crate) fn start(t: &TokenTree) -> usize {
    t.span().byte_range().start
}
pub(crate) fn end(t: &TokenTree) -> usize {
    t.span().byte_range().end
}

/// `toks[at]` bir `<` iken onu kapatan `>`'nin sırası. `->` ve `=>` kapatmaz.
pub(crate) fn close_angle(toks: &[TokenTree], at: usize) -> Option<usize> {
    let mut depth = 0i32;
    for i in at..toks.len() {
        if is_p(&toks[i], '<') {
            depth += 1;
        } else if is_p(&toks[i], '>') && !(i > 0 && (is_p(&toks[i - 1], '-') || is_p(&toks[i - 1], '='))) {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// `impl<..> yol::Trait<..> for Tip where .. { .. }`.
pub(crate) struct Impl {
    pub trait_name: String,
    /// `impl`'den sonraki `<..>`'nin içi.
    pub generics: (usize, usize),
    pub trait_path: (usize, usize),
    pub self_ty: (usize, usize),
    /// `where` dahil, yoksa boş.
    pub wheres: (usize, usize),
    pub body: Group,
    pub span: (usize, usize),
    /// Genel parametrelerden birinin sınırı bir serde biçimi: uygulama başka bir biçimi sarıyor.
    pub wraps: bool,
}

/// `toks[at]` = `impl` ise ve bir trait uygulaması ise parçaları ve gövdenin sırası.
pub(crate) fn read_impl(toks: &[TokenTree], at: usize) -> Option<(Impl, usize)> {
    if !is_i(toks.get(at)?, "impl") {
        return None;
    }
    let mut i = at + 1;
    let mut generics = (end(&toks[at]), end(&toks[at]));
    if is_p(toks.get(i)?, '<') {
        let z = close_angle(toks, i)?;
        generics = (end(&toks[i]), start(&toks[z]));
        i = z + 1;
    }
    let path_from = i;
    let mut name = None;
    while i < toks.len() {
        match &toks[i] {
            t if is_p(t, '<') => i = close_angle(toks, i)?,
            t if is_i(t, "for") => break,
            TokenTree::Ident(id) => name = Some(id.to_string()),
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => return None,
            t if is_p(t, ';') || is_p(t, '!') => return None,
            _ => {}
        }
        i += 1;
    }
    let for_at = i;
    let mut wheres = None;
    i += 1;
    while i < toks.len() {
        match &toks[i] {
            t if is_p(t, '<') => i = close_angle(toks, i)?,
            t if is_i(t, "where") && wheres.is_none() => wheres = Some(i),
            t if is_p(t, ';') => return None,
            TokenTree::Group(g) if g.delimiter() == Delimiter::Brace => {
                let ty_end = wheres.unwrap_or(i);
                return Some((
                    Impl {
                        trait_name: name?,
                        generics,
                        trait_path: (start(&toks[path_from]), end(&toks[for_at - 1])),
                        self_ty: (start(&toks[for_at + 1]), end(&toks[ty_end - 1])),
                        wheres: match wheres {
                            Some(w) => (start(&toks[w]), end(&toks[i - 1])),
                            None => (start(&toks[i]), start(&toks[i])),
                        },
                        body: g.clone(),
                        span: (start(&toks[at]), end(&toks[i])),
                        wraps: toks[at..path_from]
                            .iter()
                            .chain(&toks[wheres.unwrap_or(i)..i])
                            .any(|t| matches!(t, TokenTree::Ident(id) if SER.contains(&id.to_string().as_str()) || DE.contains(&id.to_string().as_str()))),
                    },
                    i,
                ));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Bir metot: `fn ad<..>(..) -> .. where .. { .. }`.
pub(crate) struct Method {
    pub name: String,
    /// Genel parametreler (`<..>` içi) ve `where` ile gövde arası: token sıraları.
    pub generics: Vec<TokenTree>,
    pub args: Group,
    pub tail: Vec<TokenTree>,
    pub body: Option<Group>,
}

/// Gövdedeki metotlar; `$( .. )*` içindekiler de.
pub(crate) fn methods(ts: TokenStream) -> Vec<Method> {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < toks.len() {
        if is_p(&toks[i], '$')
            && let Some(g) = toks.get(i + 1).and_then(|t| group(t, Delimiter::Parenthesis))
        {
            out.extend(methods(g.stream()));
            i += 2;
            continue;
        }
        if !is_i(&toks[i], "fn") {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        let mut name = String::new();
        if toks.get(j).is_some_and(|t| is_p(t, '$')) {
            name.push('$');
            j += 1;
        }
        let Some(TokenTree::Ident(id)) = toks.get(j) else {
            i += 1;
            continue;
        };
        name.push_str(&id.to_string());
        j += 1;
        let mut generics = vec![];
        if toks.get(j).is_some_and(|t| is_p(t, '<')) {
            let Some(z) = close_angle(&toks, j) else { break };
            generics = toks[j + 1..z].to_vec();
            j = z + 1;
        }
        let Some(args) = toks.get(j).and_then(|t| group(t, Delimiter::Parenthesis)) else {
            i = j;
            continue;
        };
        let from = j + 1;
        j += 1;
        while j < toks.len() && !is_p(&toks[j], ';') && group(&toks[j], Delimiter::Brace).is_none() {
            j += 1;
        }
        out.push(Method { name, generics, args: args.clone(), tail: toks[from..j].to_vec(), body: toks.get(j).and_then(|t| group(t, Delimiter::Brace)).cloned() });
        i = j + 1;
    }
    out
}

/// Virgülle ayrılmış parçalar (açılı ayraç içindekiler ayırmaz).
pub(crate) fn split_commas(toks: &[TokenTree]) -> Vec<&[TokenTree]> {
    let mut out = vec![];
    let (mut from, mut i) = (0, 0);
    while i < toks.len() {
        if is_p(&toks[i], '<') {
            i = close_angle(toks, i).unwrap_or(i);
        } else if is_p(&toks[i], ',') {
            out.push(&toks[from..i]);
            from = i + 1;
        }
        i += 1;
    }
    if from < toks.len() {
        out.push(&toks[from..]);
    }
    out
}

/// Genel parametreler ile `where`'deki sınırlar: (`T` ya da `I::Item`, sınırın token'ları).
pub(crate) fn bounds(m: &Method) -> Vec<(String, &[TokenTree])> {
    let mut out = vec![];
    let where_at = m.tail.iter().position(|t| is_i(t, "where")).map_or(m.tail.len(), |w| w + 1);
    for part in split_commas(&m.generics).into_iter().chain(split_commas(&m.tail[where_at.min(m.tail.len())..])) {
        // İlk tek `:` (`::` değil).
        let mut k = 0;
        while k < part.len() {
            if is_p(&part[k], ':') {
                if part.get(k + 1).is_some_and(|t| is_p(t, ':')) {
                    k += 2;
                    continue;
                }
                break;
            }
            k += 1;
        }
        if k > 0 && k < part.len() {
            let who: String = part[..k].iter().map(|t| t.to_string()).collect();
            out.push((who, &part[k + 1..]));
        }
    }
    out
}

/// Sınırdaki `yol::NAME`: yolun ve adın sıraları.
pub(crate) fn find_bound(b: &[TokenTree], name: &str) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < b.len() {
        if is_p(&b[i], '<') {
            i = close_angle(b, i).unwrap_or(i);
        } else if is_i(&b[i], name) {
            let mut a = i;
            while a >= 2 && is_p(&b[a - 1], ':') && is_p(&b[a - 2], ':') {
                a -= 2;
                if a >= 1 && matches!(&b[a - 1], TokenTree::Ident(_)) {
                    a -= 1;
                }
                if a >= 1 && is_p(&b[a - 1], '$') {
                    a -= 1;
                }
            }
            return Some((a, i));
        }
        i += 1;
    }
    None
}

/// `ad: &T` ya da `ad: T` argümanlarından tipi `ty` olanın adı ve referans mı.
pub(crate) fn arg_of(args: &Group, ty: &str) -> Vec<(String, bool)> {
    let toks: Vec<TokenTree> = args.stream().into_iter().collect();
    let mut out = vec![];
    for part in split_commas(&toks) {
        let Some(c) = part.iter().position(|t| is_p(t, ':')) else { continue };
        let Some(TokenTree::Ident(name)) = part[..c].last() else { continue };
        let rest: Vec<&TokenTree> = part[c + 1..].iter().collect();
        let by_ref = rest.first().is_some_and(|t| is_p(t, '&'));
        // `&'a T`, `&T`, `T`: son ad `T` olmalı, arada yalnız `&` ve ömür.
        let last = rest.last().is_some_and(|t| is_i(t, ty));
        let plain = rest.len() == 1 || by_ref && (rest.len() == 2 || rest.len() == 4 && is_p(rest[1], '\''));
        if last && plain && name != "_" {
            out.push((name.to_string(), by_ref));
        }
    }
    out
}

pub(crate) fn mentions(ts: TokenStream, name: &str) -> bool {
    ts.into_iter().any(|t| match t {
        TokenTree::Ident(i) => i == name,
        TokenTree::Group(g) => mentions(g.stream(), name),
        TokenTree::Literal(l) => {
            // `format!("{value}")`
            let s = l.to_string();
            s.contains(&format!("{{{name}}}")) || s.contains(&format!("{{{name}:"))
        }
        _ => false,
    })
}

/// Bir metodun imzasını yeniler, gövdenin başına sarmalamayı koyar. Değişiklik yoksa hiçbir şey.
fn convert_ser(m: &Method, serde: &str, edits: &mut Vec<Edit>) -> bool {
    let mut wraps = String::new();
    let mut hit = false;
    let raw = match m.name.as_str() {
        "collect_seq" => format!("<Self::SerializeSeq as {serde}::ser::SerializeSeq>::Raw"),
        "collect_map" => format!("<Self::SerializeMap as {serde}::ser::SerializeMap>::Raw"),
        _ => "Self::Raw".to_string(),
    };
    for (who, b) in bounds(m) {
        let Some((a, z)) = find_bound(b, "Serialize") else { continue };
        edits.push((start(&b[a]), end(&b[z]), format!("{serde}::ser::Emit<{raw}>")));
        hit = true;
        for (name, by_ref) in arg_of(&m.args, &who) {
            if by_ref && m.body.as_ref().is_some_and(|g| mentions(g.stream(), &name)) {
                wraps.push_str(&format!(" let {name} = &{serde}::ser::ByRef({name});"));
            }
        }
    }
    if hit && let Some(body) = &m.body {
        // Öğeleri yineleyiciden gelenler: her öğe sarılır.
        let item = match m.name.as_str() {
            "collect_seq" => Some(format!("|it| {serde}::ser::ByValue(it)")),
            "collect_map" => Some(format!("|(k, v)| ({serde}::ser::ByValue(k), {serde}::ser::ByValue(v))")),
            _ => None,
        };
        if let Some(item) = item {
            for (who, b) in bounds(m) {
                if find_bound(b, "IntoIterator").is_some() {
                    for (name, _) in arg_of(&m.args, &who) {
                        wraps.push_str(&format!(" let {name} = ::core::iter::Iterator::map(::core::iter::IntoIterator::into_iter({name}), {item});"));
                    }
                }
            }
        }
        if !wraps.is_empty() {
            let at = body.span_open().byte_range().end;
            edits.push((at, at, format!(" #[allow(unused_imports)] use {serde}::ser::Serialize as _;{wraps}")));
        }
    }
    hit
}

pub(crate) const DE_METHODS: [&str; 34] = [
    "deserialize_any",
    "deserialize_bool",
    "deserialize_i8",
    "deserialize_i16",
    "deserialize_i32",
    "deserialize_i64",
    "deserialize_i128",
    "deserialize_u8",
    "deserialize_u16",
    "deserialize_u32",
    "deserialize_u64",
    "deserialize_u128",
    "deserialize_f32",
    "deserialize_f64",
    "deserialize_char",
    "deserialize_str",
    "deserialize_string",
    "deserialize_bytes",
    "deserialize_byte_buf",
    "deserialize_option",
    "deserialize_unit",
    "deserialize_unit_struct",
    "deserialize_newtype_struct",
    "deserialize_seq",
    "deserialize_tuple",
    "deserialize_tuple_struct",
    "deserialize_map",
    "deserialize_struct",
    "deserialize_enum",
    "deserialize_identifier",
    "deserialize_ignored_any",
    "__deserialize_content_v1",
    "tuple_variant",
    "struct_variant",
];

/// `visitor` yalnızca başka bir `deserialize_*` metoduna veriliyorsa sarmalanmış hâli değil kendisi gider
/// (`visitor.0`). Yoksa kendini çağıran metotta tip her turda bir `Host` büyür, derleyici bitiremez (yaml, ciborium).
fn pass_plain(ts: TokenStream, name: &str, edits: &mut Vec<Edit>) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    for i in 0..toks.len() {
        let TokenTree::Group(g) = &toks[i] else { continue };
        pass_plain(g.stream(), name, edits);
        if g.delimiter() != Delimiter::Parenthesis || i == 0 {
            continue;
        }
        let TokenTree::Ident(f) = &toks[i - 1] else { continue };
        let f = f.to_string();
        // `$yöntem(visitor)` atlanır: crate'in `V: Visitor` isteyen kendi yardımcısı olabilir.
        if !DE_METHODS.contains(&f.as_str()) {
            continue;
        }
        let args: Vec<TokenTree> = g.stream().into_iter().collect();
        if let Some([TokenTree::Ident(last)]) = split_commas(&args).last()
            && last == name
        {
            let at = last.span().byte_range().end;
            edits.push((at, at, ".0".into()));
        }
    }
}

/// `wraps`: uygulama başka bir biçimi sarıyor (`impl<D: Deserializer> Deserializer for Wrapper<D>`).
fn convert_de(m: &Method, serde: &str, wraps: bool, edits: &mut Vec<Edit>) -> bool {
    let mut hit = false;
    for (who, b) in bounds(m) {
        let Some((a, z)) = find_bound(b, "Visitor") else { continue };
        edits.push((start(&b[a]), end(&b[z]), format!("{serde}::de::Accept")));
        // `<'de` → `<'de, Self::Raw`; `Value = ..` arkada kalır. (Ömür iki token: `'` ve ad.)
        if b.get(z + 1).is_some_and(|t| is_p(t, '<')) {
            let args = split_commas(&b[z + 2..]);
            if let Some(last) = args.first().and_then(|p| p.get(1)) {
                edits.push((end(last), end(last), ", Self::Raw".into()));
            }
        }
        hit = true;
        if let Some(body) = &m.body {
            for (name, _) in arg_of(&m.args, &who) {
                if mentions(body.stream(), &name) {
                    let at = body.span_open().byte_range().end;
                    if !wraps {
                        pass_plain(body.stream(), &name, edits);
                    }
                    edits.push((at, at, format!(" #[allow(unused_imports)] use {serde}::de::Visitor as _; let {name} = {serde}::de::Host({name});")));
                }
            }
        }
    }
    hit
}

/// Crate'in kodda serde için kullanacağı ad (`serde_core` ya da `serde`, yeniden adlandırılmışsa o ad).
pub(crate) fn serde_name(manifest: &Path) -> Vec<(String, String)> {
    let doc: toml::Table = fs::read_to_string(manifest).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let mut out = vec![];
    let mut tables = vec![&doc];
    if let Some(t) = doc.get("target").and_then(|t| t.as_table()) {
        tables.extend(t.values().filter_map(|v| v.as_table()));
    }
    for t in tables {
        for (k, v) in t.get("dependencies").and_then(|d| d.as_table()).into_iter().flatten() {
            let package = v.get("package").and_then(|p| p.as_str()).unwrap_or(k);
            if package == "serde" || package == "serde_core" {
                out.push((k.replace('-', "_"), package.to_string()));
            }
        }
    }
    out
}

/// Bir dosyadaki biçim uygulamalarını bağlar. Dönüş: yeni metin ve bağlanan uygulama sayısı.
pub(crate) fn convert(text: &str, serde: &str, macros: &Macros) -> Option<(String, usize)> {
    let ts: TokenStream = text.parse().ok()?;
    let mut edits = vec![];
    let mut n = 0;
    let mut copies = vec![];
    walk(ts, serde, macros, &mut edits, &mut copies, &mut n);
    for (at, name, (from, to), own) in copies {
        edits.push((at, at, format!("\nmacro_rules! {name}__bagli {}", apply(&text[from..to], own))));
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort();
    edits.dedup();
    Some((apply(text, edits), n))
}

/// Bağlı kopyası yazılacak makro: ekleneceği yer, adı, gövdesinin yeri, gövdeye göre değişiklikler.
type Copy = (usize, String, (usize, usize), Vec<Edit>);

/// Paylaşılan makroların çağrılarını bağlı kopyaya çevirir.
fn rename_calls(ts: TokenStream, macros: &Macros, edits: &mut Vec<Edit>) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    for i in 0..toks.len() {
        if let (TokenTree::Ident(name), Some(next)) = (&toks[i], toks.get(i + 1))
            && is_p(next, '!')
            && macros.get(&name.to_string()).is_some_and(|u| u.inside != u.all)
        {
            edits.push((end(&toks[i]), end(&toks[i]), "__bagli".into()));
        }
        if let TokenTree::Group(g) = &toks[i] {
            rename_calls(g.stream(), macros, edits);
        }
    }
}

fn walk(ts: TokenStream, serde: &str, macros: &Macros, edits: &mut Vec<Edit>, copies: &mut Vec<Copy>, n: &mut usize) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    while i < toks.len() {
        if let Some((im, z)) = read_impl(&toks, i) {
            let (ser, de) = (SER.contains(&im.trait_name.as_str()), DE.contains(&im.trait_name.as_str()));
            if (ser || de)
                && let Some(raw_at) = error_type(&im.body)
            {
                *n += 1;
                let side = if ser { "ser" } else { "de" };
                edits.push((raw_at, raw_at, format!("\n    type Raw = {serde}::{side}::NoRaw<Self::Error>;")));
                let wraps = im.wraps;
                for m in methods(im.body.stream()) {
                    if ser {
                        convert_ser(&m, serde, edits)
                    } else {
                        convert_de(&m, serde, wraps, edits)
                    };
                }
                rename_calls(im.body.stream(), macros, edits);
                // Gövdenin içindeki yerel tipler (yaml'ın `CheckForTag`'i).
                for m in methods(im.body.stream()) {
                    if let Some(b) = m.body {
                        walk(b.stream(), serde, macros, edits, copies, n);
                    }
                }
                i = z + 1;
                continue;
            }
        }
        // Biçim uygulamalarının içinde çağrılan yerel makrolar: gövdeleri metot listesidir.
        if is_i(&toks[i], "macro_rules")
            && let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(g))) = (toks.get(i + 2), toks.get(i + 3))
        {
            if let Some(used) = macros.get(&name.to_string()) {
                let mut own = vec![];
                for t in g.stream() {
                    if let Some(arm) = group(&t, Delimiter::Brace) {
                        for m in methods(arm.stream()) {
                            if used.ser {
                                convert_ser(&m, serde, &mut own)
                            } else {
                                convert_de(&m, serde, false, &mut own)
                            };
                        }
                    }
                }
                if used.inside == used.all || own.is_empty() {
                    edits.extend(own);
                } else {
                    rename_calls(g.stream(), macros, &mut own);
                    let (from, to) = (g.span_open().byte_range().start, g.span_close().byte_range().end);
                    own.iter_mut().for_each(|e| (e.0, e.1) = (e.0 - from, e.1 - from));
                    copies.push((to, name.to_string(), (from, to), own));
                }
            } else {
                walk(g.stream(), serde, macros, edits, copies, n);
            }
            i += 4;
            continue;
        }
        if let TokenTree::Group(g) = &toks[i] {
            walk(g.stream(), serde, macros, edits, copies, n);
        }
        i += 1;
    }
}

/// `type Error = ..;`'un bittiği yer: serde'nin trait'i mi, ona bakılır; `type Raw` onun arkasına gelir.
fn error_type(body: &Group) -> Option<usize> {
    let toks: Vec<TokenTree> = body.stream().into_iter().collect();
    let at = (0..toks.len()).find(|&i| is_i(&toks[i], "type") && toks.get(i + 1).is_some_and(|t| is_i(t, "Error")))?;
    if (0..toks.len()).any(|i| is_i(&toks[i], "type") && toks.get(i + 1).is_some_and(|t| is_i(t, "Raw"))) {
        return None; // zaten bağlı
    }
    (at..toks.len()).find(|&i| is_p(&toks[i], ';')).map(|i| end(&toks[i]))
}

/// Bir biçim uygulamasının gövdesindeki makro çağrıları; başka makronun içindekiler de
/// (`serde_if_integer128! { impl_int!{..} }`).
fn calls_in(ts: TokenStream, ser: bool, out: &mut Macros) {
    let b: Vec<TokenTree> = ts.into_iter().collect();
    for k in 0..b.len() {
        if let (TokenTree::Ident(name), Some(next)) = (&b[k], b.get(k + 1))
            && is_p(next, '!')
        {
            let u = out.entry(name.to_string()).or_default();
            u.ser = ser;
            u.inside += 1;
        }
        if let TokenTree::Group(g) = &b[k] {
            calls_in(g.stream(), ser, out);
        }
    }
}

/// Biçim uygulamalarının gövdesinde çağrılan ve crate'te metot tanımlayan makrolar.
pub(crate) fn body_macros(ts: TokenStream, out: &mut Macros) {
    let toks: Vec<TokenTree> = ts.into_iter().collect();
    let mut i = 0;
    while i < toks.len() {
        if is_i(&toks[i], "macro_rules") {
            if let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(g))) = (toks.get(i + 2), toks.get(i + 3)) {
                let arms = g.stream().into_iter().filter_map(|t| group(&t, Delimiter::Brace).cloned());
                if arms.into_iter().any(|a| !methods(a.stream()).is_empty()) {
                    out.entry(name.to_string()).or_default().defined = true;
                }
            }
            i += 4; // kendi gövdesindeki çağrılar sayılmaz
            continue;
        }
        if let Some((im, _)) = read_impl(&toks, i) {
            let ser = SER.contains(&im.trait_name.as_str());
            if ser || DE.contains(&im.trait_name.as_str()) {
                calls_in(im.body.stream(), ser, out);
            }
        }
        if let (TokenTree::Ident(name), Some(next)) = (&toks[i], toks.get(i + 1))
            && is_p(next, '!')
        {
            out.entry(name.to_string()).or_default().all += 1;
        }
        if let TokenTree::Group(g) = &toks[i] {
            body_macros(g.stream(), out);
        }
        i += 1;
    }
}

/// Verilen klasörde (ya da `kutuphaneler`'de) döngüsü kesilmiş serde: `serde_core`, `serde`, `serde_derive` yolları.
pub(crate) fn find_serde(dir: &Path) -> Option<Vec<(String, PathBuf)>> {
    let mut out = vec![];
    for n in ["serde_core", "serde", "serde_derive"] {
        let d = dir.join(n);
        if d.join("Cargo.toml").exists() {
            out.push((n.to_string(), fs::canonicalize(d).ok()?));
        }
    }
    let core = &out.first()?.1;
    core.join("src/ser/raw.rs").exists().then_some(out)
}

/// Bağlanmış bağımlılık kopyalarının klasörü.
pub(crate) const DEPS: &str = "r2r-serde";

/// Kök `Cargo.toml`'a `[patch.crates-io]`: Rust'taki denetim de aynı serde'yle yapılır.
fn patch_manifest(root: &Path, serde: &[(String, PathBuf)]) -> Result<bool, String> {
    let f = root.join("Cargo.toml");
    let text = fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    let doc: toml::Table = text.parse().map_err(|e| format!("{}: {e}", f.display()))?;
    let old = doc.get("patch").and_then(|p| p.get("crates-io")).and_then(|p| p.as_table());
    let lines: String = serde
        .iter()
        .filter(|(n, _)| !old.is_some_and(|o| o.contains_key(n)))
        .enumerate()
        // Aynı crate'in iki sürümü: anahtar farklı, `package` aynı.
        .map(|(i, (n, d))| match serde.iter().filter(|(m, _)| m == n).count() {
            1 => format!("{n} = {{ path = {:?} }}\n", d.strip_prefix(root).unwrap_or(d).display().to_string()),
            _ => format!("{n}-{i} = {{ package = \"{n}\", path = {:?} }}\n", d.strip_prefix(root).unwrap_or(d).display().to_string()),
        })
        .collect();
    if lines.is_empty() {
        return Ok(false);
    }
    let new = match text.find("[patch.crates-io]\n") {
        Some(i) => format!("{}\n{lines}{}", text[..i + 17].trim_end(), &text[i + 18..]),
        None => format!("{}\n\n[patch.crates-io]\n{lines}", text.trim_end()),
    };
    fs::write(&f, new).map_err(|e| format!("{}: {e}", f.display()))?;
    // Paketle gelen `Cargo.lock` eski serde'yi kilitliyorsa yama kullanılmaz ("was not used in the crate graph") ve
    // bağlanan bağımlılık derlenmez (either'ın serde_json'u): yalnız yamalananlar yenilenir.
    if root.join("Cargo.lock").exists() {
        for (n, _) in serde {
            for offline in [&["--offline"][..], &[]] {
                let ok = std::process::Command::new(std::env::var("RUST2RATTLE_CARGO").unwrap_or_else(|_| "cargo".into()))
                    .args(["update", "-q", "-p", n])
                    .args(offline)
                    .current_dir(root)
                    .stderr(std::process::Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success());
                if ok {
                    break;
                }
            }
        }
    }
    Ok(true)
}

/// Kök dışından gelen (crates.io) ve kendi biçimini yazan bağımlılıklar: `r2r-serde/` altına kopyalanır (`target` silinince
/// proje bozulmasın diye onun dışında), bağlanır. Dönüş: adı, yeri, yeni mi.
/// Rust'taki denetim içindir; Rattle tarafında `kutuphaneler`'deki çevrilmiş hâlleri kullanılır.
fn vendor_deps(root: &Path) -> Result<Vec<(String, PathBuf, bool)>, String> {
    let out = std::process::Command::new("cargo").args(["metadata", "--format-version=1"]).current_dir(root).output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).lines().take(6).collect::<Vec<_>>().join(" "));
    }
    let meta: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    let mut done = vec![];
    for p in meta["packages"].as_array().into_iter().flatten() {
        let (Some(name), Some(manifest)) = (p["name"].as_str(), p["manifest_path"].as_str()) else { continue };
        if p["source"].is_null() || ["serde", "serde_core", "serde_derive"].contains(&name) || name.starts_with("serde_derive") {
            continue;
        }
        let from = Path::new(manifest).parent().unwrap_or(root);
        if serde_name(Path::new(manifest)).is_empty() || !writes_format(from) {
            continue;
        }
        let to = root.join(DEPS).join(format!("{name}-{}", p["version"].as_str().unwrap_or("0")));
        // Yarım kalmış klasör (yalnız `Cargo.lock`: `git clean` yok sayılanı silmez) hazır sayılmaz.
        let new = !to.join("Cargo.toml").exists();
        if new {
            copy_dir(from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
            let m = to.join("Cargo.toml");
            let text = fs::read_to_string(&m).unwrap_or_default();
            if !text.contains("[workspace]") {
                fs::write(&m, format!("{text}\n[workspace]\n")).map_err(|e| e.to_string())?;
            }
            connect(&to, &HashSet::new());
        }
        done.push((name.to_string(), to, new));
    }
    Ok(done)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)?.flatten() {
        let (p, n) = (e.path(), e.file_name());
        if p.is_dir() {
            if n != "target" && n != ".git" {
                copy_dir(&p, &to.join(n))?;
            }
        } else if n != ".cargo-ok" && n != ".cargo_vcs_info.json" {
            fs::copy(&p, to.join(n))?;
        }
    }
    Ok(())
}

fn writes_format(dir: &Path) -> bool {
    let mut files = Vec::new();
    rust_files_all(&dir.join("src"), &HashSet::new(), &mut files);
    files.iter().any(|f| fs::read_to_string(f).is_ok_and(|t| convert(&t, "serde", &HashMap::new()).is_some()))
}

/// Dosyanın kullandığı ad; ikisi de varsa `serde_core` diyen dosyada o.
pub(crate) fn serde_in(names: &[(String, String)], text: &str) -> String {
    let name = names.iter().find(|(k, _)| k != "serde" && text.contains(&format!("{k}::"))).or_else(|| names.iter().find(|(_, p)| p == "serde")).unwrap_or(&names[0]);
    format!("::{}", name.0)
}

/// Bir crate'in biçim uygulamalarını bağlar; bağlanan sayı.
fn connect(dir: &Path, others: &HashSet<PathBuf>) -> usize {
    let names = serde_name(&dir.join("Cargo.toml"));
    if names.is_empty() {
        return 0;
    }
    let mut files = Vec::new();
    for d in ["src", "tests", "examples", "benches"] {
        rust_files_all(&dir.join(d), others, &mut files);
    }
    let texts: Vec<(PathBuf, String)> = files.iter().filter_map(|f| fs::read_to_string(f).ok().map(|t| (f.clone(), t))).collect();
    let mut macros = HashMap::new();
    for (_, t) in &texts {
        if let Ok(ts) = t.parse::<TokenStream>() {
            body_macros(ts, &mut macros);
        }
    }
    macros.retain(|_, u: &mut Used| u.inside > 0 && u.defined);
    let mut n = 0;
    for (f, t) in &texts {
        if let Some((new, k)) = convert(t, &serde_in(&names, t), &macros)
            && fs::write(f, new).is_ok()
        {
            n += k;
        }
    }
    // 2015 sürümünde `::core::` ancak kökte tanıtılırsa çözülür (bincode).
    let doc: toml::Table = fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
    let edition = doc.get("package").and_then(|p| p.get("edition")).and_then(|e| e.as_str()).unwrap_or("2015");
    let lib = dir.join("src/lib.rs");
    if n > 0
        && edition == "2015"
        && let Ok(t) = fs::read_to_string(&lib)
        && !t.contains("extern crate core")
    {
        fs::write(&lib, format!("{}\n\n#[doc(hidden)]\n#[allow(unused_extern_crates)]\nextern crate core;\n", t.trim_end())).ok();
    }
    n
}

/// serde yalnız test bağımlılıklarında geçiyorsa (winnow) projede bağlanacak biçim yok. Bilinmiyorsa geçiyor sayılır.
fn uses_serde(root: &Path) -> bool {
    std::process::Command::new("cargo")
        .args(["tree", "--workspace", "-e", "normal,build", "--all-features", "--prefix", "none"])
        .current_dir(root)
        .output()
        .map_or(true, |o| !o.status.success() || String::from_utf8_lossy(&o.stdout).lines().any(|l| l.starts_with("serde ") || l.starts_with("serde_core ")))
}

/// Kökteki bütün crate'leri bağlar. `serde`: kesilmiş serde'nin klasörü.
pub(crate) fn run(root: &Path, serde: &Path) -> Vec<String> {
    let Some(mut found) = find_serde(serde) else {
        return vec![format!("serde bağlanmadı: `{}` altında döngüsü kesilmiş serde yok", serde.display())];
    };
    if !uses_serde(root) {
        return vec![];
    }
    let mut crates = Vec::new();
    find_crates(root, &mut crates);
    let dirs: HashSet<PathBuf> = crates.iter().map(|c| c.dir.clone()).collect();
    let mut out = vec![];
    let mut fresh = vec![];
    match vendor_deps(root) {
        Ok(deps) => {
            if !deps.is_empty() {
                let names: Vec<&str> = deps.iter().map(|(n, ..)| n.as_str()).collect();
                out.push(format!("kendi serde biçimini yazan bağımlılıklar da bağlandı: {}", names.join(", ")));
            }
            found.extend(deps.iter().map(|(n, d, _)| (n.clone(), d.clone())));
            fresh = deps.into_iter().filter(|d| d.2).collect();
        }
        Err(e) => out.push(format!("bağımlılıklar serde için taranamadı: {e}")),
    }
    if let Err(e) = patch_manifest(root, &found) {
        return vec![format!("serde bağlanmadı: {e}")];
    }
    for (name, dir, _) in &fresh {
        let doc: toml::Table = fs::read_to_string(dir.join("Cargo.toml")).ok().and_then(|t| t.parse().ok()).unwrap_or_default();
        let version = doc.get("package").and_then(|p| p.get("version")).and_then(|v| v.as_str()).unwrap_or_default().to_string();
        let names = serde_name(&dir.join("Cargo.toml"));
        out.push(format!("bağımlılık `{name}`:"));
        for line in crate::duz::run(root, dir, &format!("{name}@{version}"), &HashSet::new(), &|t| serde_in(&names, t)) {
            out.push(format!("  - {line}"));
        }
    }
    for c in crates.iter().filter(|c| !c.name.starts_with("serde_core") && !c.name.starts_with("serde_derive") && c.name != "serde") {
        let n = connect(&c.dir, &dirs);
        if n > 0 {
            out.push(format!("`{}`: kendi serde biçimini yazıyor; {n} uygulama döngüsü kesilmiş serde'ye bağlandı", c.name));
            let names = serde_name(&c.dir.join("Cargo.toml"));
            for line in crate::duz::run(root, &c.dir, &c.pkg, &dirs, &|t| serde_in(&names, t)) {
                out.push(format!("  - {line}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conv(t: &str) -> String {
        let mut m = HashMap::new();
        body_macros(t.parse().unwrap(), &mut m);
        convert(t, "::serde", &m).unwrap().0
    }

    #[test]
    fn writer() {
        let t = conv(
            "impl<'a> ser::Serializer for &'a mut S { type Ok = (); type Error = E; fn serialize_some<T: ?Sized + ser::Serialize>(self, value: &T) -> R { value.serialize(self) } fn collect_seq<I>(self, iter: I) -> R where I: IntoIterator, <I as IntoIterator>::Item: Serialize, { go(iter) } }",
        );
        assert!(t.contains("T: ?Sized + ::serde::ser::Emit<Self::Raw>>(self, value: &T) -> R { #[allow(unused_imports)] use ::serde::ser::Serialize as _; let value = &::serde::ser::ByRef(value); value.serialize(self) }"), "{t}");
        assert!(t.contains("type Raw = ::serde::ser::NoRaw<Self::Error>;"), "{t}");
        assert!(t.contains("::serde::ser::ByValue(it)"), "{t}");
    }

    #[test]
    fn reader_and_macro() {
        let t = conv(
            "macro_rules! f { ($m:ident) => { fn $m<V>(self, visitor: V) -> R<V::Value> where V: de::Visitor<'de> { self.go(visitor); D.deserialize_u8(1, visitor) } } } impl<'de> Deserializer<'de> for D { type Error = E; f!(deserialize_u8); fn deserialize_any<V: Visitor<'de>>(self, _visitor: V) -> R<V::Value> { x() } }",
        );
        assert!(t.contains("where V: ::serde::de::Accept<'de, Self::Raw> { #[allow(unused_imports)] use ::serde::de::Visitor as _; let visitor = ::serde::de::Host(visitor); self.go(visitor); D.deserialize_u8(1, visitor.0) }"), "{t}");
        assert!(t.contains("deserialize_any<V: ::serde::de::Accept<'de, Self::Raw>>(self, _visitor: V) -> R<V::Value> { x() }"), "{t}");
    }

    #[test]
    fn others_stay() {
        assert!(convert("impl Serialize for A { fn serialize<S: Serializer>(&self, s: S) -> R { s.x() } } fn g<T: Serialize>(t: &T) {}", "::serde", &HashMap::new()).is_none());
    }
}
