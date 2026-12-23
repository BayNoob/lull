//! Engine entry points: lex + parse + `temp_check` (Phase 1) and
//! compile / disassembly / `Engine` execution API (Phase 2).

use std::cell::RefCell;
use std::collections::HashMap;

use crate::fxhash::FxHashMap;
use std::rc::Rc;
use std::sync::Arc;

use crate::ast::*;
use crate::bytecode::FunctionProto;
use crate::error::{ErrorKind, LullError};
use crate::host::Host;
use crate::lexer::lex;
use crate::parser::parse;
use crate::value::{GlobalEnv, NativeCtx, NativeFunction, Value, View};
use crate::vm::Vm;

/// Lexes + parses source text and returns the AST.
pub fn parse_program(source: &str, source_name: &str) -> Result<Program, LullError> {
    let tokens = lex(source, source_name).map_err(|e| e.with_file(source_name))?;
    parse(source_name, &tokens).map_err(|e| e.with_file(source_name))
}

/// `lull check`: lex + parse + `temp_check`. Returns `Ok(())` on success.
///
/// Note: `check` also accepts constructs such as `function`/`class`/`import`
/// added in Phase 3; bytecode compilation is separate.
pub fn check(source: &str, source_name: &str) -> Result<(), LullError> {
    let program = parse_program(source, source_name)?;
    temp_check(&program).map_err(|e| e.with_file(source_name))
}

/// Runs lex + parse + bytecode compilation on the source (no host required).
pub fn compile(source: &str, source_name: &str) -> Result<Arc<FunctionProto>, LullError> {
    let program = parse_program(source, source_name)?;
    crate::compiler::compile(&program, source_name).map_err(|e| e.with_file(source_name))
}

/// Compiles the source and returns the disassembly text (no host required).
pub fn disasm(source: &str, source_name: &str) -> Result<String, LullError> {
    let proto = compile(source, source_name)?;
    Ok(crate::disasm::disasm_proto(&proto))
}

/// Embeddable engine: `Host` + optional step limit + registered natives.
#[derive(Clone)]
pub struct Engine {
    host: Arc<dyn Host>,
    max_steps: Option<u64>,
    natives: FxHashMap<Arc<str>, Arc<NativeFunction>>,
}

impl Engine {
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self {
            host,
            max_steps: None,
            natives: FxHashMap::default(),
        }
    }

    /// Step limit (sandbox fuel). Exceeding it raises `RuntimeError`.
    pub fn with_max_steps(mut self, n: u64) -> Self {
        self.max_steps = Some(n);
        self
    }

    /// Registers a raw native function (`&mut NativeCtx, &[Value]`).
    /// Registered natives shadow built-in functions.
    pub fn register_native(
        &mut self,
        name: impl Into<Arc<str>>,
        func: impl Fn(&mut NativeCtx, &[Value]) -> Result<Value, LullError> + Send + Sync + 'static,
    ) -> &mut Self {
        let name: Arc<str> = name.into();
        let nf = Arc::new(NativeFunction::new(name.clone(), func));
        self.natives.insert(name, nf);
        self
    }

    /// Registers a typed Rust function (0..=4 parameters).
    /// A parameter/argument count mismatch raises `TypeError`.
    pub fn register_fn<Marker, F>(&mut self, name: &str, func: F) -> &mut Self
    where
        F: RegisterFn<Marker>,
    {
        RegisterFn::register_fn_impl(func, self, name);
        self
    }

    pub fn compile(&self, source: &str, source_name: &str) -> Result<Arc<FunctionProto>, LullError> {
        compile(source, source_name)
    }

    pub fn check(&self, source: &str, source_name: &str) -> Result<(), LullError> {
        check(source, source_name)
    }

    /// Runs the program on a fresh VM; returns the `return` value (or `nil`).
    pub fn run(&mut self, source: &str, source_name: &str) -> Result<Value, LullError> {
        let proto = compile(source, source_name)?;
        let mut vm = Vm::with_natives(self.host.clone(), self.max_steps, &self.natives);
        vm.run_proto(proto)
    }

    pub fn disasm(&self, source: &str, source_name: &str) -> Result<String, LullError> {
        disasm(source, source_name)
    }

    /// Starts a REPL session that shares a persistent global environment and module cache.
    pub fn repl_session(&self) -> ReplSession {
        ReplSession {
            vm: Vm::with_natives(self.host.clone(), self.max_steps, &self.natives),
            env: Rc::new(RefCell::new(GlobalEnv::new())),
            globals: crate::compiler::ReplGlobals::default(),
        }
    }
}

/// Persistent VM session for the REPL. Each `eval` uses the same global environment,
/// global symbol metadata, and module cache; it returns the value of the last
/// top-level expression statement.
pub struct ReplSession {
    vm: Vm,
    env: Rc<RefCell<GlobalEnv>>,
    globals: crate::compiler::ReplGlobals,
}

impl ReplSession {
    pub fn eval(&mut self, source: &str, source_name: &str) -> Result<Value, LullError> {
        let program = parse_program(source, source_name)?;
        let (proto, globals) = crate::compiler::compile_repl(&program, source_name, &self.globals)
            .map_err(|e| e.with_file(source_name))?;
        self.globals = globals;
        self.vm.run_proto_in_env(proto, self.env.clone())
    }

    /// Number of values left on the VM stack after the last eval (for testing).
    pub fn stack_len(&self) -> usize {
        self.vm.stack_len()
    }
}

// ----------------------------------------------------------------------
// Typed native bridge (register_fn)
// ----------------------------------------------------------------------

/// Conversion from a `lull` value to a Rust value.
pub trait FromValue: Sized {
    fn from_value(value: &Value) -> Result<Self, LullError>;
}

/// Conversion from a Rust value to a `lull` value.
pub trait IntoValue {
    fn into_value(self) -> Value;
}

impl FromValue for Value {
    fn from_value(value: &Value) -> Result<Self, LullError> {
        Ok(value.clone())
    }
}

impl FromValue for f64 {
    fn from_value(value: &Value) -> Result<Self, LullError> {
        match value.view() {
            View::Number(n) => Ok(n),
            _ => Err(crate::value::type_error("Number", value)),
        }
    }
}

impl FromValue for i64 {
    fn from_value(value: &Value) -> Result<Self, LullError> {
        match value.view() {
            View::Number(n) if n.is_finite() && n.fract() == 0.0 => Ok(n as i64),
            _ => Err(crate::value::type_error("integer Number", value)),
        }
    }
}

impl FromValue for bool {
    fn from_value(value: &Value) -> Result<Self, LullError> {
        match value.view() {
            View::Bool(b) => Ok(b),
            _ => Err(crate::value::type_error("Boolean", value)),
        }
    }
}

impl FromValue for String {
    fn from_value(value: &Value) -> Result<Self, LullError> {
        match value.view() {
            View::String(s) => Ok(s.as_str().to_string()),
            _ => Err(crate::value::type_error("String", value)),
        }
    }
}

impl IntoValue for Value {
    fn into_value(self) -> Value {
        self
    }
}

impl IntoValue for f64 {
    fn into_value(self) -> Value {
        Value::Number(self)
    }
}

impl IntoValue for i64 {
    fn into_value(self) -> Value {
        Value::Number(self as f64)
    }
}

impl IntoValue for bool {
    fn into_value(self) -> Value {
        Value::Bool(self)
    }
}

impl IntoValue for String {
    fn into_value(self) -> Value {
        Value::from_string(self)
    }
}

impl IntoValue for &str {
    fn into_value(self) -> Value {
        Value::from_str(self)
    }
}

impl IntoValue for () {
    fn into_value(self) -> Value {
        Value::Nil
    }
}

/// Arity marker trait for `register_fn` (0..=4 parameters).
pub trait RegisterFn<Marker> {
    fn register_fn_impl(self, engine: &mut Engine, name: &str);
}

fn check_registered_arity(name: &str, expected: usize, got: usize) -> Result<(), LullError> {
    if expected == got {
        Ok(())
    } else {
        Err(LullError::new(
            ErrorKind::TypeError,
            format!(
                "{} expects exactly {} argument{}, got: {}",
                name,
                expected,
                if expected == 1 { "" } else { "s" },
                got
            ),
        ))
    }
}

impl<F, R> RegisterFn<(R,)> for F
where
    F: Fn() -> R + Send + Sync + 'static,
    R: IntoValue,
{
    fn register_fn_impl(self, engine: &mut Engine, name: &str) {
        let n = name.to_string();
        engine.register_native(name, move |_ctx, args| {
            check_registered_arity(&n, 0, args.len())?;
            Ok(self().into_value())
        });
    }
}

impl<F, A, R> RegisterFn<(A, R)> for F
where
    F: Fn(A) -> R + Send + Sync + 'static,
    A: FromValue,
    R: IntoValue,
{
    fn register_fn_impl(self, engine: &mut Engine, name: &str) {
        let n = name.to_string();
        engine.register_native(name, move |_ctx, args| {
            check_registered_arity(&n, 1, args.len())?;
            let a = A::from_value(&args[0])?;
            Ok(self(a).into_value())
        });
    }
}

impl<F, A, B, R> RegisterFn<(A, B, R)> for F
where
    F: Fn(A, B) -> R + Send + Sync + 'static,
    A: FromValue,
    B: FromValue,
    R: IntoValue,
{
    fn register_fn_impl(self, engine: &mut Engine, name: &str) {
        let n = name.to_string();
        engine.register_native(name, move |_ctx, args| {
            check_registered_arity(&n, 2, args.len())?;
            let a = A::from_value(&args[0])?;
            let b = B::from_value(&args[1])?;
            Ok(self(a, b).into_value())
        });
    }
}

impl<F, A, B, C, R> RegisterFn<(A, B, C, R)> for F
where
    F: Fn(A, B, C) -> R + Send + Sync + 'static,
    A: FromValue,
    B: FromValue,
    C: FromValue,
    R: IntoValue,
{
    fn register_fn_impl(self, engine: &mut Engine, name: &str) {
        let n = name.to_string();
        engine.register_native(name, move |_ctx, args| {
            check_registered_arity(&n, 3, args.len())?;
            let a = A::from_value(&args[0])?;
            let b = B::from_value(&args[1])?;
            let c = C::from_value(&args[2])?;
            Ok(self(a, b, c).into_value())
        });
    }
}

impl<F, A, B, C, D, R> RegisterFn<(A, B, C, D, R)> for F
where
    F: Fn(A, B, C, D) -> R + Send + Sync + 'static,
    A: FromValue,
    B: FromValue,
    C: FromValue,
    D: FromValue,
    R: IntoValue,
{
    fn register_fn_impl(self, engine: &mut Engine, name: &str) {
        let n = name.to_string();
        engine.register_native(name, move |_ctx, args| {
            check_registered_arity(&n, 4, args.len())?;
            let a = A::from_value(&args[0])?;
            let b = B::from_value(&args[1])?;
            let c = C::from_value(&args[2])?;
            let d = D::from_value(&args[3])?;
            Ok(self(a, b, c, d).into_value())
        });
    }
}

/// `temp` target validation: `temp.left/set/add/lock` targets must be a
/// `temp(...)` variable declared in scope; otherwise `TempError`.
///
/// Scope rules:
/// - File, block, function body, class method, `for`, `switch case`, and
///   `try/catch` each open their own scope.
/// - The `repeat { ... } until cond` body and the `until` condition share the same scope.
/// - A `var`/`val`/parameter declaration with the same name in a narrower scope
///   shadows the outer `temp` declaration (the `temp.*` target is no longer valid in that scope).
pub fn temp_check(program: &Program) -> Result<(), LullError> {
    let mut checker = TempChecker { scopes: Vec::new() };
    checker.scopes.push(HashMap::new());
    for stmt in &program.items {
        checker.check_stmt(stmt)?;
    }
    checker.scopes.pop();
    Ok(())
}

struct TempChecker {
    /// Scope stack from innermost to outermost: name -> is it a `temp` declaration?
    scopes: Vec<HashMap<String, bool>>,
}

impl TempChecker {
    fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
    }

    fn pop_scope(&mut self) {
        self.scopes.pop();
    }

    fn declare(&mut self, name: &str, is_temp: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), is_temp);
        }
    }

    /// Is the name visible in scope and a `temp`? `None` => never declared.
    fn lookup(&self, name: &str) -> Option<bool> {
        for scope in self.scopes.iter().rev() {
            if let Some(is_temp) = scope.get(name) {
                return Some(*is_temp);
            }
        }
        None
    }

    fn check_block_scoped(&mut self, block: &Block) -> Result<(), LullError> {
        self.push_scope();
        for stmt in block {
            self.check_stmt(stmt)?;
        }
        self.pop_scope();
        Ok(())
    }

    /// Processes block statements in the current scope (without opening a new scope).
    fn check_stmts_in_current(&mut self, block: &Block) -> Result<(), LullError> {
        for stmt in block {
            self.check_stmt(stmt)?;
        }
        Ok(())
    }

    fn check_fn(&mut self, params: &[Param], body: &Block) -> Result<(), LullError> {
        self.push_scope();
        for p in params {
            if let Some(default) = &p.default {
                self.check_expr(default)?;
            }
            self.declare(&p.name, false);
        }
        for stmt in body {
            self.check_stmt(stmt)?;
        }
        self.pop_scope();
        Ok(())
    }

    fn check_stmt(&mut self, stmt: &Stmt) -> Result<(), LullError> {
        match &stmt.kind {
            StmtKind::VarDecl {
                temp, name, init, ..
            } => {
                if let Some(init) = init {
                    self.check_expr(init)?;
                }
                self.declare(name, temp.is_some());
            }
            StmtKind::Function(decl) => {
                self.declare(&decl.name, false);
                self.check_fn(&decl.params, &decl.body)?;
            }
            StmtKind::Expr(e) => self.check_expr(e)?,
            StmtKind::Assign { target, value, .. } => {
                self.check_expr(target)?;
                self.check_expr(value)?;
            }
            StmtKind::Update { target, .. } => self.check_expr(target)?,
            StmtKind::Return(opt) => {
                if let Some(e) = opt {
                    self.check_expr(e)?;
                }
            }
            StmtKind::If {
                cond,
                then_block,
                elifs,
                else_block,
            } => {
                self.check_expr(cond)?;
                self.check_block_scoped(then_block)?;
                for (c, b) in elifs {
                    self.check_expr(c)?;
                    self.check_block_scoped(b)?;
                }
                if let Some(b) = else_block {
                    self.check_block_scoped(b)?;
                }
            }
            StmtKind::While { cond, body } => {
                self.check_expr(cond)?;
                self.check_block_scoped(body)?;
            }
            StmtKind::Loop { delay, body } => {
                if let Some(d) = delay {
                    self.check_expr(d)?;
                }
                self.check_block_scoped(body)?;
            }
            StmtKind::Repeat { body, until } => {
                // `until` sees the local variables in the body: same scope.
                self.push_scope();
                let res = (|| {
                    self.check_stmts_in_current(body)?;
                    self.check_expr(until)
                })();
                self.pop_scope();
                res?;
            }
            StmtKind::ForC {
                var,
                init,
                cond,
                step,
                body,
                ..
            } => {
                self.push_scope();
                let res = (|| {
                    self.check_expr(init)?;
                    self.declare(var, false);
                    self.check_expr(cond)?;
                    self.check_stmt(step)?;
                    self.check_block_scoped(body)
                })();
                self.pop_scope();
                res?;
            }
            StmtKind::ForIn {
                key,
                value,
                iterable,
                body,
            } => {
                self.push_scope();
                let res = (|| {
                    self.check_expr(iterable)?;
                    self.declare(key, false);
                    self.declare(value, false);
                    self.check_block_scoped(body)
                })();
                self.pop_scope();
                res?;
            }
            StmtKind::Switch {
                subject,
                cases,
                default,
            } => {
                if let Some(s) = subject {
                    self.check_expr(s)?;
                }
                for case in cases {
                    self.push_scope();
                    let res = (|| {
                        for test in &case.tests {
                            match test {
                                CaseTest::Expr(e) | CaseTest::Eq(e) | CaseTest::Rel(_, e) => {
                                    self.check_expr(e)?;
                                }
                            }
                        }
                        self.check_stmts_in_current(&case.body)
                    })();
                    self.pop_scope();
                    res?;
                }
                if let Some(b) = default {
                    self.check_block_scoped(b)?;
                }
            }
            StmtKind::Try {
                body,
                catch_name,
                catch_body,
                ..
            } => {
                self.check_block_scoped(body)?;
                self.push_scope();
                self.declare(catch_name, false);
                let res = self.check_stmts_in_current(catch_body);
                self.pop_scope();
                res?;
            }
            StmtKind::Block(b) => self.check_block_scoped(b)?,
            StmtKind::Break(_) | StmtKind::Continue | StmtKind::Empty => {}
        }
        Ok(())
    }

    fn check_expr(&mut self, expr: &Expr) -> Result<(), LullError> {
        match &expr.kind {
            ExprKind::Number(_)
            | ExprKind::String(_)
            | ExprKind::Bool(_)
            | ExprKind::Nil
            | ExprKind::Ident(_) => {}
            ExprKind::InterpString(parts) => {
                for part in parts {
                    if let InterpPart::Expr(e) = part {
                        self.check_expr(e)?;
                    }
                }
            }
            ExprKind::Unary(_, e) => self.check_expr(e)?,
            ExprKind::Binary(_, a, b) => {
                self.check_expr(a)?;
                self.check_expr(b)?;
            }
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                self.check_expr(cond)?;
                self.check_expr(then_expr)?;
                self.check_expr(else_expr)?;
            }
            ExprKind::Function { params, body, .. } => self.check_fn(params, body)?,
            ExprKind::Class(members) => {
                for m in members {
                    match m {
                        ClassMember::Field { init, .. } => self.check_expr(init)?,
                        ClassMember::Method {
                            params, body, ..
                        } => self.check_fn(params, body)?,
                    }
                }
            }
            ExprKind::Table(entries) => {
                for entry in entries {
                    match entry {
                        TableEntry::Positional(e) => self.check_expr(e)?,
                        TableEntry::Named { value, .. } => self.check_expr(value)?,
                        TableEntry::Dynamic { key, value } => {
                            self.check_expr(key)?;
                            self.check_expr(value)?;
                        }
                    }
                }
            }
            ExprKind::Call { callee, args } => {
                self.check_expr(callee)?;
                for a in args {
                    self.check_expr(a)?;
                }
            }
            ExprKind::GetMember { object, .. } => self.check_expr(object)?,
            ExprKind::GetIndex { object, key } => {
                self.check_expr(object)?;
                self.check_expr(key)?;
            }
            ExprKind::Import(path) => self.check_expr(path)?,
            ExprKind::TempOp { op, target, .. } => {
                let helper = match op {
                    TempOpKind::Left => "left",
                    TempOpKind::Set => "set",
                    TempOpKind::Reset => "reset",
                    TempOpKind::Add => "add",
                    TempOpKind::Lock => "lock",
                };
                let name = match &target.kind {
                    ExprKind::Ident(name) => name,
                    _ => {
                        return Err(LullError::at(
                            ErrorKind::TempError,
                            format!("temp.{} target must be a variable name", helper),
                            target.line,
                            target.col,
                        ));
                    }
                };
                match self.lookup(name) {
                    Some(true) => {}
                    Some(false) => {
                        return Err(LullError::at(
                            ErrorKind::TempError,
                            format!(
                                "temp.{} target '{}' is not a temp variable",
                                helper, name
                            ),
                            target.line,
                            target.col,
                        ));
                    }
                    None => {
                        return Err(LullError::at(
                            ErrorKind::TempError,
                            format!(
                                "temp.{} target '{}' is not a temp variable declared in scope",
                                helper, name
                            ),
                            target.line,
                            target.col,
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}
