//! Lexer + parser of the .ftex language: one assignment per line (or separated by `;`),
//! `#` comments, headers `size N [tile]`, `aa N`, `scale X`, `bump X`.
use std::fmt;

#[derive(Debug, Clone)]
pub struct Error {
    pub line: usize,
    pub msg: String,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: {}", self.line, self.msg)
        } else {
            write!(f, "{}", self.msg)
        }
    }
}
impl std::error::Error for Error {}

pub fn err<T>(line: usize, msg: impl Into<String>) -> Result<T, Error> {
    Err(Error {
        line,
        msg: msg.into(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Lt,
    Gt,
    Le,
    Ge,
}

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f32),
    /// Colour literal (`#c0392b`), sRGB 0..1 like rgb().
    Col([f32; 3]),
    /// String literal (`"17"`), usable in text().
    Str(String),
    Var(String),
    Bin(Op, Box<Expr>, Box<Expr>),
    Neg(Box<Expr>),
    Call(String, Vec<Expr>, Vec<(String, Expr)>),
    Field(Box<Expr>, String),
    /// Integer range `a..b` (b excluded), 2nd argument of the sum/prod/min/max reductions.
    Range(Box<Expr>, Box<Expr>),
    /// Record `{a, b=expr}` (`a` alone = `a=a`): what a block `def` returns, read as `.a`.
    Rec(Vec<(String, Expr)>),
}

/// User function `def name(a, b=1) = expr`, expanded at each call. A block def
/// (`def name(a) =` alone on its line) holds local assignments up to `return expr`.
#[derive(Debug, Clone)]
pub struct Def {
    pub line: usize,
    pub name: String,
    /// Parameters (name, default value).
    pub params: Vec<(String, Option<Expr>)>,
    /// Local assignments of a block def (line, name, value), in order.
    pub locals: Vec<(usize, String, Expr)>,
    pub body: Expr,
    /// Number of statements before it: visible from `stmts[at]` on.
    pub at: usize,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub line: usize,
    pub name: String,
    pub expr: Expr,
    /// Created by a `param` line: the only statement of that name `--set` overrides.
    pub param: bool,
}

/// Value of a `param` (default, or override from `--set` / `mat()`).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Num(f32),
    Color([f32; 3]),
    Str(String),
}

impl Value {
    /// Text of the value (hex for a colour), for display.
    pub fn text(&self) -> String {
        match self {
            Value::Num(v) => format!("{v}"),
            Value::Color(c) => {
                let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                format!("#{:02x}{:02x}{:02x}", q(c[0]), q(c[1]), q(c[2]))
            }
            Value::Str(s) => s.clone(),
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Value::Num(_) => "num",
            Value::Color(_) => "color",
            Value::Str(_) => "str",
        }
    }
    /// Converts an override to the type of the param (`self` = default value).
    /// Text becomes a number or a colour depending on the param; a number becomes integer text.
    pub fn coerce(&self, v: &Value) -> Result<Value, String> {
        match (self, v) {
            (Value::Num(_), Value::Num(_))
            | (Value::Color(_), Value::Color(_))
            | (Value::Str(_), Value::Str(_)) => Ok(v.clone()),
            (Value::Num(_), Value::Str(s)) => s
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|x| x.is_finite())
                .map(Value::Num)
                .ok_or(format!("expected a number, got '{s}'")),
            (Value::Color(_), Value::Str(s)) => parse_color(s).map(Value::Color).ok_or(format!(
                "expected a colour (#rrggbb, rgb(r,g,b) or {}), got '{s}'",
                COLORS[..9]
                    .iter()
                    .map(|c| c.0)
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
            (Value::Color(_), Value::Num(x)) => Ok(Value::Color([*x; 3])),
            (Value::Str(_), Value::Num(x)) => Ok(Value::Str(if x.fract() == 0.0 {
                format!("{}", *x as i64)
            } else {
                format!("{x}")
            })),
            (Value::Str(_), Value::Color(_)) => Ok(Value::Str(v.text())),
            (Value::Num(_), Value::Color(_)) => Err("expected a number, got a colour".into()),
        }
    }
}

/// Named colours (sRGB 0..1): the 9 English names first, then their French aliases
/// (still accepted). A variable of the same name wins.
pub const COLORS: &[(&str, [f32; 3])] = &[
    ("red", [0.78, 0.07, 0.1]),
    ("black", [0.0, 0.0, 0.0]),
    ("white", [1.0, 1.0, 1.0]),
    ("green", [0.05, 0.48, 0.18]),
    ("blue", [0.1, 0.3, 0.75]),
    ("yellow", [0.95, 0.8, 0.1]),
    ("orange", [0.93, 0.5, 0.1]),
    ("gold", [0.83, 0.66, 0.22]),
    ("gray", [0.5, 0.5, 0.5]),
    ("rouge", [0.78, 0.07, 0.1]),
    ("noir", [0.0, 0.0, 0.0]),
    ("blanc", [1.0, 1.0, 1.0]),
    ("vert", [0.05, 0.48, 0.18]),
    ("bleu", [0.1, 0.3, 0.75]),
    ("jaune", [0.95, 0.8, 0.1]),
    ("or", [0.83, 0.66, 0.22]),
    ("gris", [0.5, 0.5, 0.5]),
];

pub fn named_color(s: &str) -> Option<[f32; 3]> {
    COLORS.iter().find(|c| c.0 == s).map(|c| c.1)
}

/// `#rgb` or `#rrggbb` -> sRGB 0..1 (byte/255, same convention as rgb()).
pub fn parse_hex(s: &str) -> Option<[f32; 3]> {
    let h = s.strip_prefix('#')?;
    if !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let d = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    match h.len() {
        3 => Some([
            d(0, 1)? as f32 * 17.0 / 255.0,
            d(1, 1)? as f32 * 17.0 / 255.0,
            d(2, 1)? as f32 * 17.0 / 255.0,
        ]),
        6 => Some([
            d(0, 2)? as f32 / 255.0,
            d(2, 2)? as f32 / 255.0,
            d(4, 2)? as f32 / 255.0,
        ]),
        _ => None,
    }
}

/// Colour written as text: `#hex`, name (`red`...), `rgb(r,g,b)` or `rgb(grey)`.
pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    let s = s.trim();
    if let Some(c) = parse_hex(s).or_else(|| named_color(s)) {
        return Some(c);
    }
    let inner = s.strip_prefix("rgb(")?.strip_suffix(')')?;
    let v: Vec<f32> = inner
        .split(',')
        .map(|x| x.trim().parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()?;
    match v[..] {
        [g] => Some([g; 3]),
        [r, g, b] => Some([r, g, b]),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    /// Typed default value (number, colour or string).
    pub def: Value,
    /// Number: value and slider bounds (0 for the other types).
    pub value: f32,
    pub min: f32,
    pub max: f32,
}

/// Header flags that change how the images are written, not what they hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub nearest: bool,
    pub lossless: bool,
    pub unlit: bool,
    /// Fur shells (prototype): layers, hair length in µm, droop in % of the length.
    pub shells: Option<[u32; 3]>,
    /// `coat bumpy`: the clear coat follows the relief (clearcoatNormalTexture = the normal
    /// map) instead of lying smooth over it.
    pub coat_bumpy: bool,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub params: Vec<Param>,
    pub size: u32,
    pub tile: bool,
    /// Axes that repeat seamlessly (u, v): `tile` both, `tile x` / `tile y` one.
    pub wrap: [bool; 2],
    pub aa: u32,
    pub scale: f32,
    pub bump: f32,
    /// `depth 0.3 mm`: physical peak-to-valley of `height` 0..1, in metres (0: unset, `bump` rules).
    pub depth: f32,
    /// Look of the baked images: nearest filtering (`filter nearest`), lossless base colour
    /// (`lossless`), no lighting in viewers (`unlit`).
    pub look: Look,
    pub stmts: Vec<Stmt>,
    pub defs: Vec<Def>,
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f32),
    Col([f32; 3]),
    Str(String),
    Id(String),
    LP,
    RP,
    Comma,
    Eq,
    Plus,
    Minus,
    Star,
    Slash,
    Caret,
    Lt,
    Gt,
    Le,
    Ge,
    Dot,
    DotDot,
    LB,
    RB,
}

fn lex(line: usize, s: &str) -> Result<Vec<Tok>, Error> {
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = vec![];
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch.is_ascii_digit() || (ch == '.' && i + 1 < c.len() && c[i + 1].is_ascii_digit()) {
            let st = i;
            // `0..12`: the number stops before `..`
            while i < c.len()
                && (c[i].is_ascii_digit() || (c[i] == '.' && c.get(i + 1) != Some(&'.')))
            {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            let v = t
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or(Error {
                    line,
                    msg: format!("invalid number '{t}'"),
                })?;
            out.push(Tok::Num(v));
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let st = i;
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') {
                i += 1;
            }
            out.push(Tok::Id(c[st..i].iter().collect()));
            continue;
        }
        if ch == '"' {
            // `\"` and `\\` put a quote or a backslash in the string
            i += 1;
            let mut t = String::new();
            while i < c.len() && c[i] != '"' {
                if c[i] == '\\' && matches!(c.get(i + 1), Some('"' | '\\')) {
                    i += 1;
                }
                t.push(c[i]);
                i += 1;
            }
            if i >= c.len() {
                return err(line, "missing closing quote '\"'");
            }
            out.push(Tok::Str(t));
            i += 1;
            continue;
        }
        if ch == '#' {
            let st = i;
            i += 1;
            while i < c.len() && c[i].is_ascii_hexdigit() {
                i += 1;
            }
            let t: String = c[st..i].iter().collect();
            match parse_hex(&t) {
                Some(col) => out.push(Tok::Col(col)),
                None => return err(line, format!("invalid colour '{t}' (#rgb or #rrggbb)")),
            }
            continue;
        }
        let next = c.get(i + 1).copied();
        let t = match ch {
            '(' => Tok::LP,
            ')' => Tok::RP,
            '{' => Tok::LB,
            '}' => Tok::RB,
            ',' => Tok::Comma,
            '+' => Tok::Plus,
            '-' => Tok::Minus,
            '*' => Tok::Star,
            '/' => Tok::Slash,
            '^' => Tok::Caret,
            '.' if next == Some('.') => {
                i += 1;
                Tok::DotDot
            }
            '.' => Tok::Dot,
            '=' => Tok::Eq,
            '<' if next == Some('=') => {
                i += 1;
                Tok::Le
            }
            '>' if next == Some('=') => {
                i += 1;
                Tok::Ge
            }
            '<' => Tok::Lt,
            '>' => Tok::Gt,
            _ => return err(line, format!("unexpected character '{ch}'")),
        };
        out.push(t);
        i += 1;
    }
    Ok(out)
}

/// Maximum nesting of an expression (parentheses, calls, unary `-`, `^` and operator chains
/// all count): deeper trees could overflow the stack in the parser, the compiler or the
/// evaluator, which all recurse.
pub const MAX_DEPTH: usize = 192;
/// Maximum number of tokens in a file (bounds the size of the syntax trees).
pub const MAX_TOKENS: usize = 100_000;

struct P {
    t: Vec<Tok>,
    i: usize,
    line: usize,
    /// Current nesting (upper bound of the depth of the tree being built).
    depth: usize,
}

impl P {
    fn new(t: Vec<Tok>, i: usize, line: usize) -> P {
        P {
            t,
            i,
            line,
            depth: 0,
        }
    }
    fn enter(&mut self) -> Result<(), Error> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return err(
                self.line,
                format!("expression too deeply nested (more than {MAX_DEPTH} levels)"),
            );
        }
        Ok(())
    }
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn eof<T>(&self) -> Result<T, Error> {
        err(self.line, "incomplete expression")
    }
    fn expr(&mut self) -> Result<Expr, Error> {
        self.enter()?;
        let r = self.expr_in();
        self.depth -= 1;
        r
    }
    fn expr_in(&mut self) -> Result<Expr, Error> {
        let a = self.add()?;
        if self.peek() == Some(&Tok::DotDot) {
            self.i += 1;
            let b = self.add()?;
            return Ok(Expr::Range(Box::new(a), Box::new(b)));
        }
        let op = match self.peek() {
            Some(Tok::Lt) => Op::Lt,
            Some(Tok::Gt) => Op::Gt,
            Some(Tok::Le) => Op::Le,
            Some(Tok::Ge) => Op::Ge,
            _ => return Ok(a),
        };
        self.i += 1;
        let b = self.add()?;
        Ok(Expr::Bin(op, Box::new(a), Box::new(b)))
    }
    fn add(&mut self) -> Result<Expr, Error> {
        let d0 = self.depth;
        let mut a = self.mul()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Plus) => Op::Add,
                Some(Tok::Minus) => Op::Sub,
                _ => {
                    self.depth = d0;
                    return Ok(a);
                }
            };
            self.i += 1;
            // each link of a chain deepens the (left-leaning) tree
            self.enter()?;
            let b = self.mul()?;
            a = Expr::Bin(op, Box::new(a), Box::new(b));
        }
    }
    fn mul(&mut self) -> Result<Expr, Error> {
        let d0 = self.depth;
        let mut a = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Tok::Star) => Op::Mul,
                Some(Tok::Slash) => Op::Div,
                _ => {
                    self.depth = d0;
                    return Ok(a);
                }
            };
            self.i += 1;
            self.enter()?;
            let b = self.unary()?;
            a = Expr::Bin(op, Box::new(a), Box::new(b));
        }
    }
    fn unary(&mut self) -> Result<Expr, Error> {
        if self.peek() == Some(&Tok::Minus) {
            self.i += 1;
            self.enter()?;
            let a = self.unary();
            self.depth -= 1;
            return Ok(Expr::Neg(Box::new(a?)));
        }
        let b = self.postfix()?;
        if self.peek() == Some(&Tok::Caret) {
            self.i += 1;
            self.enter()?;
            let e = self.unary();
            self.depth -= 1;
            return Ok(Expr::Bin(Op::Pow, Box::new(b), Box::new(e?)));
        }
        Ok(b)
    }
    fn postfix(&mut self) -> Result<Expr, Error> {
        let d0 = self.depth;
        let mut e = self.primary()?;
        while self.peek() == Some(&Tok::Dot) {
            self.i += 1;
            self.enter()?;
            match self.t.get(self.i).cloned() {
                Some(Tok::Id(f)) => {
                    self.i += 1;
                    e = Expr::Field(Box::new(e), f);
                }
                _ => return err(self.line, "expected a field name after '.'"),
            }
        }
        self.depth = d0;
        Ok(e)
    }
    fn primary(&mut self) -> Result<Expr, Error> {
        let Some(t) = self.t.get(self.i).cloned() else {
            return self.eof();
        };
        self.i += 1;
        match t {
            Tok::Num(v) => Ok(Expr::Num(v)),
            Tok::Col(c) => Ok(Expr::Col(c)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Id(n) => {
                if self.peek() == Some(&Tok::LP) {
                    self.i += 1;
                    self.call(n)
                } else {
                    Ok(Expr::Var(n))
                }
            }
            Tok::LP => {
                let e = self.expr()?;
                if self.peek() != Some(&Tok::RP) {
                    return err(self.line, "missing ')'");
                }
                self.i += 1;
                Ok(e)
            }
            Tok::LB => {
                let mut items: Vec<(String, Expr)> = vec![];
                while self.peek() != Some(&Tok::RB) {
                    let Some(Tok::Id(n)) = self.peek().cloned() else {
                        return err(self.line, "expected `{name, name=expression, ...}`");
                    };
                    self.i += 1;
                    let e = if self.peek() == Some(&Tok::Eq) {
                        self.i += 1;
                        self.expr()?
                    } else {
                        Expr::Var(n.clone())
                    };
                    if items.iter().any(|x| x.0 == n) {
                        return err(self.line, format!("field '{n}' given twice"));
                    }
                    items.push((n, e));
                    match self.peek() {
                        Some(Tok::Comma) => self.i += 1,
                        Some(Tok::RB) => {}
                        _ => return err(self.line, "missing '}'"),
                    }
                }
                self.i += 1;
                if items.is_empty() {
                    return err(self.line, "empty record '{}'");
                }
                Ok(Expr::Rec(items))
            }
            t => err(self.line, format!("unexpected symbol {}", show(&t))),
        }
    }
    fn call(&mut self, name: String) -> Result<Expr, Error> {
        let mut pos = vec![];
        let mut named = vec![];
        if self.peek() == Some(&Tok::RP) {
            self.i += 1;
            return Ok(Expr::Call(name, pos, named));
        }
        loop {
            if let (Some(Tok::Id(n)), Some(Tok::Eq)) =
                (self.t.get(self.i).cloned(), self.t.get(self.i + 1))
            {
                self.i += 2;
                named.push((n, self.expr()?));
            } else {
                pos.push(self.expr()?);
            }
            match self.peek() {
                Some(Tok::Comma) => self.i += 1,
                Some(Tok::RP) => {
                    self.i += 1;
                    return Ok(Expr::Call(name, pos, named));
                }
                None => return err(self.line, format!("missing ')' in the call to {name}")),
                Some(t) => {
                    return err(
                        self.line,
                        format!("expected ',' or ')' in {name}(...), found {}", show(t)),
                    );
                }
            }
        }
    }
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Num(v) => format!("{v}"),
        Tok::Col(_) => "a colour".into(),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Id(s) => format!("'{s}'"),
        Tok::LP => "'('".into(),
        Tok::RP => "')'".into(),
        Tok::Comma => "','".into(),
        Tok::Eq => "'='".into(),
        Tok::Plus => "'+'".into(),
        Tok::Minus => "'-'".into(),
        Tok::Star => "'*'".into(),
        Tok::Slash => "'/'".into(),
        Tok::Caret => "'^'".into(),
        Tok::Lt => "'<'".into(),
        Tok::Gt => "'>'".into(),
        Tok::Le => "'<='".into(),
        Tok::Ge => "'>='".into(),
        Tok::Dot => "'.'".into(),
        Tok::DotDot => "'..'".into(),
        Tok::LB => "'{'".into(),
        Tok::RB => "'}'".into(),
    }
}

/// Stack of the threads that run the recursive parser and compiler: enough for
/// [`MAX_DEPTH`] levels whatever the build profile (unoptimised frames are much larger).
pub(crate) const DEEP_STACK: usize = 64 << 20;

/// Runs `f` on a dedicated thread with a [`DEEP_STACK`] stack, so untrusted nesting up to
/// [`MAX_DEPTH`] never overflows the caller's stack. Falls back to the current thread when the
/// thread cannot be spawned; a panic in `f` is propagated.
pub(crate) fn on_deep_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    let cell = std::sync::Mutex::new(Some(f));
    let take = || cell.lock().ok().and_then(|mut g| g.take());
    let res = std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("sculta-tex-deep".into())
            .stack_size(DEEP_STACK)
            .spawn_scoped(s, || take().map(|f| f()))
            .ok()
            .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
    });
    match res.flatten() {
        Some(v) => v,
        // no thread available: run here
        None => match take() {
            Some(f) => f(),
            None => unreachable!("the closure neither ran nor is pending"),
        },
    }
}

/// Parses a `.ftex` source (on a large dedicated stack, see [`on_deep_stack`]).
pub fn parse(src: &str) -> Result<Program, Error> {
    on_deep_stack(|| parse_here(src, 0))
}

/// `use "name"`: the defs of a library file ([`crate::library`]), visible from here on.
fn use_line(p: &mut Program, name: &str, line: usize, depth: u8) -> Result<(), Error> {
    let Some(src) = crate::library::source(name) else {
        let names: Vec<&str> = crate::library::LIBRARY.iter().map(|x| x.0).collect();
        return err(
            line,
            format!(
                "use \"{name}\": no such library (available: {})",
                names.join(", ")
            ),
        );
    };
    if depth >= 4 {
        return err(line, format!("use \"{name}\": libraries nested too deeply"));
    }
    let lib = parse_here(src, depth + 1).map_err(|e| Error {
        line,
        msg: format!("use \"{name}\": {e}"),
    })?;
    if !lib.stmts.is_empty() {
        return err(line, format!("use \"{name}\": a library holds only defs"));
    }
    let at = p.stmts.len();
    for mut d in lib.defs {
        if p.defs.iter().any(|x| x.name == d.name) {
            continue;
        }
        // errors inside a library def point at the `use` line
        d.line = line;
        for l in &mut d.locals {
            l.0 = line;
        }
        d.at = at;
        p.defs.push(d);
    }
    Ok(())
}

fn parse_here(src: &str, depth: u8) -> Result<Program, Error> {
    let mut p = Program {
        params: vec![],
        size: 512,
        tile: false,
        wrap: [false; 2],
        aa: 1,
        scale: 1.0,
        bump: 1.0,
        depth: 0.0,
        look: Look::default(),
        stmts: vec![],
        defs: vec![],
    };
    let mut ntok = 0;
    // block def being read (`def f(a) =` alone on its line, up to `return expr`)
    let mut open: Option<Def> = None;
    for (ln, raw) in src.lines().enumerate() {
        let line = ln + 1;
        for part in split_code(raw) {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            if let Some(d) = open.as_mut() {
                let toks = lex(line, part)?;
                ntok += toks.len();
                match (toks.first(), toks.get(1)) {
                    (Some(Tok::Id(k)), t) if k == "return" && t != Some(&Tok::Eq) => {
                        let mut ps = P::new(toks, 1, line);
                        d.body = ps.expr()?;
                        if ps.i < ps.t.len() {
                            return err(
                                line,
                                format!("extra text after the expression: {}", show(&ps.t[ps.i])),
                            );
                        }
                        p.defs.extend(open.take());
                    }
                    (Some(Tok::Id(n)), Some(Tok::Eq)) => {
                        let mut ps = P::new(toks.clone(), 2, line);
                        let e = ps.expr()?;
                        if ps.i < ps.t.len() {
                            return err(
                                line,
                                format!("extra text after the expression: {}", show(&ps.t[ps.i])),
                            );
                        }
                        d.locals.push((line, n.clone(), e));
                    }
                    _ => {
                        return err(
                            line,
                            format!(
                                "def {}: expected `name = expression` or `return expression`",
                                d.name
                            ),
                        )
                    }
                }
                continue;
            }
            if let Some(rest) = part.strip_prefix("param ") {
                let v = param_line(line, rest)?;
                p.stmts.push(Stmt {
                    line,
                    param: true,
                    name: v.name.clone(),
                    expr: match &v.def {
                        Value::Num(x) => Expr::Num(*x),
                        Value::Color(c) => Expr::Col(*c),
                        Value::Str(s) => Expr::Str(s.clone()),
                    },
                });
                p.params.push(v);
                continue;
            }
            let toks = lex(line, part)?;
            ntok += toks.len();
            if ntok > MAX_TOKENS {
                return err(
                    line,
                    format!("file too large (more than {MAX_TOKENS} tokens)"),
                );
            }
            match (toks.first(), toks.get(1)) {
                (Some(Tok::Id(k)), t)
                    if matches!(
                        k.as_str(),
                        "size"
                            | "aa"
                            | "scale"
                            | "bump"
                            | "depth"
                            | "tile"
                            | "filter"
                            | "lossless"
                            | "unlit"
                            | "shells"
                    ) && t != Some(&Tok::Eq)
                        || k == "coat" && matches!(t, Some(Tok::Id(_))) =>
                {
                    header(&mut p, k, &toks[1..], line)?;
                }
                (Some(Tok::Id(k)), Some(Tok::Id(_))) if k == "def" => {
                    let at = p.stmts.len();
                    let (d, block) = def_line(toks, line, at)?;
                    if block {
                        open = Some(d);
                    } else {
                        p.defs.push(d);
                    }
                }
                (Some(Tok::Id(k)), Some(Tok::Str(name))) if k == "use" && toks.len() == 2 => {
                    let name = name.clone();
                    use_line(&mut p, &name, line, depth)?;
                }
                (Some(Tok::Id(n)), Some(Tok::Eq)) => {
                    let name = n.clone();
                    let mut ps = P::new(toks, 2, line);
                    let expr = ps.expr()?;
                    if ps.i < ps.t.len() {
                        return err(
                            line,
                            format!("extra text after the expression: {}", show(&ps.t[ps.i])),
                        );
                    }
                    p.stmts.push(Stmt {
                        line,
                        name,
                        expr,
                        param: false,
                    });
                }
                _ => {
                    return err(
                        line,
                        "expected `name = expression` or a header (size, aa, scale, bump, depth)",
                    );
                }
            }
        }
    }
    if let Some(d) = open {
        return err(
            d.line,
            format!("def {}: missing `return expression`", d.name),
        );
    }
    Ok(p)
}

/// `def name(a, b=1) = expression`, or the head of a block def (`def name(a) =` alone):
/// returns the def and whether it opens a block.
fn def_line(toks: Vec<Tok>, line: usize, at: usize) -> Result<(Def, bool), Error> {
    let usage = "expected `def name(a, b=1) = expression`";
    let Some(Tok::Id(name)) = toks.get(1).cloned() else {
        return err(line, usage);
    };
    if toks.get(2) != Some(&Tok::LP) {
        return err(line, usage);
    }
    let mut ps = P::new(toks, 3, line);
    let mut params: Vec<(String, Option<Expr>)> = vec![];
    while ps.peek() != Some(&Tok::RP) {
        let Some(Tok::Id(n)) = ps.peek().cloned() else {
            return err(line, usage);
        };
        ps.i += 1;
        if params.iter().any(|q| q.0 == n) {
            return err(line, format!("def {name}: duplicate parameter '{n}'"));
        }
        let d = if ps.peek() == Some(&Tok::Eq) {
            ps.i += 1;
            Some(ps.expr()?)
        } else if params.last().is_some_and(|q| q.1.is_some()) {
            return err(
                line,
                format!("def {name}: '{n}' has no default but follows a parameter with one"),
            );
        } else {
            None
        };
        params.push((n, d));
        match ps.peek() {
            Some(Tok::Comma) => ps.i += 1,
            Some(Tok::RP) => {}
            _ => return err(line, usage),
        }
    }
    ps.i += 1;
    if ps.peek() != Some(&Tok::Eq) {
        return err(line, usage);
    }
    ps.i += 1;
    let block = ps.i == ps.t.len();
    let body = if block { Expr::Num(0.0) } else { ps.expr()? };
    if ps.i < ps.t.len() {
        return err(
            line,
            format!("extra text after the expression: {}", show(&ps.t[ps.i])),
        );
    }
    Ok((
        Def {
            line,
            name,
            params,
            locals: vec![],
            body,
            at,
        },
        block,
    ))
}

/// `tile` (both axes), `tile x` or `tile y` (that axis only).
fn set_tile(p: &mut Program, axis: Option<&Tok>, line: usize) -> Result<(), Error> {
    p.wrap = match axis {
        None => [true, true],
        Some(Tok::Id(a)) if a == "x" => [true, p.wrap[1]],
        Some(Tok::Id(a)) if a == "y" => [p.wrap[0], true],
        Some(t) => {
            return err(
                line,
                format!("`tile` takes `x`, `y` or nothing, found {}", show(t)),
            )
        }
    };
    p.tile = true;
    Ok(())
}

fn header(p: &mut Program, k: &str, rest: &[Tok], line: usize) -> Result<(), Error> {
    let num = |i: usize| -> Result<f32, Error> {
        match rest.get(i) {
            Some(Tok::Num(v)) => Ok(*v),
            _ => err(line, format!("`{k}` expects a number")),
        }
    };
    match k {
        "size" => {
            let v = num(0)?;
            if !(16.0..=8192.0).contains(&v) {
                return err(line, "size must be between 16 and 8192");
            }
            p.size = v as u32;
            match rest.get(1) {
                None => {}
                Some(Tok::Id(t)) if t == "tile" => set_tile(p, rest.get(2), line)?,
                Some(t) => {
                    return err(
                        line,
                        format!("after size N only `tile` is allowed, found {}", show(t)),
                    );
                }
            }
        }
        "tile" => set_tile(p, rest.first(), line)?,
        "aa" => p.aa = (num(0)? as u32).clamp(1, 4),
        "scale" => p.scale = num(0)?,
        "bump" => p.bump = num(0)?,
        "depth" => {
            let v = num(0)?;
            let unit = match rest.get(1) {
                None => 0.001,
                Some(Tok::Id(u)) if u == "mm" => 0.001,
                Some(Tok::Id(u)) if u == "cm" => 0.01,
                Some(Tok::Id(u)) if u == "m" => 1.0,
                Some(t) => return err(line, format!("`depth` unit is mm, cm or m, found {}", show(t))),
            };
            if !(v > 0.0 && v.is_finite()) {
                return err(line, "`depth` expects a positive size, e.g. `depth 0.3 mm`");
            }
            p.depth = v * unit;
        }
        "filter" => match rest.first() {
            Some(Tok::Id(f)) if f == "nearest" => p.look.nearest = true,
            Some(Tok::Id(f)) if f == "linear" => p.look.nearest = false,
            _ => return err(line, "`filter` expects `nearest` or `linear`"),
        },
        "lossless" => p.look.lossless = true,
        "coat" => match rest {
            [Tok::Id(b)] if b == "bumpy" => p.look.coat_bumpy = true,
            _ => return err(line, "`coat` as a header line is `coat bumpy` (the coat follows the relief); set the coat amount with `coat = …`"),
        },
        "unlit" => p.look.unlit = true,
        // `shells N LEN [DROOP]`: N layers, hair LEN metres long, tips droop by DROOP × LEN
        "shells" => {
            let n = num(0)?.clamp(1.0, 64.0) as u32;
            let len = num(1)?.clamp(0.0, 1.0);
            let droop = if rest.len() > 2 {
                num(2)?.clamp(0.0, 2.0)
            } else {
                0.0
            };
            p.look.shells = Some([
                n,
                (len * 1e6).round() as u32,
                (droop * 100.0).round() as u32,
            ]);
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// Splits a line into statements (`;`) without its comment, respecting strings.
/// `#` opens a colour after an operator, `(`, `,` or `=` (the lexer then rejects a malformed
/// one such as `#12345`); elsewhere it starts a comment.
fn split_code(raw: &str) -> Vec<String> {
    let c: Vec<char> = raw.chars().collect();
    let mut out = vec![];
    let mut cur = String::new();
    let mut in_str = false;
    let mut prev = ' '; // last non-blank character outside strings
    let mut esc = false; // after a backslash in a string
    for &ch in &c {
        if in_str {
            cur.push(ch);
            in_str = esc || ch != '"';
            esc = !esc && ch == '\\';
            continue;
        }
        match ch {
            '"' => in_str = true,
            ';' => {
                out.push(std::mem::take(&mut cur));
                prev = ' ';
                continue;
            }
            '#' if !"=(,+-*/^<>".contains(prev) => break,
            _ => {}
        }
        cur.push(ch);
        if !ch.is_whitespace() {
            prev = ch;
        }
    }
    out.push(cur);
    out
}

/// `param name = value [min..max]` (optional bounds, default 0..2*value or 0..1),
/// `param name = #c0392b | rgb(r,g,b) | red` (colour) or `param name = "text"` (string).
fn param_line(line: usize, rest: &str) -> Result<Param, Error> {
    let usage =
        "expected `param name = value [min..max]`, `param name = #rrggbb` or `param name = \"text\"`";
    let (name, val) = rest.split_once('=').ok_or(Error {
        line,
        msg: usage.into(),
    })?;
    let name = name.trim().to_string();
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return err(line, usage);
    }
    let val = val.trim();
    let other = |def: Value| Param {
        name: name.clone(),
        def,
        value: 0.0,
        min: 0.0,
        max: 1.0,
    };
    if let Some(q) = val.strip_prefix('"') {
        return match q.strip_suffix('"') {
            Some(s) if !s.contains('"') => Ok(other(Value::Str(s.to_string()))),
            _ => err(line, format!("param {name}: unterminated string")),
        };
    }
    if let Some(c) = parse_color(val) {
        return Ok(other(Value::Color(c)));
    }
    // a range bounds numbers only: a colour keeps its value, the range is ignored
    if let Some(c) = val.split_once('[').and_then(|(v, _)| parse_color(v.trim())) {
        return Ok(other(Value::Color(c)));
    }
    if val.starts_with('#') {
        return err(
            line,
            format!("param {name}: invalid colour '{val}' (#rgb or #rrggbb)"),
        );
    }
    let (v, range) = match val.split_once('[') {
        Some((v, r)) => (v.trim(), Some(r.trim().trim_end_matches(']'))),
        None => (val, None),
    };
    let num = |t: &str| {
        t.trim()
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or(Error {
                line,
                msg: format!("param {name}: invalid number '{}'", t.trim()),
            })
    };
    let value = num(v)?;
    let (min, max) = match range {
        Some(r) => {
            let (a, b) = r.split_once("..").ok_or(Error {
                line,
                msg: format!("param {name}: expected a range [min..max]"),
            })?;
            (num(a)?, num(b)?)
        }
        None if value == 0.0 => (0.0, 1.0),
        None => (value.min(0.0) * 2.0, value.max(0.0) * 2.0),
    };
    Ok(Param {
        name,
        def: Value::Num(value),
        value,
        min,
        max,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_colors() {
        assert_eq!(parse_hex("#808080"), Some([128.0 / 255.0; 3]));
        assert_eq!(parse_hex("#f00"), Some([1.0, 0.0, 0.0]));
        assert_eq!(parse_hex("#12345"), None);
        assert_eq!(parse_color("rouge"), parse_color("red"));
        assert_eq!(parse_color("rgb(0.7, 0.1,0.1)"), Some([0.7, 0.1, 0.1]));
        assert_eq!(parse_color("17"), None);
    }

    #[test]
    fn parse_typed_params() {
        let p = parse(
            "param t = #c0392b  # tint\nparam n = rouge [0..1]\nparam l = \"1-18 ; #\"\nparam u = 0.3 [0..1]\nbase = mix(#fff, t, u) # end",
        )
        .unwrap();
        assert_eq!(p.params.len(), 4);
        assert!(matches!(p.params[0].def, Value::Color(c) if (c[0] - 192.0 / 255.0).abs() < 1e-6));
        assert!(matches!(p.params[1].def, Value::Color(_)));
        assert_eq!(p.params[2].def, Value::Str("1-18 ; #".into()));
        assert_eq!(p.params[3].def, Value::Num(0.3));
        assert_eq!(p.stmts.len(), 5);
    }

    #[test]
    fn parse_def_range() {
        let p =
            parse("x = 1\ndef f(a, b=2, c=a*b) = a + b*c\nbase = rgb(sum(i, 0..3, f(i)))").unwrap();
        assert_eq!(p.stmts.len(), 2);
        let d = &p.defs[0];
        assert_eq!((d.name.as_str(), d.at, d.params.len()), ("f", 1, 3));
        assert!(d.params[0].1.is_none() && d.params[2].1.is_some());
        let Expr::Call(_, a, _) = &p.stmts[1].expr else {
            panic!()
        };
        let Expr::Call(n, a, _) = &a[0] else { panic!() };
        assert!(
            n == "sum"
                && matches!(&a[1], Expr::Range(lo, hi)
            if matches!(**lo, Expr::Num(v) if v == 0.0) && matches!(**hi, Expr::Num(v) if v == 3.0))
        );
        // `def` stays a valid variable name; decimal numbers around `..`
        assert!(parse("def = 0.5\nbase = rgb(def + sum(i, 0..2, .5))").is_ok());
        assert!(parse("def f(a, a) = a").is_err());
        assert!(parse("def f(a=1, b) = a").is_err());
        assert!(parse("def f(a) a").is_err());
    }

    #[test]
    fn parse_comments_vs_hex() {
        // `#abc` after a value or at the start of a line stays a comment
        let p = parse("#fff comment\nbase = rgb(0.5) #abc\nrough = 0.5 # x").unwrap();
        assert_eq!(p.stmts.len(), 2);
    }

    #[test]
    fn value_coerce() {
        let s = Value::Str(String::new());
        assert_eq!(s.coerce(&Value::Num(17.0)), Ok(Value::Str("17".into())));
        assert_eq!(
            s.coerce(&Value::Str("007".into())),
            Ok(Value::Str("007".into()))
        );
        let c = Value::Color([0.0; 3]);
        assert_eq!(
            c.coerce(&Value::Str("#ff0000".into())),
            Ok(Value::Color([1.0, 0.0, 0.0]))
        );
        assert!(c.coerce(&Value::Str("pomme".into())).is_err());
        let n = Value::Num(0.0);
        assert_eq!(n.coerce(&Value::Str("0.25".into())), Ok(Value::Num(0.25)));
        assert!(n.coerce(&Value::Str("abc".into())).is_err());
    }
}
