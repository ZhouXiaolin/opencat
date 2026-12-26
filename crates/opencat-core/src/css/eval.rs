
use std::collections::HashMap;

use lightningcss::properties::Property;
use lightningcss::properties::custom::{
    Function, Token, TokenList, TokenOrValue, UnparsedProperty, Variable,
};
use lightningcss::stylesheet::{ParserOptions, PrinterOptions};
use lightningcss::traits::Parse;
use lightningcss::traits::ToCss;
use lightningcss::values::color::{CssColor, HueInterpolationMethod, OKLAB, SRGB};
use lightningcss::values::length::LengthValue;
use lightningcss::vendor_prefix::VendorPrefix;

use super::EvalContext;

pub trait VarSource {
    fn var(&self, key: &str) -> Option<&TokenList<'static>>;
}

impl VarSource for HashMap<String, TokenList<'static>> {
    fn var(&self, key: &str) -> Option<&TokenList<'static>> {
        self.get(key)
    }
}

pub fn resolve_to_typed<V: VarSource + ?Sized>(
    prop: &Property<'static>,
    vars: &V,
    ctx: &EvalContext,
) -> Vec<Property<'static>> {
    match prop {
        Property::Unparsed(unparsed) => resolve_unparsed(unparsed, vars, ctx)
            .into_iter()
            .flat_map(expand_shorthand)
            .collect(),
        other => expand_shorthand(other.clone()),
    }
}

fn expand_shorthand(prop: Property<'static>) -> Vec<Property<'static>> {
    match prop {
        Property::PlaceItems(v) => vec![
            Property::AlignItems(v.align, VendorPrefix::None),
            Property::JustifyItems(v.justify),
        ],
        Property::PlaceContent(v) => vec![
            Property::AlignContent(v.align, VendorPrefix::None),
            Property::JustifyContent(v.justify, VendorPrefix::None),
        ],
        Property::PlaceSelf(v) => vec![
            Property::AlignSelf(v.align, VendorPrefix::None),
            Property::JustifySelf(v.justify),
        ],
        Property::GridRow(v) => vec![Property::GridRowStart(v.start), Property::GridRowEnd(v.end)],
        Property::GridColumn(v) => {
            vec![
                Property::GridColumnStart(v.start),
                Property::GridColumnEnd(v.end),
            ]
        }
        Property::GridArea(v) => vec![
            Property::GridRowStart(v.row_start),
            Property::GridColumnStart(v.column_start),
            Property::GridRowEnd(v.row_end),
            Property::GridColumnEnd(v.column_end),
        ],
        Property::BorderTop(v) => vec![
            Property::BorderTopWidth(v.width),
            Property::BorderTopStyle(v.style),
            Property::BorderTopColor(v.color),
        ],
        Property::BorderRight(v) => vec![
            Property::BorderRightWidth(v.width),
            Property::BorderRightStyle(v.style),
            Property::BorderRightColor(v.color),
        ],
        Property::BorderBottom(v) => vec![
            Property::BorderBottomWidth(v.width),
            Property::BorderBottomStyle(v.style),
            Property::BorderBottomColor(v.color),
        ],
        Property::BorderLeft(v) => vec![
            Property::BorderLeftWidth(v.width),
            Property::BorderLeftStyle(v.style),
            Property::BorderLeftColor(v.color),
        ],
        Property::Font(v) => vec![
            Property::FontFamily(v.family),
            Property::FontSize(v.size),
            Property::FontStyle(v.style),
            Property::FontWeight(v.weight),
            Property::LineHeight(v.line_height),
        ],
        other => vec![other],
    }
}

fn resolve_unparsed<V: VarSource + ?Sized>(
    unparsed: &UnparsedProperty<'static>,
    vars: &V,
    ctx: &EvalContext,
) -> Vec<Property<'static>> {
    let Some(literal) = eval_token_list(&unparsed.value, vars, ctx, 0) else {
        log::debug!(
            "css: {} 无法求值（var 缺失或不可化简），已丢弃",
            unparse_name(unparsed)
        );
        return Vec::new();
    };
    let Some(text) = serialize_tokens(&literal) else {
        super::warn_dedup(format!(
            "css: {} 含不可序列化 token，已丢弃",
            unparse_name(unparsed)
        ));
        return Vec::new();
    };
    let leaked: &'static str = Box::leak(text.clone().into_boxed_str());
    match Property::parse_string(
        unparsed.property_id.clone(),
        leaked,
        ParserOptions::default(),
    ) {
        Ok(typed) => vec![typed],
        Err(_) => {
            super::warn_dedup(format!(
                "css: {} 值 {:?} 无法解析，已丢弃",
                unparse_name(unparsed),
                text
            ));
            Vec::new()
        }
    }
}

fn unparse_name(unparsed: &UnparsedProperty<'static>) -> String {
    match unparsed
        .property_id
        .to_css_string(PrinterOptions::default())
    {
        Ok(name) => name,
        Err(_) => "<prop>".into(),
    }
}

fn substitute_vars<V: VarSource + ?Sized>(
    tokens: &TokenList<'static>,
    vars: &V,
    ctx: &EvalContext,
    depth: u8,
) -> Option<TokenList<'static>> {
    if depth > 32 {
        return None;
    }
    let mut out = Vec::with_capacity(tokens.0.len());
    for item in &tokens.0 {
        match item {
            TokenOrValue::Var(var) => {
                out.extend(lookup_var(var, vars, ctx, depth)?.0);
            }
            TokenOrValue::Function(func) => {
                out.push(TokenOrValue::Function(Function {
                    name: func.name.clone(),
                    arguments: substitute_vars(&func.arguments, vars, ctx, depth)?,
                }));
            }
            other => out.push(other.clone()),
        }
    }
    Some(TokenList(out))
}

fn eval_token_list<V: VarSource + ?Sized>(
    tokens: &TokenList<'static>,
    vars: &V,
    ctx: &EvalContext,
    depth: u8,
) -> Option<TokenList<'static>> {
    let substituted = substitute_vars(tokens, vars, ctx, depth)?;
    let mut out = Vec::with_capacity(substituted.0.len());
    for item in substituted.0 {
        match item {
            TokenOrValue::Function(func) => match func.name.0.as_ref() {
                "calc" => out.push(eval_calc(&func.arguments, ctx)?),
                "color-mix" => out.push(TokenOrValue::Token(eval_color_mix(&func.arguments)?)),
                _ => {
                    let arguments = eval_token_list(&func.arguments, vars, ctx, depth + 1)?;
                    out.push(TokenOrValue::Function(Function {
                        name: func.name,
                        arguments,
                    }));
                }
            },
            TokenOrValue::Color(color) => {
                out.push(TokenOrValue::Token(rgba_token(css_color_to_f32(&color)?)));
            }
            other => out.push(other),
        }
    }
    Some(TokenList(out))
}

fn lookup_var<V: VarSource + ?Sized>(
    var: &Variable<'static>,
    vars: &V,
    ctx: &EvalContext,
    depth: u8,
) -> Option<TokenList<'static>> {
    let key = var.name.ident.0.trim_start_matches("--");
    if let Some(value) = vars.var(key)
        && !is_guaranteed_invalid(value)
    {
        return substitute_vars(value, vars, ctx, depth + 1);
    }
    match &var.fallback {
        Some(fallback) => substitute_vars(fallback, vars, ctx, depth + 1),
        None => None,
    }
}

fn is_guaranteed_invalid(tokens: &TokenList<'static>) -> bool {
    matches!(
        tokens.0.as_slice(),
        [TokenOrValue::Token(Token::Ident(name))] if name.eq_ignore_ascii_case("initial")
    )
}

fn eval_color_mix(args: &TokenList<'static>) -> Option<Token<'static>> {
    let coerced: Vec<TokenOrValue<'static>> = args
        .0
        .iter()
        .filter(|t| !matches!(t, TokenOrValue::Token(Token::WhiteSpace(_))))
        .map(|t| match t {
            TokenOrValue::Function(f) if is_color_function(f.name.0.as_ref()) => {
                let inner = serialize_tokens(&f.arguments)?;
                let text = format!("{}({})", f.name.0.as_ref(), inner);
                CssColor::parse_string(&text).ok().map(TokenOrValue::Color)
            }
            other => Some(other.clone()),
        })
        .collect::<Option<Vec<_>>>()?;
    let items = &coerced;
    let space = match (items.first(), items.get(1)) {
        (
            Some(TokenOrValue::Token(Token::Ident(i))),
            Some(TokenOrValue::Token(Token::Ident(s))),
        ) if i.eq_ignore_ascii_case("in") => s.to_ascii_lowercase(),
        _ => return None,
    };
    let rest = match items.get(2) {
        Some(TokenOrValue::Token(Token::Comma)) => &items[3..],
        _ => return None,
    };

    let sep = rest
        .iter()
        .position(|t| matches!(t, TokenOrValue::Token(Token::Comma)))?;
    let (c1, w1) = parse_color_with_weight(&rest[..sep])?;
    let (c2, w2) = parse_color_with_weight(&rest[sep + 1..])?;
    let (w1, w2) = match (w1, w2) {
        (Some(a), Some(b)) if a + b > 0.0 => (a / (a + b), b / (a + b)),
        (Some(a), None) => (a, (1.0 - a).max(0.0)),
        (None, Some(b)) => ((1.0 - b).max(0.0), b),
        _ => (0.5, 0.5),
    };
    let mixed = match space.as_str() {
        "oklab" => c1.interpolate::<OKLAB>(w1, &c2, w2, HueInterpolationMethod::Shorter),
        "srgb" => c1.interpolate::<SRGB>(w1, &c2, w2, HueInterpolationMethod::Shorter),
        _ => return None, // hsl/lch 等混合空间按需再扩
    }
    .ok()?;
    let rgba = mixed.to_rgb().ok()?;
    let CssColor::RGBA(rgba) = rgba else {
        return None;
    };
    Some(rgba_token([
        rgba.red as f32 / 255.0,
        rgba.green as f32 / 255.0,
        rgba.blue as f32 / 255.0,
        rgba.alpha as f32 / 255.0,
    ]))
}

fn is_color_function(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "rgb" | "rgba" | "hsl" | "hsla" | "hwb" | "lab" | "lch" | "oklab" | "oklch"
    )
}

fn parse_color_with_weight(tokens: &[TokenOrValue<'static>]) -> Option<(CssColor, Option<f32>)> {
    let mut color: Option<CssColor> = None;
    let mut weight: Option<f32> = None;
    for t in tokens {
        match t {
            TokenOrValue::Color(c) => color = Some(c.clone()),
            TokenOrValue::Token(Token::Ident(i)) if i.eq_ignore_ascii_case("transparent") => {
                color = Some(CssColor::RGBA(lightningcss::values::color::RGBA {
                    red: 0,
                    green: 0,
                    blue: 0,
                    alpha: 0,
                }))
            }
            TokenOrValue::Token(Token::Percentage { unit_value, .. }) => weight = Some(*unit_value),
            TokenOrValue::Token(Token::WhiteSpace(_)) => {}
            _ => return None,
        }
    }
    Some((color?, weight))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum CV {
    Num(f32),
    Px(f32),
    Pct(f32),
    Deg(f32),
}

impl CV {
    fn kind(self) -> u8 {
        match self {
            CV::Num(_) => 0,
            CV::Px(_) => 1,
            CV::Pct(_) => 2,
            CV::Deg(_) => 3,
        }
    }
}

fn eval_calc(tokens: &TokenList<'static>, ctx: &EvalContext) -> Option<TokenOrValue<'static>> {
    let items_vec: Vec<TokenOrValue<'static>> = tokens
        .0
        .iter()
        .filter(|t| !matches!(t, TokenOrValue::Token(Token::WhiteSpace(_))))
        .cloned()
        .collect();
    let items = &items_vec;
    let mut pos = 0usize;

    fn parse_operand(
        items: &[TokenOrValue<'static>],
        pos: &mut usize,
        ctx: &EvalContext,
    ) -> Option<CV> {
        let item = items.get(*pos)?;
        *pos += 1;
        match item {
            TokenOrValue::Token(Token::Number { value, .. }) => Some(CV::Num(*value)),
            TokenOrValue::Token(Token::Percentage { unit_value, .. }) => Some(CV::Pct(*unit_value)),
            TokenOrValue::Token(Token::Dimension { value, unit, .. }) => {
                if let Some(deg) = dimension_to_deg(*value, unit) {
                    return Some(CV::Deg(deg));
                }
                let px = dimension_to_px(*value, unit, ctx)?;
                Some(CV::Px(px))
            }
            TokenOrValue::Length(len) => Some(CV::Px(length_to_px(len.clone(), ctx)?)),
            TokenOrValue::Token(Token::ParenthesisBlock) => {
                let mut depth = 0usize;
                let inner_end = items[*pos..].iter().position(|t| match t {
                    TokenOrValue::Token(Token::ParenthesisBlock) => {
                        depth += 1;
                        false
                    }
                    TokenOrValue::Token(Token::CloseParenthesis) if depth == 0 => true,
                    TokenOrValue::Token(Token::CloseParenthesis) => {
                        depth -= 1;
                        false
                    }
                    _ => false,
                })?;
                let inner = TokenList(items[*pos..*pos + inner_end].to_vec());
                *pos += inner_end + 1;
                calc_result_operand(eval_calc(&inner, ctx)?, ctx)
            }
            TokenOrValue::Function(func) if func.name.0.eq_ignore_ascii_case("calc") => {
                calc_result_operand(eval_calc(&func.arguments, ctx)?, ctx)
            }
            _ => None,
        }
    }

    fn calc_result_operand(value: TokenOrValue<'static>, ctx: &EvalContext) -> Option<CV> {
        match value {
            TokenOrValue::Token(Token::Number { value, .. }) => Some(CV::Num(value)),
            TokenOrValue::Token(Token::Percentage { unit_value, .. }) => Some(CV::Pct(unit_value)),
            TokenOrValue::Token(Token::Dimension { value, unit, .. }) => {
                dimension_to_deg(value, &unit).map(CV::Deg)
            }
            TokenOrValue::Length(l) => Some(CV::Px(length_to_px(l, ctx)?)),
            _ => None,
        }
    }

    fn apply(op: char, a: CV, b: CV) -> Option<CV> {
        match op {
            '+' | '-' => {
                if a.kind() != b.kind() {
                    return None; // px/% 混合运算不化简（NodeStyle 无处安放）
                }
                let sign = if op == '+' { 1.0 } else { -1.0 };
                Some(match (a, b) {
                    (CV::Num(x), CV::Num(y)) => CV::Num(x + sign * y),
                    (CV::Px(x), CV::Px(y)) => CV::Px(x + sign * y),
                    (CV::Pct(x), CV::Pct(y)) => CV::Pct(x + sign * y),
                    (CV::Deg(x), CV::Deg(y)) => CV::Deg(x + sign * y),
                    _ => None?,
                })
            }
            '*' => {
                let (v, k) = match (a, b) {
                    (CV::Num(k), other) => (other, k),
                    (other, CV::Num(k)) => (other, k),
                    _ => return None,
                };
                Some(scale(v, k))
            }
            '/' => {
                let CV::Num(d) = b else { return None };
                if d == 0.0 {
                    return None;
                }
                Some(scale(a, 1.0 / d))
            }
            _ => None,
        }
    }

    fn scale(v: CV, k: f32) -> CV {
        match v {
            CV::Num(x) => CV::Num(x * k),
            CV::Px(x) => CV::Px(x * k),
            CV::Pct(x) => CV::Pct(x * k),
            CV::Deg(x) => CV::Deg(x * k),
        }
    }

    let mut lhs = parse_operand(items, &mut pos, ctx)?;
    while pos < items.len() {
        let Some(TokenOrValue::Token(Token::Delim(op))) = items.get(pos) else {
            return None;
        };
        let op = *op;
        pos += 1;
        let rhs = parse_operand(items, &mut pos, ctx)?;
        let mut pending_rhs = rhs;
        while pos < items.len() {
            let Some(TokenOrValue::Token(Token::Delim(next_op))) = items.get(pos) else {
                break;
            };
            if !matches!(next_op, '*' | '/') {
                break;
            }
            let nop = *next_op;
            pos += 1;
            let next_rhs = parse_operand(items, &mut pos, ctx)?;
            pending_rhs = apply(nop, pending_rhs, next_rhs)?;
        }
        lhs = apply(op, lhs, pending_rhs)?;
    }

    Some(match lhs {
        CV::Num(v) => TokenOrValue::Token(Token::Number {
            has_sign: v < 0.0,
            value: v,
            int_value: None,
        }),
        CV::Px(v) => TokenOrValue::Length(LengthValue::Px(v)),
        CV::Pct(v) => TokenOrValue::Token(Token::Percentage {
            has_sign: false,
            unit_value: v,
            int_value: None,
        }),
        CV::Deg(v) => TokenOrValue::Token(Token::Dimension {
            has_sign: false,
            value: v,
            int_value: None,
            unit: "deg".into(),
        }),
    })
}

fn dimension_to_deg(value: f32, unit: &str) -> Option<f32> {
    Some(match unit.to_ascii_lowercase().as_str() {
        "deg" => value,
        "grad" => value * 0.9,
        "rad" => value.to_degrees(),
        "turn" => value * 360.0,
        _ => return None,
    })
}

pub(crate) fn dimension_to_px(value: f32, unit: &str, ctx: &EvalContext) -> Option<f32> {
    Some(match unit.to_ascii_lowercase().as_str() {
        "px" => value,
        "rem" => value * ctx.rem_base,
        "em" => value * ctx.em_base,
        "pt" => value * 96.0 / 72.0,
        "pc" => value * 16.0,
        "in" => value * 96.0,
        "cm" => value * 96.0 / 2.54,
        "mm" => value * 96.0 / 25.4,
        "vw" => value * ctx.viewport.0 / 100.0,
        "vh" => value * ctx.viewport.1 / 100.0,
        "vmin" => value * ctx.viewport.0.min(ctx.viewport.1) / 100.0,
        "vmax" => value * ctx.viewport.0.max(ctx.viewport.1) / 100.0,
        "lvw" | "svw" | "dvw" => value * ctx.viewport.0 / 100.0,
        "lvh" | "svh" | "dvh" => value * ctx.viewport.1 / 100.0,
        "lvmin" | "svmin" | "dvmin" => value * ctx.viewport.0.min(ctx.viewport.1) / 100.0,
        "lvmax" | "svmax" | "dvmax" => value * ctx.viewport.0.max(ctx.viewport.1) / 100.0,
        "cqw" => value * ctx.query_size().0 / 100.0,
        "cqh" => value * ctx.query_size().1 / 100.0,
        _ => return None,
    })
}

pub(crate) fn length_to_px(len: LengthValue, ctx: &EvalContext) -> Option<f32> {
    Some(match len {
        LengthValue::Px(v) => v,
        LengthValue::Rem(v) => v * ctx.rem_base,
        LengthValue::Em(v) => v * ctx.em_base,
        LengthValue::Ch(v) => v * 0.6 * ctx.em_base,
        LengthValue::Vw(v) => v * ctx.viewport.0 / 100.0,
        LengthValue::Vh(v) => v * ctx.viewport.1 / 100.0,
        LengthValue::Vmin(v) => v * ctx.viewport.0.min(ctx.viewport.1) / 100.0,
        LengthValue::Vmax(v) => v * ctx.viewport.0.max(ctx.viewport.1) / 100.0,
        LengthValue::Lvw(v) | LengthValue::Svw(v) | LengthValue::Dvw(v) => {
            v * ctx.viewport.0 / 100.0
        }
        LengthValue::Lvh(v) | LengthValue::Svh(v) | LengthValue::Dvh(v) => {
            v * ctx.viewport.1 / 100.0
        }
        LengthValue::Lvmin(v) | LengthValue::Svmin(v) | LengthValue::Dvmin(v) => {
            v * ctx.viewport.0.min(ctx.viewport.1) / 100.0
        }
        LengthValue::Lvmax(v) | LengthValue::Svmax(v) | LengthValue::Dvmax(v) => {
            v * ctx.viewport.0.max(ctx.viewport.1) / 100.0
        }
        LengthValue::Cqw(v) => v * ctx.query_size().0 / 100.0,
        LengthValue::Cqh(v) => v * ctx.query_size().1 / 100.0,
        _ => return None,
    })
}

pub(super) fn css_color_to_f32(color: &CssColor) -> Option<[f32; 4]> {
    let rgb = color.to_rgb().ok()?;
    let CssColor::RGBA(rgba) = rgb else {
        return None;
    };
    Some([
        rgba.red as f32 / 255.0,
        rgba.green as f32 / 255.0,
        rgba.blue as f32 / 255.0,
        rgba.alpha as f32 / 255.0,
    ])
}

fn rgba_token(rgba: [f32; 4]) -> Token<'static> {
    let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Token::IDHash(
        format!(
            "{:02x}{:02x}{:02x}{:02x}",
            ch(rgba[0]),
            ch(rgba[1]),
            ch(rgba[2]),
            ch(rgba[3])
        )
        .into(),
    )
}

pub(crate) fn serialize_tokens(tokens: &TokenList<'static>) -> Option<String> {
    let mut out = String::new();
    serialize_into(&tokens.0, &mut out)?;
    Some(out)
}

pub(crate) fn literal_text(tokens: &TokenList<'static>, ctx: &EvalContext) -> Option<String> {
    let none: HashMap<String, TokenList<'static>> = HashMap::new();
    serialize_tokens(&eval_token_list(tokens, &none, ctx, 0)?)
}

fn serialize_into(items: &[TokenOrValue<'static>], out: &mut String) -> Option<()> {
    for item in items {
        match item {
            TokenOrValue::Token(token) => serialize_token(token, out)?,
            TokenOrValue::Length(LengthValue::Px(v)) => {
                out.push_str(&format!("{v}px"));
            }
            TokenOrValue::Length(len) => {
                out.push_str(&len.to_css_string(PrinterOptions::default()).ok()?);
            }
            TokenOrValue::Color(_) => return None, // eval 已把颜色归一成 hex 字面
            TokenOrValue::Function(func) => {
                out.push_str(func.name.0.as_ref());
                out.push('(');
                serialize_into(&func.arguments.0, out)?;
                out.push(')');
            }
            TokenOrValue::Url(url) => {
                out.push_str("url(\"");
                out.push_str(&url.url);
                out.push_str("\")");
            }
            TokenOrValue::Var(_) | TokenOrValue::Env(_) => return None,
            TokenOrValue::DashedIdent(_) | TokenOrValue::AnimationName(_) => return None,
            TokenOrValue::Angle(a) => out.push_str(&format!("{}deg", a.to_degrees())),
            TokenOrValue::Time(_) | TokenOrValue::Resolution(_) => return None,
            TokenOrValue::UnresolvedColor(_) => return None,
        }
    }
    Some(())
}

fn serialize_token(token: &Token<'static>, out: &mut String) -> Option<()> {
    match token {
        Token::Ident(s) => out.push_str(s),
        Token::String(s) => {
            if s.contains('"') || s.contains('\\') {
                return None;
            }
            out.push('"');
            out.push_str(s);
            out.push('"');
        }
        Token::IDHash(s) => {
            out.push('#');
            out.push_str(s);
        }
        Token::Number { value, .. } => out.push_str(&format_css_number(*value)),
        Token::Percentage { unit_value, .. } => {
            out.push_str(&format_css_number(*unit_value * 100.0));
            out.push('%');
        }
        Token::Dimension { value, unit, .. } => {
            out.push_str(&format_css_number(*value));
            out.push_str(unit);
        }
        Token::Delim(op) => {
            out.push(' ');
            out.push(*op);
            out.push(' ');
        }
        Token::Comma => out.push(','),
        Token::Function(name) => {
            out.push_str(name);
            out.push('(');
        }
        Token::CloseParenthesis => out.push(')'),
        Token::WhiteSpace(_) => out.push(' '),
        _ => return None,
    }
    Some(())
}

fn format_css_number(v: f32) -> String {
    if v.fract() == 0.0 && v.abs() < 1e9 {
        format!("{}", v as i64)
    } else {
        format!("{v:.4}")
    }
}
