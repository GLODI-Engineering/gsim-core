//! A virtual subsystem's own parameters: local to the group, resolved by rewriting
//! (gsim-core#189, `docs/decisions/0008`'s amendment).
//!
//! A group's body may declare a `params` table and `parent_param_aliases` (§11.5). The owner's
//! rules: a body parameter is **local** — inside the group it shadows a sheet parameter of the
//! same name, outside it does not exist, and nested groups resolve level by level with the
//! innermost winning — and aliases resolve **first**, before the body's table and before any
//! block expression.
//!
//! # Mechanism: inline the local definitions into the blocks that read them
//!
//! Flattening ([`crate::compile::hierarchy`]) is the last place that knows which group a block
//! was drawn in, and everything after it — promotion, §5 resolution, substitution — reads one
//! flat sheet with one parameter table. So rather than teach those passes a scope chain, a
//! group's scope is *spent* at flatten time:
//!
//! - [`Scope::enter`] binds every name the group declares to an expression written only in
//!   names its **enclosing** scope can see (the sheet's parameters, a subcircuit's own formals
//!   when the group is inside a definition body). An alias binds to whatever its parent name
//!   means one level up; a body parameter binds to its value with every local, alias and
//!   enclosing-group name in it inlined in turn.
//! - [`Scope::rewrite`] then rewrites each block value drawn directly inside the group: a
//!   reference to a scoped name becomes that name's expression, `{Kp * 2}` with a local `Kp`
//!   becomes `{(Kq + 1) * 2}` or whatever `Kp` is in sheet terms. A value that names nothing
//!   scoped is left byte for byte as written.
//!
//! After that the sheet holds no group-local name anywhere, so the later passes need no change
//! and cannot see a local by accident: a block outside the group that names a local finds the
//! sheet's parameter of that name or nothing, exactly as if the group had never declared it.
//! Inside a subcircuit body the same inlining leaves a formal as a formal, which the §5 pass
//! already leaves for the solver (#121), so a group inside a definition needs nothing special.
//!
//! The alternative — a per-block scope chain carried into `params::substitute` — needs every
//! scope's table resolved numerically, which a scope inside a definition body cannot be (its
//! formals are bound per instance by the solver), and it would make every later pass aware of
//! grouping, which flattening exists to avoid.

use super::grammar::{self, Expr};
use super::{classify, number, Form};
use crate::document::{ModelParam, ParamAlias};
use serde_json::Value;
use std::collections::BTreeMap;

/// What a scoped name stands for, in the enclosing scope's terms.
#[derive(Debug, Clone)]
enum Bound {
    Expr(Expr),
    /// A structured constant (§5.1's array form), handed over verbatim like a sheet one.
    Structured(Value),
}

/// The names the groups enclosing a block declare, innermost already winning.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    names: BTreeMap<String, Bound>,
}

/// Why a group's declarations could not be scoped.
#[derive(Debug, Clone, PartialEq)]
pub enum ScopeError {
    /// One name declared twice in one group. `first` and `second` say where: `params` or
    /// `parent_param_aliases`.
    Clash {
        name: String,
        first: &'static str,
        second: &'static str,
    },
    /// A declaration, or a block value inside the group, that does not resolve in its scope.
    Bad { name: String, reason: String },
}

impl Scope {
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Whether `name` means something other than the sheet's parameter of that name here.
    pub fn declares(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    /// The scope inside a group whose body declares `aliases` and `params`, entered from
    /// `self`. `visible` says whether a name the groups do not declare exists at the level the
    /// outermost group sits at: a sheet parameter, or a subcircuit's formal.
    pub fn enter(
        &self,
        aliases: &[ParamAlias],
        params: &[ModelParam],
        visible: &dyn Fn(&str) -> bool,
    ) -> Result<Scope, ScopeError> {
        // One name, one declaration per group. Rule 2 makes alias-vs-param an error rather than
        // a precedence rule; a name repeated within either list is the same ambiguity.
        let mut seen: BTreeMap<&str, &'static str> = BTreeMap::new();
        let mut alias_pairs = Vec::with_capacity(aliases.len());
        for alias in aliases {
            let child = alias.child.as_deref().unwrap_or("").trim();
            let parent = alias.parent.as_deref().unwrap_or("").trim();
            if !is_identifier(child) || !is_identifier(parent) {
                return Err(ScopeError::Bad {
                    name: child.to_string(),
                    reason: format!(
                        "the parameter alias {{child: '{child}', parent: '{parent}'}} does not name two parameters (§11.5)"
                    ),
                });
            }
            if let Some(first) = seen.insert(child, "parent_param_aliases") {
                return Err(ScopeError::Clash {
                    name: child.to_string(),
                    first,
                    second: "parent_param_aliases",
                });
            }
            alias_pairs.push((child, parent));
        }
        for param in params {
            if let Some(first) = seen.insert(param.name.as_str(), "params") {
                return Err(ScopeError::Clash {
                    name: param.name.clone(),
                    first,
                    second: "params",
                });
            }
        }

        // Aliases first (§11.5), read one level up: the parent name means what it means to
        // the group's enclosing scope, never what the group itself declares.
        let mut aliased: BTreeMap<String, Bound> = BTreeMap::new();
        for (child, parent) in alias_pairs {
            let bound = match self.names.get(parent) {
                Some(bound) => bound.clone(),
                None if visible(parent) => Bound::Expr(Expr::Var(parent.to_string())),
                None => {
                    return Err(ScopeError::Bad {
                        name: child.to_string(),
                        reason: format!(
                            "aliases '{parent}', which is not a parameter of the enclosing sheet or subsystem"
                        ),
                    })
                }
            };
            aliased.insert(child.to_string(), bound);
        }

        // Then the body's own table, which may read its aliases, each other in any order, and
        // anything enclosing it.
        let mut raw: BTreeMap<&str, Bound> = BTreeMap::new();
        for ModelParam { name, value, .. } in params {
            let bound = match value {
                Value::Number(n) => Bound::Expr(Expr::Number(n.as_f64().unwrap_or_default())),
                Value::Bool(b) => Bound::Expr(Expr::Number(f64::from(*b))),
                Value::Array(_) => Bound::Structured(value.clone()),
                Value::String(text) => match classify(text) {
                    Form::Expression(body) => {
                        Bound::Expr(grammar::parse(&body).map_err(|e| ScopeError::Bad {
                            name: name.clone(),
                            reason: format!("'{text}' does not parse -- {}", e.message),
                        })?)
                    }
                    Form::Reference(target) => Bound::Expr(Expr::Var(target)),
                    Form::Literal => return Err(not_a_value(name, value)),
                },
                _ => return Err(not_a_value(name, value)),
            };
            raw.insert(name.as_str(), bound);
        }
        let mut resolver = Resolver {
            raw: &raw,
            aliased: &aliased,
            outer: self,
            visible,
            done: BTreeMap::new(),
            path: Vec::new(),
        };
        for param in params {
            resolver.resolve(&param.name)?;
        }

        let done = resolver.done;
        let mut inner = self.clone();
        inner.names.extend(aliased);
        inner.names.extend(done);
        Ok(inner)
    }

    /// Rewrites one block value drawn directly inside the group this scope belongs to. `site`
    /// names it for a message (`block 'g1' parameter 'k'`).
    pub fn rewrite(&self, value: &mut Value, site: &str) -> Result<(), ScopeError> {
        match value {
            Value::String(text) => match classify(text) {
                Form::Expression(body) => {
                    // An expression that does not parse is the §5 pass's to report, in the
                    // user's own text; this pass only owns the names it binds.
                    let Ok(parsed) = grammar::parse(&body) else {
                        return Ok(());
                    };
                    if !parsed.dependencies().iter().any(|d| self.declares(d)) {
                        return Ok(());
                    }
                    let inlined = self.inline(&parsed, site)?;
                    *value = Value::String(format!("{{{}}}", print(&inlined)));
                    Ok(())
                }
                Form::Reference(name) => {
                    match self.names.get(&name) {
                        Some(Bound::Structured(v)) => *value = v.clone(),
                        Some(Bound::Expr(Expr::Number(n))) => *value = number(*n),
                        Some(Bound::Expr(e)) => *value = Value::String(format!("{{{}}}", print(e))),
                        None => {}
                    }
                    Ok(())
                }
                Form::Literal => Ok(()),
            },
            Value::Array(items) => items.iter_mut().try_for_each(|v| self.rewrite(v, site)),
            Value::Object(map) => map.values_mut().try_for_each(|v| self.rewrite(v, site)),
            _ => Ok(()),
        }
    }

    fn inline(&self, expr: &Expr, site: &str) -> Result<Expr, ScopeError> {
        map_vars(expr, &mut |name| {
            match self.names.get(name) {
            Some(Bound::Expr(e)) => Ok(e.clone()),
            Some(Bound::Structured(_)) => Err(ScopeError::Bad {
                name: name.to_string(),
                reason: format!(
                    "{site} uses '{name}', a structured constant, inside an expression; §5.2 has no arrays"
                ),
            }),
            None => Ok(Expr::Var(name.to_string())),
        }
        })
    }
}

fn not_a_value(name: &str, value: &Value) -> ScopeError {
    ScopeError::Bad {
        name: name.to_string(),
        reason: format!(
            "has the value {value}, which is not a number, an expression or a reference"
        ),
    }
}

/// Resolves a group's body table depth-first, so a cycle is reported as the loop it is.
struct Resolver<'a> {
    raw: &'a BTreeMap<&'a str, Bound>,
    aliased: &'a BTreeMap<String, Bound>,
    outer: &'a Scope,
    visible: &'a dyn Fn(&str) -> bool,
    done: BTreeMap<String, Bound>,
    path: Vec<String>,
}

impl Resolver<'_> {
    fn resolve(&mut self, name: &str) -> Result<Bound, ScopeError> {
        if let Some(bound) = self.done.get(name) {
            return Ok(bound.clone());
        }
        if let Some(at) = self.path.iter().position(|n| n == name) {
            let mut cycle = self.path[at..].to_vec();
            cycle.push(name.to_string());
            return Err(ScopeError::Bad {
                name: name.to_string(),
                reason: format!(
                    "these parameters are defined in terms of each other, so none of them has a value: {}",
                    cycle.join(" -> ")
                ),
            });
        }
        self.path.push(name.to_string());
        let raw = self.raw;
        let bound = match &raw[name] {
            Bound::Structured(v) => Bound::Structured(v.clone()),
            // A bare reference to a structured constant is that constant, as at the sheet.
            Bound::Expr(Expr::Var(target)) if grammar::constant(target).is_none() => {
                match self.lookup(target, name)? {
                    Some(b) => b,
                    None => Bound::Expr(Expr::Var(target.clone())),
                }
            }
            Bound::Expr(e) => {
                let e = e.clone();
                let owner = name.to_string();
                Bound::Expr(map_vars(&e, &mut |var| {
                    match self.lookup(var, &owner)? {
                    Some(Bound::Expr(inner)) => Ok(inner),
                    Some(Bound::Structured(_)) => Err(ScopeError::Bad {
                        name: owner.clone(),
                        reason: format!(
                            "uses '{var}', a structured constant, inside an expression; §5.2 has no arrays"
                        ),
                    }),
                    None => Ok(Expr::Var(var.to_string())),
                }
                })?)
            }
        };
        self.path.pop();
        self.done.insert(name.to_string(), bound.clone());
        Ok(bound)
    }

    /// What `var`, read by the body parameter `owner`, means: a sibling, an alias, an
    /// enclosing group's name — or `None` for a name the enclosing level itself declares.
    fn lookup(&mut self, var: &str, owner: &str) -> Result<Option<Bound>, ScopeError> {
        if self.raw.contains_key(var) {
            return self.resolve(var).map(Some);
        }
        if let Some(bound) = self.aliased.get(var).or_else(|| self.outer.names.get(var)) {
            return Ok(Some(bound.clone()));
        }
        if (self.visible)(var) {
            return Ok(None);
        }
        Err(ScopeError::Bad {
            name: owner.to_string(),
            reason: format!(
                "reads '{var}', which is not a parameter of this subsystem, of any subsystem enclosing it, or of the sheet"
            ),
        })
    }
}

/// `expr` with every non-constant variable replaced by `f`'s answer.
fn map_vars(
    expr: &Expr,
    f: &mut dyn FnMut(&str) -> Result<Expr, ScopeError>,
) -> Result<Expr, ScopeError> {
    let two = |a: &Expr, b: &Expr, f: &mut dyn FnMut(&str) -> Result<Expr, ScopeError>| {
        Ok::<_, ScopeError>((Box::new(map_vars(a, f)?), Box::new(map_vars(b, f)?)))
    };
    Ok(match expr {
        Expr::Number(n) => Expr::Number(*n),
        Expr::Var(name) if grammar::constant(name).is_some() => Expr::Var(name.clone()),
        Expr::Var(name) => f(name)?,
        Expr::Call(name, args) => Expr::Call(
            name.clone(),
            args.iter()
                .map(|a| map_vars(a, f))
                .collect::<Result<_, _>>()?,
        ),
        Expr::Neg(a) => Expr::Neg(Box::new(map_vars(a, f)?)),
        Expr::Add(a, b) => {
            let (a, b) = two(a, b, f)?;
            Expr::Add(a, b)
        }
        Expr::Sub(a, b) => {
            let (a, b) = two(a, b, f)?;
            Expr::Sub(a, b)
        }
        Expr::Mul(a, b) => {
            let (a, b) = two(a, b, f)?;
            Expr::Mul(a, b)
        }
        Expr::Div(a, b) => {
            let (a, b) = two(a, b, f)?;
            Expr::Div(a, b)
        }
        Expr::Pow(a, b) => {
            let (a, b) = two(a, b, f)?;
            Expr::Pow(a, b)
        }
    })
}

/// §5.2 text for `expr`, fully parenthesised so that inlining can never change precedence.
/// Numbers print in Rust's shortest round-trip exponent form (`1.5e-6`), which §5.2 reads back
/// to the same `f64`.
fn print(expr: &Expr) -> String {
    match expr {
        Expr::Number(n) => format!("{n:e}"),
        Expr::Var(name) => name.clone(),
        Expr::Call(name, args) => format!(
            "{name}({})",
            args.iter().map(print).collect::<Vec<_>>().join(", ")
        ),
        Expr::Neg(a) => format!("(-{})", print(a)),
        Expr::Add(a, b) => format!("({} + {})", print(a), print(b)),
        Expr::Sub(a, b) => format!("({} - {})", print(a), print(b)),
        Expr::Mul(a, b) => format!("({} * {})", print(a), print(b)),
        Expr::Div(a, b) => format!("({} / {})", print(a), print(b)),
        Expr::Pow(a, b) => format!("({} ** {})", print(a), print(b)),
    }
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn param(name: &str, value: Value) -> ModelParam {
        serde_json::from_value(json!({ "name": name, "value": value })).unwrap()
    }

    #[test]
    fn printed_text_parses_back_to_the_same_expression() {
        for src in [
            "-(a + 2) * b ** 3 / max(c, 1.5e-6)",
            "sin(pi * x) - -y",
            "1e300 + 0.1",
        ] {
            let e = grammar::parse(src).unwrap();
            assert_eq!(grammar::parse(&print(&e)).unwrap(), e, "{src}");
        }
    }

    #[test]
    fn a_value_naming_nothing_scoped_is_left_as_written() {
        let scope = Scope::default()
            .enter(&[], &[param("K", json!(5))], &|_| true)
            .unwrap();
        let mut v = json!("{Rload  *2}");
        scope.rewrite(&mut v, "here").unwrap();
        assert_eq!(v, json!("{Rload  *2}"));
        let mut v = json!("variable");
        scope.rewrite(&mut v, "here").unwrap();
        assert_eq!(v, json!("variable"));
    }

    #[test]
    fn a_reference_to_a_local_number_becomes_the_number() {
        let scope = Scope::default()
            .enter(&[], &[param("K", json!(5))], &|_| true)
            .unwrap();
        let mut v = json!({ "k": "K", "m": ["K", "{K * Rload}"] });
        scope.rewrite(&mut v, "here").unwrap();
        assert_eq!(v, json!({ "k": 5, "m": [5, "{(5e0 * Rload)}"] }));
    }
}
