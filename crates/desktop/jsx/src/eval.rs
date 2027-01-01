//! Sandboxed pure-Rust evaluator, `useState` reconciler, and Virtual Native Tree builder.

use std::collections::BTreeMap;

use crate::ast::{BinOp, Expr, JsxChild, JsxElement, ProgramAst, Stmt, TemplatePart, UnOp};
use crate::constants::{
    MAX_ACTIONS_PER_EVENT, MAX_CALL_DEPTH, MAX_DEPTH, MAX_EVAL_STEPS, MAX_HOOKS, MAX_NODES,
};
use crate::tree::{
    ButtonStyle, ChartKind, ChartSeries, TabItem, UiAction, UiNode, UiOutcome, UiRender, UiTone,
};
use crate::value::{RuntimeVal, UiValue, format_number};

/// Persistent hook values for one UI instance across streaming updates and user interactions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UiState {
    pub(crate) hooks: Vec<UiValue>,
}

impl UiState {
    pub fn reset(&mut self) {
        self.hooks.clear();
    }
}

pub(crate) fn render_program(ast: &ProgramAst, state: &mut UiState) -> UiRender {
    let mut ctx = EvalCtx::new(state);
    let mut env = BTreeMap::new();
    ctx.eval_stmts(&ast.stmts, &mut env);

    let mut nodes = Vec::new();
    if let Some(root) = &ast.root {
        match ctx.eval_expr(root, &env) {
            Ok(val) => ctx.collect_nodes(val, &mut nodes),
            Err(err) => ctx.issues.push(err),
        }
    }

    UiRender {
        nodes,
        issues: ctx.issues,
    }
}

pub(crate) fn dispatch_event(
    ast: &ProgramAst,
    state: &mut UiState,
    handler_id: usize,
    arg: UiValue,
) -> UiOutcome {
    let before = state.hooks.clone();
    let mut ctx = EvalCtx::new(state);
    let mut env = BTreeMap::new();
    ctx.eval_stmts(&ast.stmts, &mut env);

    if let Some(root) = &ast.root {
        let _ = ctx.eval_expr(root, &env);
    }

    let Some(handler) = ctx.handlers.get(handler_id).cloned() else {
        return UiOutcome {
            actions: Vec::new(),
            changed: false,
            error: Some(format!("handler {handler_id} no longer exists")),
        };
    };

    let error = ctx.invoke_val(&handler, vec![RuntimeVal::Plain(arg)]).err();
    let actions = ctx.actions;
    let changed = state.hooks != before;
    UiOutcome {
        actions,
        changed,
        error,
    }
}

struct EvalCtx<'s> {
    state: &'s mut UiState,
    hook_cursor: usize,
    steps: usize,
    nodes_emitted: usize,
    depth: usize,
    call_depth: usize,
    handlers: Vec<RuntimeVal>,
    actions: Vec<UiAction>,
    issues: Vec<String>,
}

impl<'s> EvalCtx<'s> {
    fn new(state: &'s mut UiState) -> Self {
        Self {
            state,
            hook_cursor: 0,
            steps: 0,
            nodes_emitted: 0,
            depth: 0,
            call_depth: 0,
            handlers: Vec::new(),
            actions: Vec::new(),
            issues: Vec::new(),
        }
    }

    fn tick(&mut self) -> Result<(), String> {
        self.steps += 1;
        if self.steps > MAX_EVAL_STEPS {
            Err("evaluation step limit exceeded".to_owned())
        } else {
            Ok(())
        }
    }

    fn register_handler(&mut self, val: RuntimeVal) -> Option<usize> {
        match val {
            RuntimeVal::Closure { .. } | RuntimeVal::Setter(_) | RuntimeVal::Builtin(_) => {
                let id = self.handlers.len();
                self.handlers.push(val);
                Some(id)
            }
            _ => None,
        }
    }

    fn eval_stmts(
        &mut self,
        stmts: &[Stmt],
        env: &mut BTreeMap<String, RuntimeVal>,
    ) -> Option<RuntimeVal> {
        for stmt in stmts {
            if self.tick().is_err() {
                self.issues
                    .push("evaluation step limit exceeded".to_owned());
                return None;
            }
            match stmt {
                Stmt::Let { name, value } => match self.eval_expr(value, env) {
                    Ok(v) => {
                        env.insert(name.clone(), v);
                    }
                    Err(err) => self.issues.push(err),
                },
                Stmt::LetArray { names, value } => match self.eval_expr(value, env) {
                    Ok(RuntimeVal::Plain(UiValue::Array(items))) => {
                        for (ix, name) in names.iter().enumerate() {
                            let v = items.get(ix).cloned().unwrap_or(UiValue::Null);
                            env.insert(name.clone(), RuntimeVal::Plain(v));
                        }
                    }
                    Ok(RuntimeVal::Nodes(_)) => {}
                    Ok(other) => {
                        // Support `const [val, setVal] = useState(init)` via internal tuple marker.
                        if let RuntimeVal::Plain(UiValue::Object(map)) = other
                            && let Some(UiValue::Number(hook_ix)) = map.get("__rush_hook")
                        {
                            let idx = *hook_ix as usize;
                            let current =
                                self.state.hooks.get(idx).cloned().unwrap_or(UiValue::Null);
                            if let Some(val_name) = names.first() {
                                env.insert(val_name.clone(), RuntimeVal::Plain(current));
                            }
                            if let Some(setter_name) = names.get(1) {
                                env.insert(setter_name.clone(), RuntimeVal::Setter(idx));
                            }
                        }
                    }
                    Err(err) => self.issues.push(err),
                },
                Stmt::LetObject { names, value } => match self.eval_expr(value, env) {
                    Ok(RuntimeVal::Plain(UiValue::Object(map))) => {
                        for name in names {
                            let v = map.get(name).cloned().unwrap_or(UiValue::Null);
                            env.insert(name.clone(), RuntimeVal::Plain(v));
                        }
                    }
                    Ok(_) => {}
                    Err(err) => self.issues.push(err),
                },
                Stmt::FnDecl { name, params, body } => {
                    let closure = RuntimeVal::Closure {
                        params: params.clone(),
                        body: Box::new(body.clone()),
                        env: env.clone(),
                    };
                    env.insert(name.clone(), closure);
                }
                Stmt::Return(expr) => match self.eval_expr(expr, env) {
                    Ok(val) => return Some(val),
                    Err(err) => {
                        self.issues.push(err);
                        return None;
                    }
                },
                Stmt::Expr(expr) => {
                    if let Err(err) = self.eval_expr(expr, env) {
                        self.issues.push(err);
                    }
                }
            }
        }
        None
    }

    fn eval_expr(
        &mut self,
        expr: &Expr,
        env: &BTreeMap<String, RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        self.tick()?;
        match expr {
            Expr::Null => Ok(RuntimeVal::null()),
            Expr::Bool(b) => Ok(RuntimeVal::bool(*b)),
            Expr::Number(n) => Ok(RuntimeVal::number(*n)),
            Expr::String(s) => Ok(RuntimeVal::string(s.clone())),
            Expr::Template(parts) => {
                let mut out = String::new();
                for part in parts {
                    match part {
                        TemplatePart::Literal(lit) => out.push_str(lit),
                        TemplatePart::Expr(inner) => {
                            let val = self.eval_expr(inner, env)?;
                            out.push_str(&val.display_text());
                        }
                    }
                }
                Ok(RuntimeVal::string(out))
            }
            Expr::Ident(name) => {
                if let Some(val) = env.get(name) {
                    return Ok(val.clone());
                }
                match name.as_str() {
                    "useState" => Ok(RuntimeVal::Builtin("useState")),
                    "send" => Ok(RuntimeVal::Builtin("send")),
                    "copy" => Ok(RuntimeVal::Builtin("copy")),
                    "open" => Ok(RuntimeVal::Builtin("open")),
                    "Math" => Ok(RuntimeVal::Builtin("Math")),
                    "Number" => Ok(RuntimeVal::Builtin("Number")),
                    "String" => Ok(RuntimeVal::Builtin("String")),
                    "Boolean" => Ok(RuntimeVal::Builtin("Boolean")),
                    "Object" => Ok(RuntimeVal::Builtin("Object")),
                    "Array" => Ok(RuntimeVal::Builtin("Array")),
                    _ => Ok(RuntimeVal::null()),
                }
            }
            Expr::Array(items) => {
                let mut plain = Vec::with_capacity(items.len());
                let mut nodes = Vec::new();
                let mut has_nodes = false;
                for item in items {
                    let v = self.eval_expr(item, env)?;
                    match v {
                        RuntimeVal::Node(node) => {
                            has_nodes = true;
                            nodes.push(node);
                        }
                        RuntimeVal::Nodes(list) => {
                            has_nodes = true;
                            nodes.extend(list);
                        }
                        other => plain.push(other.to_plain()),
                    }
                }
                if has_nodes {
                    Ok(RuntimeVal::Nodes(nodes))
                } else {
                    Ok(RuntimeVal::Plain(UiValue::Array(plain)))
                }
            }
            Expr::Object(entries) => {
                let mut map = BTreeMap::new();
                for (k, v) in entries {
                    let val = self.eval_expr(v, env)?;
                    map.insert(k.clone(), val.to_plain());
                }
                Ok(RuntimeVal::Plain(UiValue::Object(map)))
            }
            Expr::Unary { op, expr } => {
                let val = self.eval_expr(expr, env)?;
                Ok(match op {
                    UnOp::Neg => RuntimeVal::number(-val.as_f64()),
                    UnOp::Not => RuntimeVal::bool(!val.is_truthy()),
                })
            }
            Expr::Binary { op, left, right } => self.eval_binary(*op, left, right, env),
            Expr::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                if self.eval_expr(cond, env)?.is_truthy() {
                    self.eval_expr(then_expr, env)
                } else {
                    self.eval_expr(else_expr, env)
                }
            }
            Expr::Member {
                object,
                property,
                optional,
            } => {
                let obj = self.eval_expr(object, env)?;
                if *optional && obj.is_nullish() {
                    return Ok(RuntimeVal::null());
                }
                Ok(read_member(&obj, property))
            }
            Expr::Index { object, index } => {
                let obj = self.eval_expr(object, env)?;
                let idx = self.eval_expr(index, env)?;
                Ok(read_index(&obj, &idx))
            }
            Expr::Call { callee, args } => self.eval_call(callee, args, env),
            Expr::Arrow { params, body } => Ok(RuntimeVal::Closure {
                params: params.clone(),
                body: body.clone(),
                env: env.clone(),
            }),
            Expr::Block(stmts) => {
                let mut local = env.clone();
                Ok(self
                    .eval_stmts(stmts, &mut local)
                    .unwrap_or_else(RuntimeVal::null))
            }
            Expr::Jsx(el) => self.eval_jsx(el, env),
            Expr::Fragment(children) => {
                let mut out = Vec::new();
                self.eval_jsx_children(children, env, &mut out);
                Ok(RuntimeVal::Nodes(out))
            }
        }
    }

    fn eval_binary(
        &mut self,
        op: BinOp,
        left: &Expr,
        right: &Expr,
        env: &BTreeMap<String, RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        // Short-circuiting operators
        match op {
            BinOp::And => {
                let l = self.eval_expr(left, env)?;
                return if l.is_truthy() {
                    self.eval_expr(right, env)
                } else {
                    Ok(l)
                };
            }
            BinOp::Or => {
                let l = self.eval_expr(left, env)?;
                return if l.is_truthy() {
                    Ok(l)
                } else {
                    self.eval_expr(right, env)
                };
            }
            BinOp::Nullish => {
                let l = self.eval_expr(left, env)?;
                return if l.is_nullish() {
                    self.eval_expr(right, env)
                } else {
                    Ok(l)
                };
            }
            _ => {}
        }

        let l = self.eval_expr(left, env)?;
        let r = self.eval_expr(right, env)?;

        Ok(match op {
            BinOp::Add => {
                if matches!(
                    (&l, &r),
                    (RuntimeVal::Plain(UiValue::String(_)), _)
                        | (_, RuntimeVal::Plain(UiValue::String(_)))
                ) {
                    RuntimeVal::string(format!("{}{}", l.display_text(), r.display_text()))
                } else {
                    RuntimeVal::number(l.as_f64() + r.as_f64())
                }
            }
            BinOp::Sub => RuntimeVal::number(l.as_f64() - r.as_f64()),
            BinOp::Mul => RuntimeVal::number(l.as_f64() * r.as_f64()),
            BinOp::Div => {
                let denom = r.as_f64();
                RuntimeVal::number(if denom.abs() < f64::EPSILON {
                    0.0
                } else {
                    l.as_f64() / denom
                })
            }
            BinOp::Rem => {
                let denom = r.as_f64();
                RuntimeVal::number(if denom.abs() < f64::EPSILON {
                    0.0
                } else {
                    l.as_f64() % denom
                })
            }
            BinOp::Pow => RuntimeVal::number(l.as_f64().powf(r.as_f64())),
            BinOp::Eq => RuntimeVal::bool(values_equal(&l.to_plain(), &r.to_plain())),
            BinOp::Ne => RuntimeVal::bool(!values_equal(&l.to_plain(), &r.to_plain())),
            BinOp::Lt => RuntimeVal::bool(l.as_f64() < r.as_f64()),
            BinOp::Le => RuntimeVal::bool(l.as_f64() <= r.as_f64()),
            BinOp::Gt => RuntimeVal::bool(l.as_f64() > r.as_f64()),
            BinOp::Ge => RuntimeVal::bool(l.as_f64() >= r.as_f64()),
            BinOp::And | BinOp::Or | BinOp::Nullish => unreachable!(),
        })
    }

    fn eval_call(
        &mut self,
        callee: &Expr,
        arg_exprs: &[Expr],
        env: &BTreeMap<String, RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        // Method call: `target.method(args...)`
        if let Expr::Member {
            object,
            property,
            optional,
        } = callee
        {
            let target = self.eval_expr(object, env)?;
            if *optional && target.is_nullish() {
                return Ok(RuntimeVal::null());
            }
            let mut args = Vec::with_capacity(arg_exprs.len());
            for a in arg_exprs {
                args.push(self.eval_expr(a, env)?);
            }
            return self.eval_method(target, property, args);
        }

        let func = self.eval_expr(callee, env)?;
        let mut args = Vec::with_capacity(arg_exprs.len());
        for a in arg_exprs {
            args.push(self.eval_expr(a, env)?);
        }

        // Allow self-recursive `const f = n => f(n + 1)` by passing the binding back in.
        if let Expr::Ident(name) = callee
            && let RuntimeVal::Closure {
                params,
                body,
                env: mut captured,
            } = func
        {
            captured.insert(
                name.clone(),
                RuntimeVal::Closure {
                    params: params.clone(),
                    body: body.clone(),
                    env: captured.clone(),
                },
            );
            return self.invoke_closure(&params, &body, captured, args);
        }

        self.invoke_val(&func, args)
    }

    fn invoke_val(
        &mut self,
        func: &RuntimeVal,
        args: Vec<RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        self.tick()?;
        match func {
            RuntimeVal::Setter(hook_ix) => {
                let Some(next) = args.into_iter().next() else {
                    return Ok(RuntimeVal::null());
                };
                let value = match next {
                    RuntimeVal::Closure { .. } => {
                        let current = self
                            .state
                            .hooks
                            .get(*hook_ix)
                            .cloned()
                            .unwrap_or(UiValue::Null);
                        self.invoke_val(&next, vec![RuntimeVal::Plain(current)])?
                            .to_plain()
                    }
                    other => other.to_plain(),
                };
                if let Some(slot) = self.state.hooks.get_mut(*hook_ix) {
                    *slot = value;
                }
                Ok(RuntimeVal::null())
            }
            RuntimeVal::Closure { params, body, env } => {
                self.invoke_closure(params, body, env.clone(), args)
            }
            RuntimeVal::Builtin(name) => self.eval_builtin(name, args),
            _ => Ok(RuntimeVal::null()),
        }
    }

    fn invoke_closure(
        &mut self,
        params: &[String],
        body: &Expr,
        mut env: BTreeMap<String, RuntimeVal>,
        args: Vec<RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        if self.call_depth >= MAX_CALL_DEPTH {
            return Err("call depth limit exceeded".to_owned());
        }
        self.call_depth += 1;
        for (ix, param) in params.iter().enumerate() {
            let val = args.get(ix).cloned().unwrap_or_else(RuntimeVal::null);
            env.insert(param.clone(), val);
        }
        let res = self.eval_expr(body, &env);
        self.call_depth -= 1;
        res
    }

    fn eval_builtin(&mut self, name: &str, args: Vec<RuntimeVal>) -> Result<RuntimeVal, String> {
        match name {
            "useState" => {
                if self.hook_cursor >= MAX_HOOKS {
                    return Err("useState hook limit exceeded".to_owned());
                }
                let idx = self.hook_cursor;
                self.hook_cursor += 1;
                if idx >= self.state.hooks.len() {
                    let init = args
                        .into_iter()
                        .next()
                        .map(|v| v.to_plain())
                        .unwrap_or(UiValue::Null);
                    self.state.hooks.push(init);
                }
                let mut marker = BTreeMap::new();
                marker.insert("__rush_hook".to_owned(), UiValue::Number(idx as f64));
                Ok(RuntimeVal::Plain(UiValue::Object(marker)))
            }
            "send" => {
                let text = args
                    .first()
                    .map(RuntimeVal::display_text)
                    .unwrap_or_default();
                if !text.trim().is_empty() && self.actions.len() < MAX_ACTIONS_PER_EVENT {
                    self.actions.push(UiAction::Send(text));
                }
                Ok(RuntimeVal::null())
            }
            "copy" => {
                let text = args
                    .first()
                    .map(RuntimeVal::display_text)
                    .unwrap_or_default();
                if !text.is_empty() && self.actions.len() < MAX_ACTIONS_PER_EVENT {
                    self.actions.push(UiAction::Copy(text));
                }
                Ok(RuntimeVal::null())
            }
            "open" => {
                let url = args
                    .first()
                    .map(RuntimeVal::display_text)
                    .unwrap_or_default();
                let trimmed = url.trim();
                if (trimmed.starts_with("https://")
                    || trimmed.starts_with("http://")
                    || trimmed.starts_with("rushdino://space/"))
                    && self.actions.len() < MAX_ACTIONS_PER_EVENT
                {
                    self.actions.push(UiAction::Open(trimmed.to_owned()));
                }
                Ok(RuntimeVal::null())
            }
            "Number" => Ok(RuntimeVal::number(
                args.first().map(RuntimeVal::as_f64).unwrap_or(0.0),
            )),
            "String" => Ok(RuntimeVal::string(
                args.first()
                    .map(RuntimeVal::display_text)
                    .unwrap_or_default(),
            )),
            "Boolean" => Ok(RuntimeVal::bool(
                args.first().is_some_and(RuntimeVal::is_truthy),
            )),
            _ => Ok(RuntimeVal::null()),
        }
    }

    fn eval_method(
        &mut self,
        target: RuntimeVal,
        method: &str,
        args: Vec<RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        match target {
            RuntimeVal::Builtin("Math") => {
                let n0 = args.first().map(RuntimeVal::as_f64).unwrap_or(0.0);
                let n1 = args.get(1).map(RuntimeVal::as_f64).unwrap_or(0.0);
                Ok(RuntimeVal::number(match method {
                    "round" => n0.round(),
                    "floor" => n0.floor(),
                    "ceil" => n0.ceil(),
                    "abs" => n0.abs(),
                    "sqrt" => n0.max(0.0).sqrt(),
                    "pow" => n0.powf(n1),
                    "min" => args
                        .iter()
                        .map(RuntimeVal::as_f64)
                        .fold(f64::INFINITY, f64::min),
                    "max" => args
                        .iter()
                        .map(RuntimeVal::as_f64)
                        .fold(f64::NEG_INFINITY, f64::max),
                    _ => 0.0,
                }))
            }
            RuntimeVal::Builtin("Object") => {
                let Some(RuntimeVal::Plain(UiValue::Object(map))) = args.first() else {
                    return Ok(RuntimeVal::Plain(UiValue::Array(Vec::new())));
                };
                match method {
                    "keys" => Ok(RuntimeVal::Plain(UiValue::Array(
                        map.keys().cloned().map(UiValue::String).collect(),
                    ))),
                    "values" => Ok(RuntimeVal::Plain(UiValue::Array(
                        map.values().cloned().collect(),
                    ))),
                    "entries" => Ok(RuntimeVal::Plain(UiValue::Array(
                        map.iter()
                            .map(|(k, v)| {
                                UiValue::Array(vec![UiValue::String(k.clone()), v.clone()])
                            })
                            .collect(),
                    ))),
                    _ => Ok(RuntimeVal::null()),
                }
            }
            RuntimeVal::Plain(UiValue::Number(n)) => match method {
                "toFixed" => {
                    let digits =
                        (args.first().map(RuntimeVal::as_f64).unwrap_or(0.0) as usize).min(8);
                    Ok(RuntimeVal::string(format!("{n:.digits$}")))
                }
                "toLocaleString" => Ok(RuntimeVal::string(format_with_commas(n))),
                "toString" => Ok(RuntimeVal::string(format_number(n))),
                _ => Ok(RuntimeVal::null()),
            },
            RuntimeVal::Plain(UiValue::String(s)) => match method {
                "trim" => Ok(RuntimeVal::string(s.trim())),
                "toLowerCase" => Ok(RuntimeVal::string(s.to_lowercase())),
                "toUpperCase" => Ok(RuntimeVal::string(s.to_uppercase())),
                "includes" => {
                    let needle = args
                        .first()
                        .map(RuntimeVal::display_text)
                        .unwrap_or_default();
                    Ok(RuntimeVal::bool(s.contains(&needle)))
                }
                "startsWith" => {
                    let needle = args
                        .first()
                        .map(RuntimeVal::display_text)
                        .unwrap_or_default();
                    Ok(RuntimeVal::bool(s.starts_with(&needle)))
                }
                "endsWith" => {
                    let needle = args
                        .first()
                        .map(RuntimeVal::display_text)
                        .unwrap_or_default();
                    Ok(RuntimeVal::bool(s.ends_with(&needle)))
                }
                "split" => {
                    let sep = args
                        .first()
                        .map(RuntimeVal::display_text)
                        .unwrap_or_default();
                    let items = s
                        .split(&sep)
                        .map(|p| UiValue::String(p.to_owned()))
                        .collect();
                    Ok(RuntimeVal::Plain(UiValue::Array(items)))
                }
                "slice" => {
                    let chars: Vec<char> = s.chars().collect();
                    let (start, end) = slice_bounds(chars.len(), &args);
                    let sub: String = chars[start..end].iter().collect();
                    Ok(RuntimeVal::string(sub))
                }
                _ => Ok(RuntimeVal::null()),
            },
            RuntimeVal::Plain(UiValue::Array(items)) => self.eval_array_method(items, method, args),
            _ => Ok(RuntimeVal::null()),
        }
    }

    fn eval_array_method(
        &mut self,
        mut items: Vec<UiValue>,
        method: &str,
        args: Vec<RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        match method {
            "map" => {
                let Some(cb) = args.first() else {
                    return Ok(RuntimeVal::Plain(UiValue::Array(Vec::new())));
                };
                let mut plain = Vec::with_capacity(items.len());
                let mut nodes = Vec::new();
                let mut has_nodes = false;
                for (ix, item) in items.into_iter().enumerate() {
                    let v = self.invoke_val(
                        cb,
                        vec![RuntimeVal::Plain(item), RuntimeVal::number(ix as f64)],
                    )?;
                    match v {
                        RuntimeVal::Node(node) => {
                            has_nodes = true;
                            nodes.push(node);
                        }
                        RuntimeVal::Nodes(list) => {
                            has_nodes = true;
                            nodes.extend(list);
                        }
                        other => plain.push(other.to_plain()),
                    }
                }
                if has_nodes {
                    Ok(RuntimeVal::Nodes(nodes))
                } else {
                    Ok(RuntimeVal::Plain(UiValue::Array(plain)))
                }
            }
            "filter" => {
                let Some(cb) = args.first() else {
                    return Ok(RuntimeVal::Plain(UiValue::Array(items)));
                };
                let mut out = Vec::new();
                for (ix, item) in items.into_iter().enumerate() {
                    let keep = self
                        .invoke_val(
                            cb,
                            vec![
                                RuntimeVal::Plain(item.clone()),
                                RuntimeVal::number(ix as f64),
                            ],
                        )?
                        .is_truthy();
                    if keep {
                        out.push(item);
                    }
                }
                Ok(RuntimeVal::Plain(UiValue::Array(out)))
            }
            "reduce" => {
                let Some(cb) = args.first() else {
                    return Ok(RuntimeVal::null());
                };
                let mut iter = items.into_iter().enumerate();
                let mut acc = if let Some(init) = args.get(1) {
                    init.clone()
                } else if let Some((_, first)) = iter.next() {
                    RuntimeVal::Plain(first)
                } else {
                    return Ok(RuntimeVal::null());
                };
                for (ix, item) in iter {
                    acc = self.invoke_val(
                        cb,
                        vec![acc, RuntimeVal::Plain(item), RuntimeVal::number(ix as f64)],
                    )?;
                }
                Ok(acc)
            }
            "find" => {
                let Some(cb) = args.first() else {
                    return Ok(RuntimeVal::null());
                };
                for (ix, item) in items.into_iter().enumerate() {
                    if self
                        .invoke_val(
                            cb,
                            vec![
                                RuntimeVal::Plain(item.clone()),
                                RuntimeVal::number(ix as f64),
                            ],
                        )?
                        .is_truthy()
                    {
                        return Ok(RuntimeVal::Plain(item));
                    }
                }
                Ok(RuntimeVal::null())
            }
            "some" => {
                let Some(cb) = args.first() else {
                    return Ok(RuntimeVal::bool(false));
                };
                for (ix, item) in items.into_iter().enumerate() {
                    if self
                        .invoke_val(
                            cb,
                            vec![RuntimeVal::Plain(item), RuntimeVal::number(ix as f64)],
                        )?
                        .is_truthy()
                    {
                        return Ok(RuntimeVal::bool(true));
                    }
                }
                Ok(RuntimeVal::bool(false))
            }
            "every" => {
                let Some(cb) = args.first() else {
                    return Ok(RuntimeVal::bool(true));
                };
                for (ix, item) in items.into_iter().enumerate() {
                    if !self
                        .invoke_val(
                            cb,
                            vec![RuntimeVal::Plain(item), RuntimeVal::number(ix as f64)],
                        )?
                        .is_truthy()
                    {
                        return Ok(RuntimeVal::bool(false));
                    }
                }
                Ok(RuntimeVal::bool(true))
            }
            "sort" => {
                if let Some(cb) = args.first() {
                    // Insertion sort so we can propagate step-limit errors safely.
                    for i in 1..items.len() {
                        let mut j = i;
                        while j > 0 {
                            let cmp = self
                                .invoke_val(
                                    cb,
                                    vec![
                                        RuntimeVal::Plain(items[j - 1].clone()),
                                        RuntimeVal::Plain(items[j].clone()),
                                    ],
                                )?
                                .as_f64();
                            if cmp > 0.0 {
                                items.swap(j - 1, j);
                                j -= 1;
                            } else {
                                break;
                            }
                        }
                    }
                } else {
                    items.sort_by_key(UiValue::display_text);
                }
                Ok(RuntimeVal::Plain(UiValue::Array(items)))
            }
            "slice" => {
                let (start, end) = slice_bounds(items.len(), &args);
                Ok(RuntimeVal::Plain(UiValue::Array(
                    items[start..end].to_vec(),
                )))
            }
            "join" => {
                let sep = args
                    .first()
                    .map(RuntimeVal::display_text)
                    .unwrap_or_else(|| ",".to_owned());
                let text = items
                    .iter()
                    .map(UiValue::display_text)
                    .collect::<Vec<_>>()
                    .join(&sep);
                Ok(RuntimeVal::string(text))
            }
            "includes" => {
                let needle = args
                    .first()
                    .map(RuntimeVal::to_plain)
                    .unwrap_or(UiValue::Null);
                Ok(RuntimeVal::bool(
                    items.iter().any(|item| values_equal(item, &needle)),
                ))
            }
            _ => Ok(RuntimeVal::null()),
        }
    }

    fn eval_jsx(
        &mut self,
        el: &JsxElement,
        env: &BTreeMap<String, RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        self.tick()?;
        if self.depth >= MAX_DEPTH {
            return Err("JSX render depth exceeded".to_owned());
        }
        if self.nodes_emitted >= MAX_NODES {
            return Err("UI node count limit exceeded".to_owned());
        }
        self.depth += 1;
        let res = self.eval_jsx_node(el, env);
        self.depth -= 1;
        res
    }

    fn eval_jsx_node(
        &mut self,
        el: &JsxElement,
        env: &BTreeMap<String, RuntimeVal>,
    ) -> Result<RuntimeVal, String> {
        let mut props = BTreeMap::new();
        for attr in &el.attrs {
            match self.eval_expr(&attr.value, env) {
                Ok(v) => {
                    props.insert(attr.name.clone(), v);
                }
                Err(err) => self.issues.push(err),
            }
        }

        let str_prop = |key: &str| -> Option<String> {
            props
                .get(key)
                .filter(|v| !v.is_nullish())
                .map(RuntimeVal::display_text)
        };
        let num_prop = |key: &str| -> Option<f64> {
            props
                .get(key)
                .filter(|v| !v.is_nullish())
                .map(RuntimeVal::as_f64)
        };
        let bool_prop = |key: &str| -> bool { props.get(key).is_some_and(RuntimeVal::is_truthy) };
        let tone_prop = |key: &str| -> UiTone {
            str_prop(key)
                .as_deref()
                .map(UiTone::parse)
                .unwrap_or_default()
        };

        let tag = el.tag.to_ascii_lowercase();
        let node = match tag.as_str() {
            "stack" | "box" | "div" => {
                let mut children = Vec::new();
                self.eval_jsx_children(&el.children, env, &mut children);
                UiNode::Stack {
                    gap: num_prop("gap").map(|n| n as f32),
                    children,
                }
            }
            "row" | "hstack" => {
                let mut children = Vec::new();
                self.eval_jsx_children(&el.children, env, &mut children);
                UiNode::Row {
                    gap: num_prop("gap").map(|n| n as f32),
                    children,
                }
            }
            "grid" => {
                let mut children = Vec::new();
                self.eval_jsx_children(&el.children, env, &mut children);
                let columns = (num_prop("columns").unwrap_or(2.0).round() as usize).clamp(1, 6);
                UiNode::Grid {
                    columns,
                    gap: num_prop("gap").map(|n| n as f32),
                    children,
                }
            }
            "card" => {
                let mut children = Vec::new();
                self.eval_jsx_children(&el.children, env, &mut children);
                UiNode::Card {
                    title: str_prop("title"),
                    subtitle: str_prop("subtitle"),
                    tone: tone_prop("tone"),
                    children,
                }
            }
            "divider" | "hr" => UiNode::Divider,
            "heading" | "h1" | "h2" | "h3" => {
                let text = str_prop("text")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_default();
                let level = num_prop("level").map(|n| (n as u8).clamp(1, 3)).unwrap_or(
                    match tag.as_str() {
                        "h1" => 1,
                        "h3" => 3,
                        _ => 2,
                    },
                );
                UiNode::Heading { text, level }
            }
            "text" | "p" | "span" => {
                let text = str_prop("text")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_default();
                UiNode::Text {
                    text,
                    muted: bool_prop("muted")
                        || matches!(str_prop("tone").as_deref(), Some("muted" | "subtle")),
                    mono: bool_prop("mono"),
                }
            }
            "metric" | "kpi" => {
                let label = str_prop("label").unwrap_or_default();
                let raw_val = str_prop("value")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_default();
                let prefix = str_prop("prefix").unwrap_or_default();
                let unit = str_prop("unit").unwrap_or_default();
                let value = format!("{prefix}{raw_val}{unit}");
                UiNode::Metric {
                    label,
                    value,
                    delta: str_prop("delta"),
                    tone: tone_prop("tone"),
                }
            }
            "badge" | "tag" => {
                let label = str_prop("label")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_default();
                UiNode::Badge {
                    label,
                    tone: tone_prop("tone"),
                }
            }
            "callout" => {
                let text = str_prop("text")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_default();
                UiNode::Callout {
                    title: str_prop("title"),
                    text,
                    tone: tone_prop("tone"),
                }
            }
            "progress" => UiNode::Progress {
                label: str_prop("label"),
                value: num_prop("value").unwrap_or(0.0),
                max: num_prop("max").unwrap_or(100.0).max(1e-6),
                tone: tone_prop("tone"),
            },
            "tabs" => {
                let active = num_prop("active").unwrap_or(0.0).max(0.0) as usize;
                let on_change = props
                    .get("onChange")
                    .cloned()
                    .and_then(|v| self.register_handler(v));
                let mut items = Vec::new();
                for child in &el.children {
                    if let JsxChild::Element(tab_el) = child
                        && tab_el.tag.eq_ignore_ascii_case("tab")
                    {
                        let mut label = String::new();
                        for attr in &tab_el.attrs {
                            if attr.name == "label"
                                && let Ok(v) = self.eval_expr(&attr.value, env)
                            {
                                label = v.display_text();
                            }
                        }
                        let mut tab_children = Vec::new();
                        self.eval_jsx_children(&tab_el.children, env, &mut tab_children);
                        items.push(TabItem {
                            label,
                            children: tab_children,
                        });
                    }
                }
                UiNode::Tabs {
                    active,
                    on_change,
                    items,
                }
            }
            "table" => {
                let columns = extract_string_list(props.get("columns"));
                let rows = extract_table_rows(props.get("rows"), &columns);
                UiNode::Table { columns, rows }
            }
            "chart" => {
                let kind = str_prop("kind")
                    .as_deref()
                    .map(ChartKind::parse)
                    .unwrap_or_default();
                let labels = extract_string_list(props.get("labels"));
                let series = extract_chart_series(props.get("series"));
                UiNode::Chart {
                    kind,
                    title: str_prop("title"),
                    labels,
                    series,
                    prefix: str_prop("prefix"),
                    unit: str_prop("unit"),
                }
            }
            "button" => {
                let label = str_prop("label")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_else(|| "Action".to_owned());
                let style = str_prop("style")
                    .or_else(|| str_prop("variant"))
                    .as_deref()
                    .map(ButtonStyle::parse)
                    .unwrap_or_default();
                let on_click = props
                    .get("onClick")
                    .cloned()
                    .and_then(|v| self.register_handler(v));
                UiNode::Button {
                    label,
                    style,
                    disabled: bool_prop("disabled"),
                    on_click,
                }
            }
            "slider" => {
                let min = num_prop("min").unwrap_or(0.0);
                let max = num_prop("max").unwrap_or(100.0).max(min + 1e-6);
                let value = num_prop("value").unwrap_or(min).clamp(min, max);
                let on_change = props
                    .get("onChange")
                    .cloned()
                    .and_then(|v| self.register_handler(v));
                UiNode::Slider {
                    label: str_prop("label"),
                    value,
                    min,
                    max,
                    step: num_prop("step").filter(|s| *s > 0.0),
                    prefix: str_prop("prefix"),
                    unit: str_prop("unit"),
                    on_change,
                }
            }
            "toggle" | "switch" => {
                let label = str_prop("label")
                    .or_else(|| self.eval_text_children(&el.children, env))
                    .unwrap_or_default();
                let on_change = props
                    .get("onChange")
                    .cloned()
                    .and_then(|v| self.register_handler(v));
                UiNode::Toggle {
                    label,
                    description: str_prop("description"),
                    checked: bool_prop("checked") || bool_prop("value"),
                    on_change,
                }
            }
            "segmented" => {
                let options = extract_string_list(props.get("options"));
                let value = str_prop("value")
                    .or_else(|| options.first().cloned())
                    .unwrap_or_default();
                let on_change = props
                    .get("onChange")
                    .cloned()
                    .and_then(|v| self.register_handler(v));
                UiNode::Segmented {
                    label: str_prop("label"),
                    options,
                    value,
                    on_change,
                }
            }
            "input" => {
                let on_change = props
                    .get("onChange")
                    .cloned()
                    .and_then(|v| self.register_handler(v));
                UiNode::Input {
                    label: str_prop("label"),
                    placeholder: str_prop("placeholder"),
                    value: str_prop("value").unwrap_or_default(),
                    on_change,
                }
            }
            _ => {
                self.issues.push(format!("unknown component <{}>", el.tag));
                return Ok(RuntimeVal::null());
            }
        };

        self.nodes_emitted += 1;
        Ok(RuntimeVal::Node(node))
    }

    fn eval_jsx_children(
        &mut self,
        children: &[JsxChild],
        env: &BTreeMap<String, RuntimeVal>,
        out: &mut Vec<UiNode>,
    ) {
        for child in children {
            if self.nodes_emitted >= MAX_NODES {
                break;
            }
            match child {
                JsxChild::Text(text) => {
                    if !text.is_empty() {
                        self.nodes_emitted += 1;
                        out.push(UiNode::Text {
                            text: text.clone(),
                            muted: false,
                            mono: false,
                        });
                    }
                }
                JsxChild::Element(el) => match self.eval_jsx(el, env) {
                    Ok(val) => self.collect_nodes(val, out),
                    Err(err) => self.issues.push(err),
                },
                JsxChild::Fragment(items) => self.eval_jsx_children(items, env, out),
                JsxChild::Expr(expr) => match self.eval_expr(expr, env) {
                    Ok(val) => self.collect_nodes(val, out),
                    Err(err) => self.issues.push(err),
                },
            }
        }
    }

    fn eval_text_children(
        &mut self,
        children: &[JsxChild],
        env: &BTreeMap<String, RuntimeVal>,
    ) -> Option<String> {
        let mut parts = Vec::new();
        for child in children {
            match child {
                JsxChild::Text(t) => parts.push(t.clone()),
                JsxChild::Expr(expr) => match self.eval_expr(expr, env) {
                    Ok(v) if !v.is_nullish() => parts.push(v.display_text()),
                    Ok(_) => {}
                    Err(err) => self.issues.push(err),
                },
                _ => {}
            }
        }
        let joined = parts.join("");
        (!joined.is_empty()).then_some(joined)
    }

    fn collect_nodes(&mut self, val: RuntimeVal, out: &mut Vec<UiNode>) {
        match val {
            RuntimeVal::Node(node) => out.push(node),
            RuntimeVal::Nodes(nodes) => out.extend(nodes),
            RuntimeVal::Plain(UiValue::String(s)) if !s.is_empty() => {
                self.nodes_emitted += 1;
                out.push(UiNode::Text {
                    text: s,
                    muted: false,
                    mono: false,
                });
            }
            RuntimeVal::Plain(UiValue::Number(n)) => {
                self.nodes_emitted += 1;
                out.push(UiNode::Text {
                    text: format_number(n),
                    muted: false,
                    mono: false,
                });
            }
            _ => {}
        }
    }
}

fn read_member(obj: &RuntimeVal, prop: &str) -> RuntimeVal {
    match obj {
        RuntimeVal::Plain(UiValue::Object(map)) => map
            .get(prop)
            .cloned()
            .map(RuntimeVal::Plain)
            .unwrap_or_else(RuntimeVal::null),
        RuntimeVal::Plain(UiValue::Array(items)) if prop == "length" => {
            RuntimeVal::number(items.len() as f64)
        }
        RuntimeVal::Plain(UiValue::String(s)) if prop == "length" => {
            RuntimeVal::number(s.chars().count() as f64)
        }
        RuntimeVal::Builtin("Math") if prop == "PI" => RuntimeVal::number(std::f64::consts::PI),
        _ => RuntimeVal::null(),
    }
}

fn read_index(obj: &RuntimeVal, idx: &RuntimeVal) -> RuntimeVal {
    match obj {
        RuntimeVal::Plain(UiValue::Array(items)) => {
            let n = idx.as_f64();
            if n >= 0.0 && (n as usize) < items.len() {
                RuntimeVal::Plain(items[n as usize].clone())
            } else {
                RuntimeVal::null()
            }
        }
        RuntimeVal::Plain(UiValue::Object(map)) => map
            .get(&idx.display_text())
            .cloned()
            .map(RuntimeVal::Plain)
            .unwrap_or_else(RuntimeVal::null),
        _ => RuntimeVal::null(),
    }
}

fn values_equal(a: &UiValue, b: &UiValue) -> bool {
    match (a, b) {
        (UiValue::Number(x), UiValue::Number(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

fn slice_bounds(len: usize, args: &[RuntimeVal]) -> (usize, usize) {
    let clamp_idx = |raw: f64| -> usize {
        let i = raw.trunc() as isize;
        let resolved = if i < 0 { len as isize + i } else { i };
        resolved.clamp(0, len as isize) as usize
    };
    let start = args.first().map(|v| clamp_idx(v.as_f64())).unwrap_or(0);
    let end = args
        .get(1)
        .filter(|v| !v.is_nullish())
        .map(|v| clamp_idx(v.as_f64()))
        .unwrap_or(len);
    (start, end.max(start))
}

fn format_with_commas(n: f64) -> String {
    let raw = format_number(n);
    let (sign, rest) = raw
        .strip_prefix('-')
        .map_or(("", raw.as_str()), |r| ("-", r));
    let (int_part, frac_part) = rest
        .split_once('.')
        .map_or((rest, None), |(i, f)| (i, Some(f)));
    let bytes = int_part.as_bytes();
    let mut out = String::with_capacity(raw.len() + bytes.len() / 3);
    out.push_str(sign);
    for (ix, &b) in bytes.iter().enumerate() {
        if ix > 0 && (bytes.len() - ix) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    if let Some(frac) = frac_part {
        out.push('.');
        out.push_str(frac);
    }
    out
}

fn extract_string_list(val: Option<&RuntimeVal>) -> Vec<String> {
    let Some(RuntimeVal::Plain(UiValue::Array(items))) = val else {
        return Vec::new();
    };
    items.iter().map(UiValue::display_text).collect()
}

fn extract_table_rows(val: Option<&RuntimeVal>, columns: &[String]) -> Vec<Vec<String>> {
    let Some(RuntimeVal::Plain(UiValue::Array(rows))) = val else {
        return Vec::new();
    };
    rows.iter()
        .map(|row| match row {
            UiValue::Array(cells) => cells.iter().map(UiValue::display_text).collect(),
            UiValue::Object(map) => columns
                .iter()
                .map(|col| map.get(col).map(UiValue::display_text).unwrap_or_default())
                .collect(),
            other => vec![other.display_text()],
        })
        .collect()
}

fn extract_chart_series(val: Option<&RuntimeVal>) -> Vec<ChartSeries> {
    let Some(RuntimeVal::Plain(UiValue::Array(items))) = val else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let UiValue::Object(map) = item else {
                return None;
            };
            let name = map
                .get("name")
                .map(UiValue::display_text)
                .unwrap_or_default();
            let values = match map.get("values") {
                Some(UiValue::Array(nums)) => nums.iter().map(UiValue::as_f64).collect(),
                _ => Vec::new(),
            };
            let tone = map.get("tone").map(|v| UiTone::parse(&v.display_text()));
            Some(ChartSeries { name, values, tone })
        })
        .collect()
}
