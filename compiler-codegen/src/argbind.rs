//! Plan 46 (D102): argument binding — сопоставление call-site аргументов
//! (позиционных + именованных) с параметрами callee.
//!
//! **Единая логика** для двух потребителей:
//! - `types::check_module` — diagnostics (Ф.1): unknown name, double-bind,
//!   missing required, positional-after-named.
//! - `codegen::emit_c` — раскладка named → positional + вставка defaults
//!   (Ф.2).
//!
//! Это не упрощение под bootstrap — это правильная архитектура: одна
//! функция сопоставления, два потребителя, нет дублирования правил D102.

use crate::ast::{CallArg, Param};
use crate::diag::Span;

/// Чем связан один параметр callee после binding'а.
#[derive(Debug, Clone, PartialEq)]
pub enum ArgBinding {
    /// Связан с `args[idx]` — позиционный аргумент.
    Positional(usize),
    /// Связан с `args[idx]` — именованный аргумент (`name: expr`).
    Named(usize),
    /// Параметр опущен на call-site — использовать `Param.default`.
    Default,
    /// Variadic-параметр: собирает `args[indices]` (позиционные/spread,
    /// оставшиеся после regular-параметров). Пустой Vec = пустой пакет.
    Variadic(Vec<usize>),
    /// D529: preserve every trailing operand as a separate position.
    StaticPack(Vec<usize>),
}

impl ArgBinding {
    /// The single supplied operand, if any. Defaults and packs are distinct.
    pub(crate) fn supplied<'a>(&self, args: &'a [CallArg]) -> Option<&'a CallArg> {
        match self {
            Self::Positional(i) | Self::Named(i) => args.get(*i),
            Self::Default | Self::Variadic(_) | Self::StaticPack(_) => None,
        }
    }
}

/// Ошибка binding'а. Несёт `Span` для diagnostic'а.
#[derive(Debug, Clone)]
pub enum BindError {
    /// Позиционный аргумент после именованного — D102 запрещает.
    PositionalAfterNamed { span: Span },
    /// Именованный аргумент с именем, которого нет среди параметров.
    /// `suggestion` — closest match по Levenshtein (≤2 distance или ≤len/3),
    /// `None` если нет похожего. Plan 50 Ф.6.1 AI-first "did you mean".
    UnknownParam { name: String, span: Span, suggestion: Option<String> },
    /// Параметр связан дважды (позиционно И по имени).
    DuplicateParam { name: String, span: Span },
    RepeatedName { name: String, span: Span },
    /// Обязательный параметр (без default) не передан.
    MissingRequired { name: String },
    /// Именованный аргумент для variadic-параметра — D102 запрещает.
    NamedForVariadic { name: String, span: Span },
    /// Позиционных аргументов больше чем параметров (не variadic callee).
    TooManyPositional { expected: usize, got: usize, span: Span },
    /// `...spread` в не-variadic позиции.
    SpreadInNonVariadic { span: Span },
    RuntimeSpreadInStaticPack { span: Span },
}

impl BindError {
    pub fn message(&self) -> String {
        match self {
            BindError::PositionalAfterNamed { .. } =>
                "позиционный аргумент не может идти после именованного (D102)".to_string(),
            BindError::UnknownParam { name, suggestion, .. } => {
                let hint = match suggestion {
                    Some(s) => format!(" (did you mean `{}:`?)", s),
                    None => String::new(),
                };
                format!("именованный аргумент `{}` — нет такого параметра{}", name, hint)
            }
            BindError::RepeatedName { name, .. } =>
                format!("[E_DUPLICATE_NAMED_ARGUMENT] named argument `{}` was supplied more than once (D102)", name),
            BindError::DuplicateParam { name, .. } =>
                format!("параметр `{}` связан дважды (позиционно и по имени)", name),
            BindError::MissingRequired { name } =>
                format!("обязательный параметр `{}` не передан", name),
            BindError::NamedForVariadic { name, .. } =>
                format!("именованный аргумент `{}` недопустим для variadic-параметра (D102)", name),
            BindError::TooManyPositional { expected, got, .. } =>
                format!("слишком много позиционных аргументов: ожидалось {}, передано {}", expected, got),
            BindError::RuntimeSpreadInStaticPack { .. } =>
                "a runtime vector spread cannot supply a static pack (D529)".to_string(),
            BindError::SpreadInNonVariadic { .. } =>
                "`...spread` допустим только для variadic-параметра".to_string(),
        }
    }

    pub fn span(&self) -> Span {
        match self {
            BindError::PositionalAfterNamed { span }
            | BindError::UnknownParam { span, .. }
            | BindError::RepeatedName { span, .. }
            | BindError::DuplicateParam { span, .. }
            | BindError::NamedForVariadic { span, .. }
            | BindError::TooManyPositional { span, .. }
            | BindError::SpreadInNonVariadic { span }
            | BindError::RuntimeSpreadInStaticPack { span } => *span,
            BindError::MissingRequired { .. } => Span::dummy(),
        }
    }
}

/// Plan 46 (D102): сопоставить call-site аргументы с параметрами callee.
///
/// Возвращает `Vec<ArgBinding>` длиной `params.len()` — для каждого
/// параметра, чем он связан. Порядок результата = порядок параметров
/// (call-order для codegen).
///
/// Алгоритм:
/// 1. Split args: позиционный префикс (Item/Spread) + именованный
///    суффикс (Named). Позиционный после именованного → ошибка.
/// 2. Regular-параметры (все кроме variadic) связываются: сначала
///    позиционно по индексу, потом по имени, потом default.
/// 3. Variadic-параметр (если есть, всегда последний) собирает
///    оставшиеся позиционные args.
/// 4. Проверки: unknown named, double-bind, named-for-variadic,
///    missing required, too-many-positional.
pub fn bind_call_args(
    params: &[Param],
    args: &[CallArg],
) -> Result<Vec<ArgBinding>, BindError> {
    // --- Шаг 1: split на позиционный префикс + именованный суффикс. ---
    let mut positional: Vec<usize> = Vec::new();
    let mut named: Vec<usize> = Vec::new();
    let mut seen_named = false;
    for (i, a) in args.iter().enumerate() {
        match a {
            CallArg::Named { .. } => {
                seen_named = true;
                named.push(i);
            }
            CallArg::Item(_) | CallArg::Spread(_) => {
                if seen_named {
                    return Err(BindError::PositionalAfterNamed {
                        span: a.expr().span,
                    });
                }
                positional.push(i);
            }
        }
    }

    // --- variadic detection: только последний параметр может быть. ---
    let has_variadic = params.last().map_or(false, |p| p.is_variadic);
    let has_static_pack = params.last().is_some_and(|p| p.is_static_pack);
    let has_tail = has_variadic || has_static_pack;
    let regular_count = if has_tail { params.len() - 1 } else { params.len() };

    // --- Early unknown-named check: каждый именованный аргумент обязан
    // соответствовать имени какого-то параметра. Проверяем ДО missing-
    // required — unknown name более специфичная ошибка (D102 правило 5).
    let mut supplied = std::collections::HashSet::new();
    for &ni in &named {
        let arg_name = args[ni].arg_name().unwrap_or("");
        if !supplied.insert(arg_name) {
            return Err(BindError::RepeatedName {
                name: arg_name.to_string(),
                span: args[ni].expr().span,
            });
        }
        if !params.iter().any(|p| p.name == arg_name) {
            // Plan 50 Ф.6.1: closest match через Levenshtein для "did you mean".
            let suggestion = closest_param_name(arg_name, params);
            return Err(BindError::UnknownParam {
                name: arg_name.to_string(),
                span: args[ni].expr().span,
                suggestion,
            });
        }
    }

    // --- Шаг 2: bind regular-параметры. ---
    let mut bindings: Vec<ArgBinding> = Vec::with_capacity(params.len());
    // Отслеживаем какие named args уже использованы (для unknown detection).
    let mut named_used: Vec<bool> = vec![false; named.len()];

    for (pi, param) in params.iter().take(regular_count).enumerate() {
        if pi < positional.len() {
            // Позиционно связан. Проверим что не дублируется по имени.
            if let Some(ni_pos) = named.iter().position(|&ni| {
                args[ni].arg_name() == Some(param.name.as_str())
            }) {
                named_used[ni_pos] = true; // mark — чтобы не упало unknown
                return Err(BindError::DuplicateParam {
                    name: param.name.clone(),
                    span: args[named[ni_pos]].expr().span,
                });
            }
            bindings.push(ArgBinding::Positional(positional[pi]));
        } else {
            // Не хватило позиционных — ищем named по имени.
            if let Some(ni_pos) = named.iter().position(|&ni| {
                args[ni].arg_name() == Some(param.name.as_str())
            }) {
                named_used[ni_pos] = true;
                bindings.push(ArgBinding::Named(named[ni_pos]));
            } else if param.default.is_some() {
                bindings.push(ArgBinding::Default);
            } else {
                return Err(BindError::MissingRequired {
                    name: param.name.clone(),
                });
            }
        }
    }

    // --- Шаг 3: variadic-параметр собирает оставшиеся позиционные. ---
    if has_tail {
        let variadic_param = &params[params.len() - 1];
        // Named для variadic — запрещено (D102).
        if let Some(ni_pos) = named.iter().position(|&ni| {
            args[ni].arg_name() == Some(variadic_param.name.as_str())
        }) {
            return Err(BindError::NamedForVariadic {
                name: variadic_param.name.clone(),
                span: args[named[ni_pos]].expr().span,
            });
        }
        // Оставшиеся позиционные (после regular_count) → в variadic.
        let var_indices: Vec<usize> = if positional.len() > regular_count {
            positional[regular_count..].to_vec()
        } else {
            Vec::new()
        };
        if has_static_pack {
            if let Some(spread) = positional.iter().map(|&i| &args[i]).find(|arg| arg.is_spread()) {
                return Err(BindError::RuntimeSpreadInStaticPack { span: spread.expr().span });
            }
            bindings.push(ArgBinding::StaticPack(var_indices));
        } else {
            bindings.push(ArgBinding::Variadic(var_indices));
        }
    } else {
        // Не variadic: лишние позиционные — ошибка.
        if positional.len() > regular_count {
            let extra_span = args[positional[regular_count]].expr().span;
            return Err(BindError::TooManyPositional {
                expected: regular_count,
                got: positional.len(),
                span: extra_span,
            });
        }
        // Spread в не-variadic вызов — ошибка (нет variadic-параметра).
        for &pi in &positional {
            if args[pi].is_spread() {
                return Err(BindError::SpreadInNonVariadic {
                    span: args[pi].expr().span,
                });
            }
        }
    }

    // --- Шаг 4: unknown named — любой named, не привязанный к параметру. ---
    for (ni_pos, &arg_idx) in named.iter().enumerate() {
        if !named_used[ni_pos] {
            let name = args[arg_idx].arg_name().unwrap_or("").to_string();
            let suggestion = closest_param_name(&name, params);
            return Err(BindError::UnknownParam {
                name,
                span: args[arg_idx].expr().span,
                suggestion,
            });
        }
    }

    Ok(bindings)
}

/// Plan 50 Ф.6.1: найти ближайший по Levenshtein-distance параметр.
/// Threshold: 1 для имён длины ≤2, 2 для остальных (typical typos: missing,
/// extra, transposed char). Если несколько кандидатов — самый близкий;
/// при ничьей — первый встреченный (стабильный по AST-порядку).
fn closest_param_name(needle: &str, params: &[Param]) -> Option<String> {
    let max_dist = if needle.len() <= 2 { 1 } else { 2 };
    let mut best: Option<(usize, &str)> = None;
    for p in params {
        let d = levenshtein(needle, &p.name);
        if d > max_dist { continue; }
        match best {
            None => best = Some((d, &p.name)),
            Some((bd, _)) if d < bd => best = Some((d, &p.name)),
            _ => {}
        }
    }
    best.map(|(_, name)| name.to_string())
}

/// Classic Levenshtein edit-distance — O(m*n) time, O(min(m,n)) space.
/// Используется для "did you mean" suggestions; не perf-critical.
fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() { return b.len(); }
    if b.is_empty() { return a.len(); }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr: Vec<usize> = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        curr[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            curr[j] = std::cmp::min(
                std::cmp::min(curr[j - 1] + 1, prev[j] + 1),
                prev[j - 1] + cost,
            );
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ast::{Expr, ExprKind, Item}, parser};

    fn params(src: &str) -> Vec<Param> {
        let module = parser::parse(src).expect("function declaration");
        let Item::Fn(fun) = &module.items[0] else { panic!("expected function") };
        fun.params.clone()
    }

    fn operand(name: &str) -> Expr {
        Expr::new(ExprKind::Ident(name.to_string()), Span::dummy())
    }

    #[test]
    fn d529_static_pack_keeps_source_positions() {
        let params = params("fn example(first T, rest ...U) -> int => 0\n");
        let args = ["head", "str_arg", "bool_arg"].map(|name| CallArg::Item(operand(name)));
        assert_eq!(
            bind_call_args(&params, &args).unwrap(),
            [ArgBinding::Positional(0), ArgBinding::StaticPack(vec![1, 2])]
        );
        assert_eq!(
            bind_call_args(&params, &args[..1]).unwrap(),
            [ArgBinding::Positional(0), ArgBinding::StaticPack(vec![])]
        );
    }

    #[test]
    fn d529_runtime_spread_keeps_its_d69_meaning() {
        let spread = [CallArg::Spread(operand("values"))];
        assert!(matches!(
            bind_call_args(&params("fn packs(rest ...U) -> int => 0\n"), &spread),
            Err(BindError::RuntimeSpreadInStaticPack { .. })
        ));
        assert_eq!(
            bind_call_args(&params("fn vector(...rest []T) -> int => 0\n"), &spread).unwrap(),
            [ArgBinding::Variadic(vec![0])]
        );
    }
}
