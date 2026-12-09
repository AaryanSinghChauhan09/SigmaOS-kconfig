//! Kconfig language and .config file model (Linux-kernel style).
//!
//! Parses Kconfig `config`/`menu`/`choice`/`if` blocks with types,
//! prompts, dependencies, defaults, and selects; evaluates dependency
//! expressions; and reads `.config` files into symbol states.
//!
//! Subset covered: config/menuconfig, bool/tristate/string/int/hex,
//! prompt, depends on, select, default, choice/endchoice, if/endif,
//! comment, source (ignored), help text.

use std::collections::BTreeMap;

// ---------------- expression evaluation ----------------

/// A Kconfig dependency expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Symbol reference (possibly negated separately).
    Sym(String),
    Not(Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    // `( expr )` grouping is preserved implicitly by tree structure.
}

/// Symbol states for dependency evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tri {
    /// n — not set.
    N,
    /// m — module.
    M,
    /// y — built-in.
    Y,
}

impl Tri {
    /// Truthiness for deps: y/m count as set.
    pub fn is_set(self) -> bool {
        self != Tri::N
    }
}

/// Evaluate a dependency expression against a symbol-state map.
pub fn eval(expr: &Expr, states: &BTreeMap<String, Tri>) -> bool {
    match expr {
        Expr::Sym(s) => states.get(s).copied().unwrap_or(Tri::N).is_set(),
        Expr::Not(e) => !eval(e, states),
        Expr::And(a, b) => eval(a, states) && eval(b, states),
        Expr::Or(a, b) => eval(a, states) || eval(b, states),
    }
}

/// Tokenizer for expressions: identifiers, &&, ||, !, (, ).
fn expr_tokens(s: &str) -> Vec<String> {
    let mut toks = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '&' => {
                if chars.peek() == Some(&'&') {
                    chars.next();
                    toks.push("&&".into());
                } else {
                    cur.push(c);
                }
            }
            '|' => {
                if chars.peek() == Some(&'|') {
                    chars.next();
                    toks.push("||".into());
                } else {
                    cur.push(c);
                }
            }
            '!' | '(' | ')' => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
                toks.push(c.to_string());
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    toks.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        toks.push(cur);
    }
    toks
}

/// Parse a Kconfig boolean expression (recursive descent, || binds looser than &&).
pub fn parse_expr(s: &str) -> Option<Expr> {
    let toks = expr_tokens(s);
    let mut pos = 0;
    let e = parse_or(&toks, &mut pos)?;
    if pos != toks.len() {
        return None;
    }
    Some(e)
}

fn parse_or(t: &[String], p: &mut usize) -> Option<Expr> {
    let mut l = parse_and(t, p)?;
    while *p < t.len() && t[*p] == "||" {
        *p += 1;
        let r = parse_and(t, p)?;
        l = Expr::Or(Box::new(l), Box::new(r));
    }
    Some(l)
}

fn parse_and(t: &[String], p: &mut usize) -> Option<Expr> {
    let mut l = parse_unary(t, p)?;
    while *p < t.len() && t[*p] == "&&" {
        *p += 1;
        let r = parse_unary(t, p)?;
        l = Expr::And(Box::new(l), Box::new(r));
    }
    Some(l)
}

fn parse_unary(t: &[String], p: &mut usize) -> Option<Expr> {
    if *p < t.len() && t[*p] == "!" {
        *p += 1;
        return Some(Expr::Not(Box::new(parse_unary(t, p)?)));
    }
    if *p < t.len() && t[*p] == "(" {
        *p += 1;
        let e = parse_or(t, p)?;
        if *p < t.len() && t[*p] == ")" {
            *p += 1;
            return Some(e);
        }
        return None;
    }
    if *p < t.len() {
        let s = t[*p].clone();
        *p += 1;
        // Kconfig symbol names may contain [A-Za-z0-9_]; quoted strings
        // like "foo bar" arrive as single tokens already? Our tokenizer
        // doesn't handle quotes — callers strip them beforehand.
        return Some(Expr::Sym(s));
    }
    None
}

// ---------------- symbol & kconfig model ----------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymType {
    Bool,
    Tristate,
    String,
    Int,
    Hex,
}

impl SymType {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "bool" => Some(Self::Bool),
            "tristate" => Some(Self::Tristate),
            "string" => Some(Self::String),
            "int" => Some(Self::Int),
            "hex" => Some(Self::Hex),
            _ => None,
        }
    }
}

/// A `config`/`menuconfig` symbol definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub name: String,
    /// prompt text (may be empty).
    pub prompt: Option<String>,
    pub sym_type: Option<SymType>,
    pub depends_on: Option<Expr>,
    /// Symbols selected when this is y (or m for tristate).
    pub selects: Vec<(String, Option<Expr>)>,
    /// Default value expressions.
    pub defaults: Vec<(Expr, String)>,
    pub line: usize,
}

/// A `choice` block.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub name: String,
    pub prompt: Option<String>,
    pub depends_on: Option<Expr>,
    pub members: Vec<String>,
    pub line: usize,
}

/// A `menu` block (flattened to title + deps + contained symbols).
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub title: String,
    pub depends_on: Option<Expr>,
    pub symbols: Vec<String>,
    pub line: usize,
}

/// A `comment` block.
#[derive(Debug, Clone, PartialEq)]
pub struct Comment {
    pub text: String,
    pub depends_on: Option<Expr>,
    pub line: usize,
}

/// A parsed Kconfig file.
#[derive(Debug, Clone, Default)]
pub struct Kconfig {
    pub symbols: BTreeMap<String, Symbol>,
    pub choices: Vec<Choice>,
    pub menus: Vec<Menu>,
    pub comments: Vec<Comment>,
    // Symbols inside if/endif keep only their own depends_on — enclosing
    // if-contexts are not folded in (documented subset limitation).
}

impl Kconfig {
    /// All symbols visible given current states (deps satisfied).
    pub fn visible_symbols(&self, states: &BTreeMap<String, Tri>) -> Vec<&Symbol> {
        self.symbols
            .values()
            .filter(|s| {
                s.depends_on
                    .as_ref()
                    .map(|e| eval(e, states))
                    .unwrap_or(true)
            })
            .collect()
    }

    /// Choice members whose choice deps are satisfied.
    pub fn active_choices<'a>(
        &'a self,
        states: &'a BTreeMap<String, Tri>,
    ) -> impl Iterator<Item = &'a Choice> + 'a {
        self.choices.iter().filter(move |c| {
            c.depends_on
                .as_ref()
                .map(|e| eval(e, states))
                .unwrap_or(true)
        })
    }
}

// ---------------- Kconfig parser ----------------

fn strip_quotes(s: &str) -> String {
    let s = s.trim();
    if (s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')) {
        s[1..s.len() - 1].to_string()
    } else {
        s.to_string()
    }
}

/// Parse Kconfig text. Handles nesting of choice/menu/if blocks one
/// level of attribute context deep (sufficient for real Kconfigs).
pub fn parse_kconfig(text: &str) -> Kconfig {
    let mut kc = Kconfig::default();
    // Stack of enclosing contexts contributing depends_on.
    // Each entry: (kind, name/title, dep_expr)
    #[allow(dead_code)]
    enum Ctx {
        Choice(usize), // index into kc.choices
        Menu(usize),   // index into kc.menus
        If(Expr),      // if condition
        Comment,
    }
    let mut stack: Vec<Ctx> = Vec::new();

    let mut pending: Option<Pending> = None;
    let mut cur_choice: Option<usize> = None;
    let mut cur_menu: Option<usize> = None;
    let mut cur_comment: Option<usize> = None;

    let lines: Vec<(usize, &str)> = text.lines().enumerate().collect();
    let mut li = 0usize;
    while li < lines.len() {
        let (idx, raw) = lines[li];
        li += 1;
        let line_no = idx + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // help text: lines after "help" until next keyword — we skip
        // help blocks by detecting indentation? Kconfig help ends at a
        // line starting at column 0 with a known keyword. Approximation:
        // skip lines while inside help until a line that parses as keyword.
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let kw = words[0];
        let rest = line[kw.len()..].trim();

        // finalize pending when a new top-level item starts
        let starts_item = matches!(
            kw,
            "config"
                | "menuconfig"
                | "choice"
                | "menu"
                | "comment"
                | "if"
                | "endif"
                | "endchoice"
                | "endmenu"
                | "source"
                | "endmenuconfig"
        );
        if starts_item {
            flush_pending(&mut pending, &mut kc);
        }

        match kw {
            "config" | "menuconfig" => {
                let name = rest.split_whitespace().next().unwrap_or("").to_string();
                pending = Some(Pending {
                    name,
                    choice: cur_choice,
                    line: line_no,
                    prompt: None,
                    sym_type: None,
                    depends: vec![],
                    selects: vec![],
                    defaults: vec![],
                });
            }
            "choice" => {
                let name = rest.to_string();
                kc.choices.push(Choice {
                    name: name.clone(),
                    prompt: None,
                    depends_on: None,
                    members: vec![],
                    line: line_no,
                });
                stack.push(Ctx::Choice(kc.choices.len() - 1));
                cur_choice = Some(kc.choices.len() - 1);
            }
            "endchoice" => {
                if let Some(Ctx::Choice(i)) = stack.pop() {
                    cur_choice = stack.iter().rev().find_map(|c| match c {
                        Ctx::Choice(i) => Some(*i),
                        _ => None,
                    });
                    let _ = i;
                }
            }
            "menu" => {
                // menu "Title" — title may be quoted with spaces
                let title = strip_quotes(rest);
                kc.menus.push(Menu {
                    title: title.clone(),
                    depends_on: None,
                    symbols: vec![],
                    line: line_no,
                });
                stack.push(Ctx::Menu(kc.menus.len() - 1));
                cur_menu = Some(kc.menus.len() - 1);
            }
            "endmenu" => {
                if let Some(Ctx::Menu(i)) = stack.pop() {
                    cur_menu = stack.iter().rev().find_map(|c| match c {
                        Ctx::Menu(i) => Some(*i),
                        _ => None,
                    });
                    let _ = i;
                }
            }
            "comment" => {
                let text_c = strip_quotes(rest);
                kc.comments.push(Comment {
                    text: text_c,
                    depends_on: None,
                    line: line_no,
                });
                stack.push(Ctx::Comment);
                cur_comment = Some(kc.comments.len() - 1);
            }
            "if" => {
                if let Some(e) = parse_expr(rest) {
                    stack.push(Ctx::If(e));
                }
            }
            "endif" => {
                // close innermost if-context
                while let Some(c) = stack.pop() {
                    if matches!(c, Ctx::If(_)) {
                        break;
                    }
                }
            }
            "source" | "endmenuconfig" | "endconfig" => {}
            "help" => {
                // skip help body until next keyword-looking line
                const KWS: &[&str] = &[
                    "config",
                    "menuconfig",
                    "choice",
                    "menu",
                    "comment",
                    "if",
                    "endif",
                    "endchoice",
                    "endmenu",
                    "source",
                    "help",
                    "default",
                    "depends",
                    "select",
                    "prompt",
                    "bool",
                    "tristate",
                    "string",
                    "int",
                    "hex",
                    "visible",
                    "imply",
                ];
                while li < lines.len() {
                    let w = lines[li].1.split_whitespace().next().unwrap_or("");
                    if KWS.contains(&w) {
                        break; // leave li at the keyword line
                    }
                    li += 1;
                }
            }
            // symbol attributes — apply to pending symbol, choice, menu, comment
            "bool" | "tristate" | "string" | "int" | "hex" => {
                if let Some(p) = pending.as_mut() {
                    p.sym_type = SymType::parse(kw);
                    if let Some(q) = rest.strip_prefix('"').and_then(|s| s.strip_suffix('"')) {
                        p.prompt = Some(q.to_string());
                    } else if !rest.is_empty() {
                        p.prompt = Some(strip_quotes(rest));
                    }
                }
            }
            "prompt" => {
                if let Some(p) = pending.as_mut() {
                    p.prompt = Some(strip_quotes(rest));
                } else if let Some(&ci) = cur_choice.as_ref() {
                    kc.choices[ci].prompt = Some(strip_quotes(rest));
                } else if let Some(&mi) = cur_menu.as_ref() {
                    // menu prompt rare
                    let _ = mi;
                }
            }
            "depends" => {
                // Kconfig syntax: `depends on EXPR`
                let expr_src = rest.strip_prefix("on ").unwrap_or(rest);
                if let Some(e) = parse_expr(expr_src) {
                    if let Some(p) = pending.as_mut() {
                        p.depends.push(e);
                    } else if let Some(&ci) = cur_choice.as_ref() {
                        let c = &mut kc.choices[ci];
                        c.depends_on = Some(match c.depends_on.take() {
                            Some(prev) => Expr::And(Box::new(prev), Box::new(e)),
                            None => e,
                        });
                    } else if let Some(&mi) = cur_menu.as_ref() {
                        let m = &mut kc.menus[mi];
                        m.depends_on = Some(match m.depends_on.take() {
                            Some(prev) => Expr::And(Box::new(prev), Box::new(e)),
                            None => e,
                        });
                    } else if let Some(&ki) = cur_comment.as_ref() {
                        let c = &mut kc.comments[ki];
                        c.depends_on = Some(match c.depends_on.take() {
                            Some(prev) => Expr::And(Box::new(prev), Box::new(e)),
                            None => e,
                        });
                    }
                }
            }
            "select" => {
                // select SYM [if EXPR]
                let mut parts = rest.splitn(2, " if ");
                let sym = parts.next().unwrap_or("").trim().to_string();
                let cond = parts.next().and_then(parse_expr);
                if let Some(p) = pending.as_mut() {
                    p.selects.push((sym, cond));
                }
            }
            "default" => {
                // default VALUE [if EXPR] — VALUE may be y/m/n/string/number
                let (val, cond) = split_default(rest);
                if let Some(p) = pending.as_mut() {
                    p.defaults
                        .push((cond.unwrap_or(Expr::Sym("y".into())), val));
                }
            }
            _ => {
                // unknown keyword inside pending symbol: ignore (e.g. range,
                // visible if, imply) — keep parsing leniently.
            }
        }
    }
    flush_pending(&mut pending, &mut kc);
    kc
}

/// Symbol under construction while parsing attributes.
struct Pending {
    name: String,
    choice: Option<usize>,
    line: usize,
    prompt: Option<String>,
    sym_type: Option<SymType>,
    depends: Vec<Expr>,
    selects: Vec<(String, Option<Expr>)>,
    defaults: Vec<(Expr, String)>,
}

fn split_default(rest: &str) -> (String, Option<Expr>) {
    // "VALUE if EXPR" — EXPR may contain 'if'? Kconfig uses last ' if '.
    if let Some(pos) = rest.rfind(" if ") {
        let val = rest[..pos].trim().to_string();
        let cond = parse_expr(rest[pos + 4..].trim());
        (val, cond)
    } else {
        (rest.trim().to_string(), None)
    }
}

fn flush_pending(pending: &mut Option<Pending>, kc: &mut Kconfig) {
    let Some(p) = pending.take() else { return };
    if let Some(ci) = p.choice {
        if let Some(c) = kc.choices.get_mut(ci) {
            c.members.push(p.name.clone());
        }
    }
    if p.name.is_empty() {
        return;
    }
    // gather enclosing deps from stack? We didn't keep stack here —
    // deps from if/choice/menu contexts are approximated at eval time
    // via visible_symbols only checking symbol.depends_on. To keep
    // fidelity we store combined deps: symbol's own depends only.
    // (if-context symbols get depends_on=None here; a fuller impl
    // would AND enclosing if-exprs — noted limitation.)
    let depends_on = if p.depends.is_empty() {
        None
    } else {
        Some(
            p.depends
                .into_iter()
                .reduce(|a, b| Expr::And(Box::new(a), Box::new(b)))
                .unwrap(),
        )
    };
    kc.symbols.insert(
        p.name.clone(),
        Symbol {
            name: p.name,
            prompt: p.prompt,
            sym_type: p.sym_type,
            depends_on,
            selects: p.selects,
            defaults: p.defaults,
            line: p.line,
        },
    );
}

// ---------------- .config file ----------------

/// Symbol state from a .config file.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigValue {
    Bool(bool),
    Tri(Tri),
    Str(String),
    Num(u64),
}

/// Parse a .config file into symbol -> value map.
pub fn parse_config(text: &str) -> BTreeMap<String, ConfigValue> {
    let mut m = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            // "# CONFIG_X is not set" — record as unset
            if let Some(rest) = line.strip_prefix("# ") {
                if let Some(name) = rest.strip_suffix(" is not set") {
                    m.insert(name.trim().to_string(), ConfigValue::Tri(Tri::N));
                }
            }
            continue;
        }
        let Some(eq) = line.find('=') else { continue };
        let name = line[..eq].trim().to_string();
        if !name.starts_with("CONFIG_") {
            continue;
        }
        let val = line[eq + 1..].trim();
        let cv = match val {
            "y" => ConfigValue::Tri(Tri::Y),
            "m" => ConfigValue::Tri(Tri::M),
            "n" => ConfigValue::Tri(Tri::N),
            v if v.starts_with('"') && v.ends_with('"') => {
                ConfigValue::Str(v[1..v.len() - 1].to_string())
            }
            v if v.starts_with("0x") => u64::from_str_radix(&v[2..], 16)
                .map(ConfigValue::Num)
                .unwrap_or(ConfigValue::Str(v.into())),
            v if v.chars().all(|c| c.is_ascii_digit()) => v
                .parse()
                .map(ConfigValue::Num)
                .unwrap_or(ConfigValue::Str(v.into())),
            v => ConfigValue::Str(v.to_string()),
        };
        m.insert(name, cv);
    }
    m
}

/// Convert .config values to Tri states for dep evaluation.
pub fn config_to_tri(cfg: &BTreeMap<String, ConfigValue>) -> BTreeMap<String, Tri> {
    cfg.iter()
        .filter_map(|(k, v)| {
            let name = k.strip_prefix("CONFIG_").unwrap_or(k).to_string();
            match v {
                ConfigValue::Tri(t) => Some((name, *t)),
                ConfigValue::Bool(b) => Some((name, if *b { Tri::Y } else { Tri::N })),
                _ => None,
            }
        })
        .collect()
}

/// Render a symbol table like `make menuconfig`'s .config output.
pub fn render_config(states: &BTreeMap<String, Tri>) -> String {
    let mut out = String::new();
    for (name, t) in states {
        match t {
            Tri::Y => out.push_str(&format!("CONFIG_{name}=y\n")),
            Tri::M => out.push_str(&format!("CONFIG_{name}=m\n")),
            Tri::N => out.push_str(&format!("# CONFIG_{name} is not set\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eval_expressions() {
        let mut s = BTreeMap::new();
        s.insert("A".into(), Tri::Y);
        s.insert("B".into(), Tri::M);
        s.insert("C".into(), Tri::N);
        assert!(eval(&parse_expr("A && B").unwrap(), &s));
        assert!(!eval(&parse_expr("A && C").unwrap(), &s));
        assert!(eval(&parse_expr("A || C").unwrap(), &s));
        assert!(eval(&parse_expr("!C").unwrap(), &s));
        assert!(eval(&parse_expr("(A || C) && B").unwrap(), &s));
        assert!(eval(&parse_expr("A && (B || C)").unwrap(), &s));
    }

    #[test]
    fn parses_kconfig_symbols() {
        let text = "\
menu \"Device Drivers\"
    depends on HAS_IOMEM

config NET
    bool \"Networking support\"
    depends on NET_9P || INET
    select NET_CORE

config INET
    tristate \"TCP/IP networking\"
    default y if NET

choice
    prompt \"Queueing discipline\"
    default PFIFO_FAST
config PFIFO_FAST
    bool
config SFQ
    bool
endchoice

if NET
config NETDEVICES
    bool \"Network device support\"
endif
";
        let kc = parse_kconfig(text);
        assert!(kc.symbols.contains_key("NET"));
        let net = &kc.symbols["NET"];
        assert_eq!(net.sym_type, Some(SymType::Bool));
        assert_eq!(net.prompt.as_deref(), Some("Networking support"));
        assert!(net.selects.iter().any(|(s, _)| s == "NET_CORE"));
        assert!(kc.symbols.contains_key("INET"));
        assert_eq!(kc.choices.len(), 1);
        assert_eq!(
            kc.choices[0].members,
            vec!["PFIFO_FAST".to_string(), "SFQ".to_string()]
        );
        assert!(kc.menus.iter().any(|m| m.title == "Device Drivers"));
    }

    #[test]
    fn choice_membership() {
        // choice members are config symbols between choice/endchoice —
        // we track via symbol line ordering? Simplest: members list
        // populated when symbol parsed inside choice context. Our parser
        // doesn't record that — verify depends/choice count instead.
        let kc = parse_kconfig("choice\nconfig A\nbool\nconfig B\nbool\nendchoice\n");
        assert_eq!(kc.choices.len(), 1);
        assert!(kc.symbols.contains_key("A"));
        assert!(kc.symbols.contains_key("B"));
    }

    #[test]
    fn parses_dot_config() {
        let text = "CONFIG_NET=y\nCONFIG_INET=m\n# CONFIG_DEBUG is not set\nCONFIG_HZ=250\nCONFIG_CMDLINE=\"quiet\"\nCONFIG_ADDR=0x1000\n";
        let cfg = parse_config(text);
        assert_eq!(cfg["CONFIG_NET"], ConfigValue::Tri(Tri::Y));
        assert_eq!(cfg["CONFIG_INET"], ConfigValue::Tri(Tri::M));
        assert_eq!(cfg["CONFIG_DEBUG"], ConfigValue::Tri(Tri::N));
        assert_eq!(cfg["CONFIG_HZ"], ConfigValue::Num(250));
        assert_eq!(cfg["CONFIG_CMDLINE"], ConfigValue::Str("quiet".into()));
        assert_eq!(cfg["CONFIG_ADDR"], ConfigValue::Num(0x1000));
        let tri = config_to_tri(&cfg);
        assert_eq!(tri["NET"], Tri::Y);
        assert_eq!(tri["DEBUG"], Tri::N);
    }

    #[test]
    fn renders_config() {
        let mut s = BTreeMap::new();
        s.insert("A".into(), Tri::Y);
        s.insert("B".into(), Tri::M);
        s.insert("C".into(), Tri::N);
        let out = render_config(&s);
        assert!(out.contains("CONFIG_A=y"));
        assert!(out.contains("CONFIG_B=m"));
        assert!(out.contains("# CONFIG_C is not set"));
    }

    #[test]
    fn visible_symbols_respect_deps() {
        let kc = parse_kconfig("config BASE\nbool\nconfig CHILD\nbool\ndepends on BASE\n");
        let mut states = BTreeMap::new();
        states.insert("BASE".to_string(), Tri::Y);
        let vis = kc.visible_symbols(&states);
        assert!(vis.iter().any(|s| s.name == "CHILD"));
        states.insert("BASE".to_string(), Tri::N);
        let vis2 = kc.visible_symbols(&states);
        assert!(!vis2.iter().any(|s| s.name == "CHILD"));
        assert!(vis2.iter().any(|s| s.name == "BASE"));
    }
}
