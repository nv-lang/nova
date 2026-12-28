//! Токены лексера.

use crate::diag::Span;

/// Один токен — kind + span.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

impl Token {
    pub fn new(kind: TokenKind, span: Span) -> Self {
        Self { kind, span }
    }
}

/// Plan 45 / D104: kind doc-comment'а.
///
/// `Outer` (`///`) — внешний doc-comment, привязывается к следующей
/// декларации (fn / type / const / effect / handler / protocol).
/// `Inner` (`//!`) — внутренний, привязывается к окружающему модулю;
/// валиден только в начале файла (после `module X` и любых `import`,
/// до первой декларации).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocCommentKind {
    Outer,
    Inner,
}

/// Виды токенов. Все ключевые слова — отдельные варианты, иначе
/// `Ident(string)`.
#[derive(Debug, Clone, PartialEq)]
pub enum TokenKind {
    // Литералы и идентификаторы
    Int(i64),
    Float(f64),
    Str {
        text: String,
        /// Byte offsets in text of dollars written with the escaped-dollar syntax.
        escaped_dollars: Box<[usize]>,
    },
    Backtick(String),
    /// D513: `js! { … }` block — literal JavaScript text. The value is the
    /// body as written (no dedent, no interpolation, no escapes; `\r\n` is
    /// normalized to `\n`). Type `str`.
    JsBlock(String),
    CssBlock(String),
    HtmlBlock(String),
    /// D412: hex-blob literal `x"48 69"` — compile-time byte sequence.
    /// Separators (`_`, space, newline) already stripped, hex digit-pairs
    /// already decoded into raw bytes by the lexer. Type `[]u8` (NOT a
    /// numeric literal — leading zero bytes are significant, byte order =
    /// written order).
    HexBlob(Vec<u8>),
    Ident(String),
    /// Plan 45 / D104: doc-comment. `///` (Outer) — внешний, к следующей
    /// декларации; `//!` (Inner) — внутренний модуля.
    ///
    /// `content` — склеенный текст одной или нескольких подряд идущих
    /// doc-line того же kind'а. С каждой строки снят префикс `///`/`//!`
    /// и одна опциональная ведущая пробел-позиция; затем убран общий
    /// leading whitespace (по всем непустым строкам). Строки склеены
    /// через `\n`. Markdown на этом уровне НЕ парсится — это сырой
    /// текст, передаётся в parser и далее в Plan 45 doc-collector.
    DocComment {
        kind: DocCommentKind,
        content: String,
    },

    // Ключевые слова
    KwModule,
    KwImport,
    // Plan 239 (D443): `use` retracted from hard keyword to contextual
    // (mirrors `bench`/`apply`) — lexes as `Ident("use")`, no `KwUse`
    // variant anymore. Parser disambiguates positionally.
    KwExport,
    /// D82: external fn — runtime-implemented в nova_rt/*.h.
    /// Только в std.runtime.* whitelisted namespace.
    KwExternal,
    /// Plan 91.12 Ф.-1 (D282): `extern "nova" fn` / `extern "C" fn` syntax.
    /// Replaces `external fn` as the canonical FFI declaration keyword.
    /// `external fn` kept as legacy alias during transition.
    KwExtern,
    KwFn,
    KwType,
    KwProtocol,
    KwEffect,
    // Plan 97 Ф.3 (D142): `KwHandler` снят (clean break). Литерал
    // handler'а — `effect X { ... }`. См. parse_atom + parse_handler_lit.
    KwAlias,
    /// Plan 114 (D184): retracted as binding-stmt keyword. Lexer still
    /// recognizes the lexeme `let` so parser can emit a precise
    /// `E_KW_REMOVED_LET` diagnostic instead of `unknown identifier`.
    KwLet,
    KwConst,
    KwMut,
    /// Plan 73 (D131): `consume` — consuming receiver/param qualifier.
    KwConsume,
    /// Plan 172.5 (D326): `ref` — parameter passing-MODE marker (safe in-out /
    /// borrow), NOT a type. Valid only as `ro ref`/`mut ref` on a parameter and
    /// as the call-site `ref <place>` argument marker. `ref` in type position →
    /// `E_REF_NOT_A_TYPE`.
    KwRef,
    /// Plan 114 (D184): immutable binding / field / type-modifier / param.
    /// Replaces `readonly` as the canonical short keyword.
    KwRo,
    /// Plan 114 (D184): retracted in favour of `ro`. Lexer still recognizes
    /// the lexeme `readonly` so parser can emit `E_KW_REMOVED_READONLY`.
    KwReadonly,
    /// Plan 118 (D216 §8, D2 amend); §10a rename (Plan 174.5, 2026-07-11):
    /// `unsafe` keyword. The possibly-uninit type-modifier use (`*unsafe T` /
    /// `unsafe T`) was RENAMED to `uninit` (see `KwUninit`) — `unsafe` in
    /// type position is now a hard error (`E_UNSAFE_TYPE_MODIFIER_RENAMED`)
    /// EXCEPT the legacy fn-pointer composition `*unsafe fn(...)` /
    /// `*extern "C" unsafe fn(...)` (D216 §10 «unsafe fn pointer», which
    /// encodes call-requires-unsafe, NOT possibly-uninit data — intentionally
    /// NOT renamed). Still used: `unsafe { ... }` block, `unsafe fn` /
    /// `external unsafe fn` declaration attribute — both UNCHANGED by the
    /// §10a rename.
    KwUnsafe,
    /// §10a rename (Plan 174.5, 2026-07-11): `uninit` — the possibly-uninit
    /// type-modifier, renamed off `unsafe` to decouple «possibly-uninit
    /// pointee/value» from «unsafe operation». `uninit T` (value-wrapper,
    /// MaybeUninit-style) / `*uninit T` (pointer to possibly-uninit T,
    /// postfix pointee). Does NOT affect `unsafe { }` blocks or `unsafe fn`
    /// attributes — see `KwUnsafe`.
    KwUninit,
    /// Plan 118.5 V3 §V3.4 → RETIRED in Plan 138.5 (2026-06-11): the `safe`
    /// type-position propagation-stopper is gone. Token still produced so the
    /// parser can emit a precise `E_SAFE_RETIRED` diagnostic in type position.
    KwSafe,
    /// Plan 124 (D220): per-field private visibility modifier.
    /// `priv mut money f64` — field accessible только из методов own type'а.
    /// Также позиционирован после `type X` для type-level default flip:
    /// `type X priv { ... }` — default visibility = priv для fields.
    KwPriv,
    /// Plan 124 (D220): explicit public field marker.
    /// Используется для override type-level priv default:
    /// `type X priv { pub name str, ... }` — name field forced public.
    /// На field-level без type-level priv flip — redundant но не ошибка
    /// (default уже public).
    KwPub,
    KwIf,
    KwElse,
    KwMatch,
    KwFor,
    KwWhile,
    KwLoop,
    KwIn,
    KwReturn,
    KwBreak,
    KwContinue,
    KwTest,
    KwTrue,
    KwFalse,
    KwWith,
    KwThrow,
    KwAs,
    KwIs,
    KwSpawn,
    KwSupervised,
    KwParallel,
    KwDetach,
    /// Plan 83.3 (D50): `blocking { body }` — увод leaf-блокирующей
    /// работы (FFI/syscall) в libuv threadpool, чтобы не пинить
    /// M:N-worker. Требует эффект `Blocking` в сигнатуре enclosing-fn.
    KwBlocking,
    /// Q-char-literals: 'a' / '\n' / '\u{1F600}' — Unicode codepoint
    Char(u32),
    KwInterrupt,
    KwForbid,
    KwRealtime,
    KwAnd,
    KwOr,
    KwNot,
    /// D90: scope-level cleanup statement. `defer body` запускается на
    /// любом exit (normal/return/throw/panic/interrupt).
    KwDefer,
    /// D90: error-only cleanup. `errdefer body` запускается только на
    /// throw/panic-exit, не на normal/return/interrupt.
    KwErrDefer,
    /// D160 Plan 100.4.3: success-only cleanup. `okdefer body` запускается
    /// ТОЛЬКО на success-path (normal end-of-scope или `return expr`);
    /// skipped при throw/panic/interrupt. Complement к `errdefer`.
    KwOkDefer,
    /// D94: multiplexed channel operation.
    KwSelect,
    /// Plan 33.5 Ф.4.1: `lemma` — proof term декларация (верифицируется SMT,
    /// не emit'ится в runtime). Семантика как у ghost fn с обязательным verify.
    KwLemma,
    /// Plan 33.5 Ф.4.1: `apply lemma_name(args)` — активировать lemma в текущем
    /// SMT-scope. Adds lemma.ensures как assertion; не emit'ится в runtime.
    KwApply,

    // Пунктуация
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Comma,
    Semicolon,
    Colon,
    At,
    /// `#` — префикс для function/type/module attributes
    /// (`#realtime`, `#pure`, `#must_verify` и т.д.).
    /// Plan 33.1: мигрировано с `@` на `#` чтобы разделить attribute-
    /// prefix от receiver-prefix `@` (см. D-NN attribute syntax).
    Hash,
    Dot,
    DotDot,
    DotDotEq,
    DotDotDot,
    Question,
    Question2,

    // Операторы
    Plus,
    Minus,
    Star,
    /// D483 §3: the deref-postfix lexeme — a series of N `*` immediately
    /// followed by `.` (`*.`, `**.`, `***.`), no whitespace inside. The
    /// lexer takes it WHOLE (owner clarification: «серия `*` длиной N, сразу
    /// за ней `.`»; the lexeme is not "the token `*.`" — N varies), so
    /// `p * .field` / `p* .field` stay parse errors instead of alternative
    /// spellings. N stars = N pointer levels (§3a); the count is checked
    /// against the receiver's type by the checker, not here.
    StarDot(usize),
    Slash,
    Percent,
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    /// `%=` — D46-амендмент §D (2026-08-16): последний из одиннадцати
    /// операторов уровня 1 таблицы приоритетов, которого не было в языке.
    PercentEq,
    EqEq,
    BangEq,
    Lt,
    Le,
    Gt,
    Ge,
    Bang,
    AmpAmp,
    PipePipe,
    Pipe,
    /// `&` — bitwise and (D-operators)
    Amp,
    /// `^` — bitwise xor
    Caret,
    /// `<<` — left shift
    Shl,
    /// `>>` — right shift
    Shr,
    /// `~` — Plan 234 Ф.2 (D46-амендмент): побитовое дополнение (унарный,
    /// приоритет как `!`/унарный `-`). НЕ связан с `!` (логическое).
    Tilde,
    /// `&=` — Plan 234 Ф.2а (D46-амендмент §C): compound bitwise-and.
    AmpEq,
    /// `|=` — Plan 234 Ф.2а.
    PipeEq,
    /// `^=` — Plan 234 Ф.2а.
    CaretEq,
    /// `<<=` — Plan 234 Ф.2а (добавлен по симметрии со сдвигами).
    ShlEq,
    /// `>>=` — Plan 234 Ф.2а.
    ShrEq,
    FatArrow,
    Arrow,
    /// Plan 33.1 (D24): `==>` — логическая импликация в контрактах.
    /// `A ==> B` ≡ `!A || B`. Правоассоциативный, приоритет ниже `||`.
    Implies,
    /// Plan 33.1 (D24): `<==>` — логическая эквивалентность в контрактах.
    /// `A <==> B` ≡ `A == B` для bool. Приоритет такой же как `==>`.
    Iff,

    // Структурные
    Newline,
    Eof,
}

impl TokenKind {
    /// Человеко-читаемое имя — для сообщений об ошибках парсера.
    pub fn name(&self) -> &'static str {
        match self {
            TokenKind::Int(_) => "int literal",
            TokenKind::Float(_) => "float literal",
            TokenKind::Str { .. } => "string literal",
            TokenKind::Backtick(_) => "backtick string",
            TokenKind::JsBlock(_) => "js! block",
            TokenKind::CssBlock(_) => "css! block",
            TokenKind::HtmlBlock(_) => "html! block",
            TokenKind::HexBlob(_) => "hex-blob literal",
            TokenKind::Ident(_) => "identifier",
            TokenKind::DocComment { kind: DocCommentKind::Outer, .. } => "outer doc-comment `///`",
            TokenKind::DocComment { kind: DocCommentKind::Inner, .. } => "inner doc-comment `//!`",
            TokenKind::KwModule => "`module`",
            TokenKind::KwImport => "`import`",
            TokenKind::KwExport => "`export`",
            TokenKind::KwExternal => "`external`",
            TokenKind::KwExtern => "`extern`",
            TokenKind::KwFn => "`fn`",
            TokenKind::KwType => "`type`",
            TokenKind::KwProtocol => "`protocol`",
            TokenKind::KwEffect => "`effect`",
            TokenKind::KwAlias => "`alias`",
            TokenKind::KwLet => "`let`",
            TokenKind::KwConst => "`const`",
            TokenKind::KwMut => "`mut`",
            TokenKind::KwConsume => "`consume`",
            TokenKind::KwRef => "`ref`",
            TokenKind::KwRo => "`ro`",
            TokenKind::KwReadonly => "`readonly`",
            TokenKind::KwUnsafe => "`unsafe`",
            TokenKind::KwUninit => "`uninit`",
            TokenKind::KwSafe => "`safe`",
            TokenKind::KwPriv => "`priv`",
            TokenKind::KwPub => "`pub`",
            TokenKind::KwIf => "`if`",
            TokenKind::KwElse => "`else`",
            TokenKind::KwMatch => "`match`",
            TokenKind::KwFor => "`for`",
            TokenKind::KwWhile => "`while`",
            TokenKind::KwLoop => "`loop`",
            TokenKind::KwIn => "`in`",
            TokenKind::KwReturn => "`return`",
            TokenKind::KwBreak => "`break`",
            TokenKind::KwContinue => "`continue`",
            TokenKind::KwTest => "`test`",
            TokenKind::KwTrue => "`true`",
            TokenKind::KwFalse => "`false`",
            TokenKind::KwWith => "`with`",
            TokenKind::KwThrow => "`throw`",
            TokenKind::KwAs => "`as`",
            TokenKind::KwIs => "`is`",
            TokenKind::KwSpawn => "`spawn`",
            TokenKind::KwSupervised => "`supervised`",
            TokenKind::KwParallel => "`parallel`",
            TokenKind::KwDetach => "`detach`",
            TokenKind::KwBlocking => "`blocking`",
            TokenKind::Char(_) => "char literal",
            TokenKind::KwInterrupt => "`interrupt`",
            TokenKind::KwForbid => "`forbid`",
            TokenKind::KwRealtime => "`realtime`",
            TokenKind::KwAnd => "`and`",
            TokenKind::KwOr => "`or`",
            TokenKind::KwNot => "`not`",
            TokenKind::KwDefer => "`defer`",
            TokenKind::KwErrDefer => "`errdefer`",
            TokenKind::KwOkDefer => "`okdefer`",
            TokenKind::KwSelect => "`select`",
            TokenKind::KwLemma => "`lemma`",
            TokenKind::KwApply => "`apply`",
            TokenKind::LParen => "`(`",
            TokenKind::RParen => "`)`",
            TokenKind::LBracket => "`[`",
            TokenKind::RBracket => "`]`",
            TokenKind::LBrace => "`{`",
            TokenKind::RBrace => "`}`",
            TokenKind::Comma => "`,`",
            TokenKind::Semicolon => "`;`",
            TokenKind::Colon => "`:`",
            TokenKind::At => "`@`",
            TokenKind::Hash => "`#`",
            TokenKind::Dot => "`.`",
            TokenKind::DotDot => "`..`",
            TokenKind::DotDotEq => "`..=`",
            TokenKind::DotDotDot => "`...`",
            TokenKind::Question => "`?`",
            TokenKind::Question2 => "`??`",
            TokenKind::Plus => "`+`",
            TokenKind::Minus => "`-`",
            TokenKind::Star => "`*`",
            TokenKind::StarDot(_) => "`*.`",
            TokenKind::Slash => "`/`",
            TokenKind::Percent => "`%`",
            TokenKind::Eq => "`=`",
            TokenKind::PlusEq => "`+=`",
            TokenKind::MinusEq => "`-=`",
            TokenKind::StarEq => "`*=`",
            TokenKind::SlashEq => "`/=`",
            TokenKind::PercentEq => "`%=`",
            TokenKind::EqEq => "`==`",
            TokenKind::BangEq => "`!=`",
            TokenKind::Lt => "`<`",
            TokenKind::Le => "`<=`",
            TokenKind::Gt => "`>`",
            TokenKind::Ge => "`>=`",
            TokenKind::Bang => "`!`",
            TokenKind::AmpAmp => "`&&`",
            TokenKind::PipePipe => "`||`",
            TokenKind::Pipe => "`|`",
            TokenKind::Amp => "`&`",
            TokenKind::Caret => "`^`",
            TokenKind::Shl => "`<<`",
            TokenKind::Shr => "`>>`",
            TokenKind::Tilde => "`~`",
            TokenKind::AmpEq => "`&=`",
            TokenKind::PipeEq => "`|=`",
            TokenKind::CaretEq => "`^=`",
            TokenKind::ShlEq => "`<<=`",
            TokenKind::ShrEq => "`>>=`",
            TokenKind::FatArrow => "`=>`",
            TokenKind::Arrow => "`->`",
            TokenKind::Implies => "`==>`",
            TokenKind::Iff => "`<==>`",
            TokenKind::Newline => "newline",
            TokenKind::Eof => "end of file",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::lex;
    use super::*;

    fn kinds(src: &str) -> Vec<TokenKind> {
        let toks = lex(src).unwrap();
        toks.into_iter()
            .filter(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Eof))
            .map(|t| t.kind)
            .collect()
    }

    #[test]
    fn int_literals() {
        assert_eq!(kinds("42"), vec![TokenKind::Int(42)]);
        assert_eq!(kinds("0xFF"), vec![TokenKind::Int(0xFF)]);
        assert_eq!(kinds("0b1010"), vec![TokenKind::Int(0b1010)]);
        assert_eq!(kinds("0o755"), vec![TokenKind::Int(0o755)]);
        assert_eq!(kinds("1_000"), vec![TokenKind::Int(1000)]);
    }

    #[test]
    fn float_literals() {
        let TokenKind::Float(v) = &kinds("3.14")[0] else {
            panic!()
        };
        assert!((v - 3.14).abs() < 1e-9);
        let TokenKind::Float(v) = &kinds("1e3")[0] else {
            panic!()
        };
        assert!((v - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn strings() {
        assert_eq!(kinds(r#""hello""#), vec![TokenKind::Str { text: "hello".into(), escaped_dollars: Box::default() }]);
        assert_eq!(
            kinds(r#""hi\nyou""#),
            vec![TokenKind::Str { text: "hi\nyou".into(), escaped_dollars: Box::default() }]
        );
    }

    #[test]
    fn js_block_value_is_text_as_written() {
        let toks = lex("ro s = js! {\n  const t = `${a} / ${`x`}`}`\n  if (a) {\n    b()\n  }\n}\nprintln(s)\n").unwrap();
        let kinds: Vec<TokenKind> = toks.iter().map(|t| t.kind.clone()).collect();
        assert!(matches!(&kinds[0], TokenKind::KwRo));
        let TokenKind::JsBlock(body) = &kinds[3] else {
            panic!("{kinds:?}")
        };
        assert_eq!(
            body,
            "  const t = `${a} / ${`x`}`}`\n  if (a) {\n    b()\n  }\n"
        );
        assert_eq!(kinds[4], TokenKind::Newline);
        assert_eq!(kinds[5], TokenKind::Ident("println".into()));
    }

    #[test]
    fn js_block_empty_and_crlf() {
        let TokenKind::JsBlock(body) = &kinds("js! {\r\n  a\r\n}\r\n")[0] else {
            panic!()
        };
        assert_eq!(body, "  a\n");
        // A CRLF blank line is a blank line; `\r` not followed by `\n` is text.
        let TokenKind::JsBlock(body) = &kinds("js! {\r\n  a\r\n\r\n}\r\n")[0] else {
            panic!()
        };
        assert_eq!(body, "  a\n\n");
        let TokenKind::JsBlock(body) = &kinds("js! {\n  a\rb\n}")[0] else {
            panic!()
        };
        assert_eq!(body, "  a\rb\n");
        // An empty block is the empty string.
        let TokenKind::JsBlock(body) = &kinds("js! {\n}")[0] else {
            panic!()
        };
        assert_eq!(body, "");
    }

    #[test]
    fn js_block_resumes_nova_after_closing_brace() {
        let kinds = kinds("f(js! {\n  x\n}, 2)");
        assert_eq!(
            kinds,
            vec![
                TokenKind::Ident("f".into()),
                TokenKind::LParen,
                TokenKind::JsBlock("  x\n".into()),
                TokenKind::Comma,
                TokenKind::Int(2),
                TokenKind::RParen,
            ]
        );
    }

    #[test]
    fn js_name_stays_free() {
        assert_eq!(kinds("js(1)"), vec![TokenKind::Ident("js".into()), TokenKind::LParen, TokenKind::Int(1), TokenKind::RParen]);
        // `js!` without a brace and `js!!` are not the block.
        assert_eq!(
            kinds("js!"),
            vec![TokenKind::Ident("js".into()), TokenKind::Bang]
        );
        assert_eq!(
            kinds("js! 5"),
            vec![
                TokenKind::Ident("js".into()),
                TokenKind::Bang,
                TokenKind::Int(5)
            ]
        );
        assert_eq!(kinds("js!!")[1], TokenKind::Bang);
        // `js!! {` is `js`, the operator `!!` (D85) and a brace -- not a block.
        assert_eq!(
            kinds("js!! {\n  x\n}"),
            vec![
                TokenKind::Ident("js".into()),
                TokenKind::Bang,
                TokenKind::Bang,
                TokenKind::LBrace,
                TokenKind::Ident("x".into()),
                TokenKind::RBrace,
            ]
        );
    }

    #[test]
    fn js_block_diagnostics() {
        let cases: [(&str, &str); 5] = [
            ("js! { x\n}", "[E_JS_OPENER_TRAILING]"),
            ("js! {\n\tx\n}", "[E_JS_TAB_INDENT]"),
            ("js! {\nx\n}", "[E_JS_CONTENT_INDENT]"),
            ("  js! {\n    x\n}", "[E_JS_CLOSE_INDENT]"),
            ("js! {\n  x\n", "[E_JS_UNTERMINATED]"),
        ];
        for (src, code) in cases {
            let err = lex(src).err().unwrap_or_else(|| panic!("{src:?} must fail"));
            assert!(err.message.starts_with(code), "{src:?}: {}", err.message);
        }
        // A closing brace deeper than the block is text; whitespace-only
        // lines are text at any indentation.
        let TokenKind::JsBlock(body) = &kinds("js! {\n  }\n\n}")[0] else {
            panic!()
        };
        assert_eq!(body, "  }\n\n");
    }

    #[test]
    fn backtick() {
        assert_eq!(
            kinds("`SELECT 1`"),
            vec![TokenKind::Backtick("SELECT 1".into())]
        );
    }

    #[test]
    fn keywords_vs_idents() {
        assert!(matches!(kinds("fn")[0], TokenKind::KwFn));
        let TokenKind::Ident(name) = &kinds("foo")[0] else {
            panic!()
        };
        assert_eq!(name, "foo");
    }

    #[test]
    fn operators() {
        let toks = kinds("a + b == c => d");
        assert_eq!(
            toks,
            vec![
                TokenKind::Ident("a".into()),
                TokenKind::Plus,
                TokenKind::Ident("b".into()),
                TokenKind::EqEq,
                TokenKind::Ident("c".into()),
                TokenKind::FatArrow,
                TokenKind::Ident("d".into()),
            ]
        );
    }

    #[test]
    fn dot_variants() {
        let toks = kinds("a.b 0..5 ...rest");
        assert_eq!(
            toks,
            vec![
                TokenKind::Ident("a".into()),
                TokenKind::Dot,
                TokenKind::Ident("b".into()),
                TokenKind::Int(0),
                TokenKind::DotDot,
                TokenKind::Int(5),
                TokenKind::DotDotDot,
                TokenKind::Ident("rest".into()),
            ]
        );
    }

    #[test]
    fn comments_skipped() {
        assert_eq!(
            kinds("a // line comment\n+ b"),
            vec![
                TokenKind::Ident("a".into()),
                TokenKind::Plus,
                TokenKind::Ident("b".into()),
            ]
        );
    }

    #[test]
    fn newline_preserved() {
        let toks = lex("a\nb").unwrap();
        // Newline должен сохраняться (D49 — разделитель statement'ов)
        let any_newline = toks.iter().any(|t| matches!(t.kind, TokenKind::Newline));
        assert!(any_newline);
    }
}
