//! `lull` AST → bytecode compiler (Phase 3).
//!
//! - Functions/closures: captured local variables are wrapped in a shared cell
//!   via `MakeCell`; closures use `GetUpvalue`/`SetUpvalue`.
//! - Classes: field initializers and methods are compiled as hidden function
//!   prototypes; `MakeClass` turns them into a runtime class.
//! - `temp` variables are accessed only through special opcodes; they cannot be
//!   captured by closures.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::ast::*;
use crate::bytecode::*;
use crate::error::{ErrorKind, LullError};

/// Access info pointing to the `temp` target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TempTarget {
    Local { slot: u16, tid: u32 },
}

/// A visible local variable (or hidden local).
#[derive(Debug, Clone)]
struct LocalVar {
    name: String,
    slot: u16,
    #[allow(dead_code)]
    is_val: bool,
    is_temp: bool,
    temp_target: Option<TempTarget>,
    type_tag: Option<TypeRef>,
}

#[derive(Debug, Default)]
struct Scope {
    locals: Vec<LocalVar>,
    /// Previous slot flags to restore when the scope closes (so `val`/type/cell
    /// info does not leak when a slot is reused).
    saved_flags: Vec<(u16, LocalFlag)>,
}

/// Global symbol info (for type checking and temp access).
///
/// A prototype-specific constant/temp_ref index is NOT stored: it is produced in
/// the current function's own constant/temp_ref pool on each use.
#[derive(Debug, Clone)]
struct GlobalSym {
    name: String,
    #[allow(dead_code)]
    is_val: bool,
    is_temp: bool,
    type_tag: Option<TypeRef>,
}

/// Global symbol table carried between REPL sessions.
#[derive(Debug, Clone, Default)]
pub(crate) struct ReplGlobals {
    symbols: HashMap<String, GlobalSym>,
}

/// Control context: loop or switch.
#[derive(Debug)]
struct Ctrl {
    is_loop: bool,
    is_repeat: bool,
    break_jumps: Vec<usize>,
    continue_jumps: Vec<usize>,
    break_depth: u16,
    continue_depth: u16,
    try_depth: usize,
    repeat_scope_idx: usize,
    repeat_body_base: u16,
    repeat_sites: Vec<(usize, u16)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ConstKey {
    NumberBits(u64),
    String(String),
}

/// Compilation state of a single function.
struct FnState {
    name: Arc<str>,
    code: Vec<OpCode>,
    constants: Vec<Constant>,
    constant_map: HashMap<ConstKey, u32>,
    lines: Vec<(u32, u32)>,
    decl_infos: Vec<DeclInfo>,
    cmp_jumps: Vec<CmpJumpInfo>,
    call_args: Vec<CallArgInfo>,
    const_chains: Vec<ConstChainInfo>,
    local_flags: Vec<LocalFlag>,
    local_count: u16,
    temp_infos: Vec<TempInfo>,
    temp_refs: Vec<TempRef>,
    scopes: Vec<Scope>,
    next_slot: u16,
    ctrls: Vec<Ctrl>,
    try_stack: Vec<usize>,
    cur_line: u32,
    cur_col: u32,
    upvalues: Vec<UpvalueDesc>,
    captured: HashSet<String>,
    capture_sites: HashMap<String, (u32, u32)>,
    arity: u8,
    min_arity: u8,
    has_defaults: bool,
    is_method: bool,
    exports: Vec<Arc<str>>,
    has_explicit_return: bool,
    return_type: Option<TypeRef>,
}

impl FnState {
    fn new(name: Arc<str>, capture: CaptureInfo) -> Self {
        let CaptureInfo {
            names: captured,
            sites: capture_sites,
        } = capture;
        Self {
            name,
            code: Vec::new(),
            constants: Vec::new(),
            constant_map: HashMap::new(),
            lines: Vec::new(),
            decl_infos: Vec::new(),
            cmp_jumps: Vec::new(),
            call_args: Vec::new(),
            const_chains: Vec::new(),
            local_flags: Vec::new(),
            local_count: 0,
            temp_infos: Vec::new(),
            temp_refs: Vec::new(),
            scopes: vec![Scope::default()],
            next_slot: 0,
            ctrls: Vec::new(),
            try_stack: Vec::new(),
            cur_line: 0,
            cur_col: 0,
            upvalues: Vec::new(),
            captured,
            capture_sites,
            arity: 0,
            min_arity: 0,
            has_defaults: false,
            is_method: false,
            exports: Vec::new(),
            has_explicit_return: false,
            return_type: None,
        }
    }
}

struct Compiler {
    source_name: Arc<str>,
    globals: HashMap<String, GlobalSym>,
    functions: Vec<FnState>,
    /// In REPL mode, top-level declarations are written to the persistent global environment.
    repl_globals: bool,
}

/// Compiles the main program body.
pub fn compile(program: &Program, source_name: &str) -> Result<Arc<FunctionProto>, LullError> {
    compile_with_globals(program, source_name, false, HashMap::new()).map(|(p, _)| p)
}

/// Compiles for REPL input: returns the value of the last top-level expression
/// statement, otherwise the result is `nil`. It seeds from the global symbol
/// table of previous evals and returns the updated table.
pub(crate) fn compile_repl(
    program: &Program,
    source_name: &str,
    globals: &ReplGlobals,
) -> Result<(Arc<FunctionProto>, ReplGlobals), LullError> {
    compile_with_globals(program, source_name, true, globals.symbols.clone())
}

fn compile_with_globals(
    program: &Program,
    source_name: &str,
    repl_last_expr: bool,
    globals: HashMap<String, GlobalSym>,
) -> Result<(Arc<FunctionProto>, ReplGlobals), LullError> {
    let mut c = Compiler {
        source_name: Arc::from(source_name),
        globals,
        functions: Vec::new(),
        repl_globals: repl_last_expr,
    };
    let captured = scan_function_captures(&[], &program.items, false);
    let mut main = FnState::new(Arc::from("<main>"), captured);
    main.arity = 0;
    main.min_arity = 0;
    c.functions.push(main);
    if repl_last_expr {
        match program.items.split_last() {
            Some((last, rest)) => {
                c.compile_items(rest)?;
                if let StmtKind::Expr(e) = &last.kind {
                    c.set_pos(last.line, last.col);
                    c.compile_expr(e)?;
                    c.emit(OpCode::Return, last.line, last.col);
                } else {
                    c.compile_stmt(last)?;
                    c.emit(OpCode::ReturnNil, 0, 0);
                }
            }
            None => {
                c.emit(OpCode::ReturnNil, 0, 0);
            }
        }
    } else {
        c.compile_items(&program.items)?;
        c.emit(OpCode::ReturnNil, 0, 0);
    }
    let source_name = c.source_name.clone();
    let f = c.functions.pop().expect("main fn");
    let proto = Arc::new(finish_state(f, source_name, false, true));
    Ok((proto, ReplGlobals { symbols: c.globals }))
}

fn finish_state(
    f: FnState,
    source_name: Arc<str>,
    is_method: bool,
    main_exports: bool,
) -> FunctionProto {
    FunctionProto {
        name: f.name,
        source_name,
        arity: f.arity,
        min_arity: f.min_arity,
        param_names: Vec::new(),
        has_defaults: f.has_defaults,
        is_method,
        chunk: Chunk {
            code: f.code,
            constants: f.constants,
            lines: f.lines,
            decl_infos: f.decl_infos,
            cmp_jumps: f.cmp_jumps,
            call_args: f.call_args,
            const_chains: f.const_chains,
        },
        local_count: f.local_count,
        local_flags: f.local_flags,
        temp_infos: f.temp_infos,
        temp_refs: f.temp_refs,
        upvalues: f.upvalues,
        exports: if main_exports { f.exports } else { Vec::new() },
        has_explicit_return: f.has_explicit_return,
        owner_class: None,
    }
}

// ----------------------------------------------------------------------
// Capture pre-analysis
// ----------------------------------------------------------------------

/// Result of the capture pre-analysis: the names declared in the function that
/// are referenced by a nested closure/function, plus the first reference site
/// of each name (used for `TempError` diagnostics).
#[derive(Debug, Default)]
struct CaptureInfo {
    names: HashSet<String>,
    sites: HashMap<String, (u32, u32)>,
}

impl CaptureInfo {
    fn record(&mut self, name: &str, line: u32, col: u32) {
        if self.names.insert(name.to_string()) {
            self.sites.insert(name.to_string(), (line, col));
        }
    }
}

fn scan_function_captures(
    params: &[Param],
    body: &[Stmt],
    is_method: bool,
) -> CaptureInfo {
    let mut declared: HashSet<String> = HashSet::new();
    if is_method {
        declared.insert("self".to_string());
    }
    for p in params {
        declared.insert(p.name.clone());
    }
    collect_declared_stmts(body, &mut declared);
    let mut refs = CaptureInfo::default();
    collect_nested_refs_stmts(body, &mut refs);
    let names: HashSet<String> = declared.intersection(&refs.names).cloned().collect();
    let mut sites = HashMap::new();
    for n in &names {
        if let Some(pos) = refs.sites.get(n) {
            sites.insert(n.clone(), *pos);
        }
    }
    CaptureInfo { names, sites }
}

fn collect_declared_stmts(stmts: &[Stmt], out: &mut HashSet<String>) {
    for s in stmts {
        collect_declared_stmt(s, out);
    }
}

fn collect_declared_stmt(s: &Stmt, out: &mut HashSet<String>) {
    match &s.kind {
        StmtKind::VarDecl { name, .. } => {
            out.insert(name.clone());
        }
        StmtKind::Function(decl) => {
            out.insert(decl.name.clone());
        }
        StmtKind::If {
            then_block,
            elifs,
            else_block,
            ..
        } => {
            collect_declared_stmts(then_block, out);
            for (_, b) in elifs {
                collect_declared_stmts(b, out);
            }
            if let Some(b) = else_block {
                collect_declared_stmts(b, out);
            }
        }
        StmtKind::While { body, .. } | StmtKind::Loop { body, .. } => {
            collect_declared_stmts(body, out);
        }
        StmtKind::Repeat { body, .. } => collect_declared_stmts(body, out),
        StmtKind::ForC { var, body, .. } => {
            out.insert(var.clone());
            collect_declared_stmts(body, out);
        }
        StmtKind::ForIn {
            key, value, body, ..
        } => {
            out.insert(key.clone());
            out.insert(value.clone());
            collect_declared_stmts(body, out);
        }
        StmtKind::Switch { cases, default, .. } => {
            for c in cases {
                collect_declared_stmts(&c.body, out);
            }
            if let Some(b) = default {
                collect_declared_stmts(b, out);
            }
        }
        StmtKind::Try {
            body,
            catch_name,
            catch_body,
            ..
        } => {
            out.insert(catch_name.clone());
            collect_declared_stmts(body, out);
            collect_declared_stmts(catch_body, out);
        }
        StmtKind::Block(b) => collect_declared_stmts(b, out),
        _ => {}
    }
}

/// Walks expressions in our own body; when it sees a nested function/class,
/// adds ALL identifiers inside them to `out`.
fn collect_nested_refs_stmts(stmts: &[Stmt], out: &mut CaptureInfo) {
    for s in stmts {
        collect_nested_refs_stmt(s, out);
    }
}

fn collect_nested_refs_stmt(s: &Stmt, out: &mut CaptureInfo) {
    match &s.kind {
        StmtKind::VarDecl { init, .. } => {
            if let Some(e) = init {
                collect_nested_refs_expr(e, out);
            }
        }
        StmtKind::Function(decl) => {
            free_refs_function(&decl.params, false, &decl.body, &mut Vec::new(), out);
        }
        StmtKind::Expr(e) => collect_nested_refs_expr(e, out),
        StmtKind::Assign { target, value, .. } => {
            collect_nested_refs_expr(target, out);
            collect_nested_refs_expr(value, out);
        }
        StmtKind::Update { target, .. } => collect_nested_refs_expr(target, out),
        StmtKind::Return(opt) => {
            if let Some(e) = opt {
                collect_nested_refs_expr(e, out);
            }
        }
        StmtKind::If {
            cond,
            then_block,
            elifs,
            else_block,
        } => {
            collect_nested_refs_expr(cond, out);
            collect_nested_refs_stmts(then_block, out);
            for (c, b) in elifs {
                collect_nested_refs_expr(c, out);
                collect_nested_refs_stmts(b, out);
            }
            if let Some(b) = else_block {
                collect_nested_refs_stmts(b, out);
            }
        }
        StmtKind::While { cond, body } => {
            collect_nested_refs_expr(cond, out);
            collect_nested_refs_stmts(body, out);
        }
        StmtKind::Loop { delay, body } => {
            if let Some(d) = delay {
                collect_nested_refs_expr(d, out);
            }
            collect_nested_refs_stmts(body, out);
        }
        StmtKind::Repeat { body, until } => {
            collect_nested_refs_stmts(body, out);
            collect_nested_refs_expr(until, out);
        }
        StmtKind::ForC {
            init,
            cond,
            step,
            body,
            ..
        } => {
            collect_nested_refs_expr(init, out);
            collect_nested_refs_expr(cond, out);
            collect_nested_refs_stmt(step, out);
            collect_nested_refs_stmts(body, out);
        }
        StmtKind::ForIn {
            iterable, body, ..
        } => {
            collect_nested_refs_expr(iterable, out);
            collect_nested_refs_stmts(body, out);
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            if let Some(s) = subject {
                collect_nested_refs_expr(s, out);
            }
            for c in cases {
                for t in &c.tests {
                    match t {
                        CaseTest::Expr(e) | CaseTest::Eq(e) | CaseTest::Rel(_, e) => {
                            collect_nested_refs_expr(e, out)
                        }
                    }
                }
                collect_nested_refs_stmts(&c.body, out);
            }
            if let Some(b) = default {
                collect_nested_refs_stmts(b, out);
            }
        }
        StmtKind::Try {
            body, catch_body, ..
        } => {
            collect_nested_refs_stmts(body, out);
            collect_nested_refs_stmts(catch_body, out);
        }
        StmtKind::Block(b) => collect_nested_refs_stmts(b, out),
        StmtKind::Break(_) | StmtKind::Continue | StmtKind::Empty => {}
    }
}

fn collect_nested_refs_expr(e: &Expr, out: &mut CaptureInfo) {
    match &e.kind {
        ExprKind::Function { params, body, .. } => {
            free_refs_function(params, false, body, &mut Vec::new(), out);
        }
        ExprKind::Class(members) => {
            for m in members {
                match m {
                    ClassMember::Field { init, .. } => {
                        free_refs_expr(init, &mut Vec::new(), out);
                    }
                    ClassMember::Method { params, body, .. } => {
                        free_refs_function(params, true, body, &mut Vec::new(), out);
                    }
                }
            }
        }
        ExprKind::Unary(_, a) => collect_nested_refs_expr(a, out),
        ExprKind::Binary(_, a, b) => {
            collect_nested_refs_expr(a, out);
            collect_nested_refs_expr(b, out);
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            collect_nested_refs_expr(cond, out);
            collect_nested_refs_expr(then_expr, out);
            collect_nested_refs_expr(else_expr, out);
        }
        ExprKind::Table(entries) => {
            for entry in entries {
                match entry {
                    TableEntry::Positional(x) => collect_nested_refs_expr(x, out),
                    TableEntry::Named { value, .. } => collect_nested_refs_expr(value, out),
                    TableEntry::Dynamic { key, value } => {
                        collect_nested_refs_expr(key, out);
                        collect_nested_refs_expr(value, out);
                    }
                }
            }
        }
        ExprKind::Call { callee, args } => {
            collect_nested_refs_expr(callee, out);
            for a in args {
                collect_nested_refs_expr(a, out);
            }
        }
        ExprKind::GetMember { object, .. } => collect_nested_refs_expr(object, out),
        ExprKind::GetIndex { object, key } => {
            collect_nested_refs_expr(object, out);
            collect_nested_refs_expr(key, out);
        }
        ExprKind::Import(p) => collect_nested_refs_expr(p, out),
        ExprKind::TempOp { args, .. } => {
            for a in args {
                collect_nested_refs_expr(a, out);
            }
        }
        ExprKind::InterpString(parts) => {
            for part in parts {
                if let InterpPart::Expr(e) = part {
                    collect_nested_refs_expr(e, out);
                }
            }
        }
        ExprKind::Number(_)
        | ExprKind::String(_)
        | ExprKind::Bool(_)
        | ExprKind::Nil
        | ExprKind::Ident(_) => {}
    }
}

/// Scope stack used by the capture pre-analysis walk inside nested
/// functions. It mirrors the compiler's block scoping: a name declared in a
/// nested function/closure (parameter, local, loop/catch variable, ...) is
/// that function's own local and must not mark an enclosing variable of the
/// same name as captured.
type RefScopes = Vec<HashSet<String>>;

fn is_shadowed(scopes: &[HashSet<String>], name: &str) -> bool {
    scopes.iter().any(|s| s.contains(name))
}

fn declare_in_scope(scopes: &mut RefScopes, name: &str) {
    if let Some(top) = scopes.last_mut() {
        top.insert(name.to_string());
    }
}

/// Walks a block in its own scope.
fn free_refs_block(block: &Block, scopes: &mut RefScopes, out: &mut CaptureInfo) {
    scopes.push(HashSet::new());
    free_refs_stmts(block, scopes, out);
    scopes.pop();
}

/// Collects the identifiers referenced inside a nested function/closure
/// `(params, body)` that are not declared by that function itself, adding
/// them to `out` (which belongs to the enclosing capture scan).
fn free_refs_function(
    params: &[Param],
    is_method: bool,
    body: &Block,
    scopes: &mut RefScopes,
    out: &mut CaptureInfo,
) {
    scopes.push(HashSet::new());
    {
        let top = scopes.last_mut().expect("scope just pushed");
        if is_method {
            top.insert("self".to_string());
        }
        for p in params {
            top.insert(p.name.clone());
        }
    }
    // Parameter defaults are evaluated in the callee's own frame/scope.
    for p in params {
        if let Some(d) = &p.default {
            free_refs_expr(d, scopes, out);
        }
    }
    free_refs_stmts(body, scopes, out);
    scopes.pop();
}

/// Collects all free identifiers in a statement list (including nested functions).
fn free_refs_stmts(stmts: &[Stmt], scopes: &mut RefScopes, out: &mut CaptureInfo) {
    for s in stmts {
        free_refs_stmt(s, scopes, out);
    }
}

fn free_refs_stmt(s: &Stmt, scopes: &mut RefScopes, out: &mut CaptureInfo) {
    match &s.kind {
        StmtKind::VarDecl { name, init, .. } => {
            if let Some(e) = init {
                free_refs_expr(e, scopes, out);
            }
            declare_in_scope(scopes, name);
        }
        StmtKind::Function(decl) => {
            // The body sees the enclosing scopes first; the function's own
            // name is declared in the current scope afterwards.
            free_refs_function(&decl.params, false, &decl.body, scopes, out);
            declare_in_scope(scopes, &decl.name);
        }
        StmtKind::Expr(e) => free_refs_expr(e, scopes, out),
        StmtKind::Assign { target, value, .. } => {
            free_refs_expr(target, scopes, out);
            free_refs_expr(value, scopes, out);
        }
        StmtKind::Update { target, .. } => free_refs_expr(target, scopes, out),
        StmtKind::Return(opt) => {
            if let Some(e) = opt {
                free_refs_expr(e, scopes, out);
            }
        }
        StmtKind::If {
            cond,
            then_block,
            elifs,
            else_block,
        } => {
            free_refs_expr(cond, scopes, out);
            free_refs_block(then_block, scopes, out);
            for (c, b) in elifs {
                free_refs_expr(c, scopes, out);
                free_refs_block(b, scopes, out);
            }
            if let Some(b) = else_block {
                free_refs_block(b, scopes, out);
            }
        }
        StmtKind::While { cond, body } => {
            free_refs_expr(cond, scopes, out);
            free_refs_block(body, scopes, out);
        }
        StmtKind::Loop { delay, body } => {
            if let Some(d) = delay {
                free_refs_expr(d, scopes, out);
            }
            free_refs_block(body, scopes, out);
        }
        StmtKind::Repeat { body, until } => {
            free_refs_block(body, scopes, out);
            free_refs_expr(until, scopes, out);
        }
        StmtKind::ForC {
            var,
            init,
            cond,
            step,
            body,
            ..
        } => {
            scopes.push(HashSet::new());
            free_refs_expr(init, scopes, out);
            declare_in_scope(scopes, var);
            free_refs_expr(cond, scopes, out);
            free_refs_stmt(step, scopes, out);
            free_refs_block(body, scopes, out);
            scopes.pop();
        }
        StmtKind::ForIn {
            key,
            value,
            iterable,
            body,
        } => {
            scopes.push(HashSet::new());
            free_refs_expr(iterable, scopes, out);
            declare_in_scope(scopes, key);
            declare_in_scope(scopes, value);
            free_refs_block(body, scopes, out);
            scopes.pop();
        }
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            scopes.push(HashSet::new());
            if let Some(s) = subject {
                free_refs_expr(s, scopes, out);
            }
            for c in cases {
                for t in &c.tests {
                    match t {
                        CaseTest::Expr(e) | CaseTest::Eq(e) | CaseTest::Rel(_, e) => {
                            free_refs_expr(e, scopes, out)
                        }
                    }
                }
                free_refs_block(&c.body, scopes, out);
            }
            if let Some(b) = default {
                free_refs_block(b, scopes, out);
            }
            scopes.pop();
        }
        StmtKind::Try {
            body,
            catch_name,
            catch_body,
            ..
        } => {
            free_refs_block(body, scopes, out);
            scopes.push(HashSet::new());
            declare_in_scope(scopes, catch_name);
            free_refs_stmts(catch_body, scopes, out);
            scopes.pop();
        }
        StmtKind::Block(b) => free_refs_block(b, scopes, out),
        StmtKind::Break(_) | StmtKind::Continue | StmtKind::Empty => {}
    }
}

fn free_refs_expr(e: &Expr, scopes: &mut RefScopes, out: &mut CaptureInfo) {
    match &e.kind {
        ExprKind::Ident(name) => {
            if name != "_" && !is_shadowed(scopes, name) {
                out.record(name, e.line, e.col);
            }
        }
        ExprKind::Unary(_, a) => free_refs_expr(a, scopes, out),
        ExprKind::Binary(_, a, b) => {
            free_refs_expr(a, scopes, out);
            free_refs_expr(b, scopes, out);
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => {
            free_refs_expr(cond, scopes, out);
            free_refs_expr(then_expr, scopes, out);
            free_refs_expr(else_expr, scopes, out);
        }
        ExprKind::Function { params, body, .. } => {
            free_refs_function(params, false, body, scopes, out);
        }
        ExprKind::Class(members) => {
            for m in members {
                match m {
                    ClassMember::Field { init, .. } => free_refs_expr(init, scopes, out),
                    ClassMember::Method { params, body, .. } => {
                        free_refs_function(params, true, body, scopes, out);
                    }
                }
            }
        }
        ExprKind::Table(entries) => {
            for entry in entries {
                match entry {
                    TableEntry::Positional(x) => free_refs_expr(x, scopes, out),
                    TableEntry::Named { value, .. } => free_refs_expr(value, scopes, out),
                    TableEntry::Dynamic { key, value } => {
                        free_refs_expr(key, scopes, out);
                        free_refs_expr(value, scopes, out);
                    }
                }
            }
        }
        ExprKind::Call { callee, args } => {
            free_refs_expr(callee, scopes, out);
            for a in args {
                free_refs_expr(a, scopes, out);
            }
        }
        ExprKind::GetMember { object, .. } => free_refs_expr(object, scopes, out),
        ExprKind::GetIndex { object, key } => {
            free_refs_expr(object, scopes, out);
            free_refs_expr(key, scopes, out);
        }
        ExprKind::Import(p) => free_refs_expr(p, scopes, out),
        ExprKind::TempOp { target, args, .. } => {
            free_refs_expr(target, scopes, out);
            for a in args {
                free_refs_expr(a, scopes, out);
            }
        }
        ExprKind::InterpString(parts) => {
            for part in parts {
                if let InterpPart::Expr(e) = part {
                    free_refs_expr(e, scopes, out);
                }
            }
        }
        ExprKind::Number(_) | ExprKind::String(_) | ExprKind::Bool(_) | ExprKind::Nil => {}
    }
}

// ----------------------------------------------------------------------
// Compiler
// ----------------------------------------------------------------------

impl Compiler {
    fn cur(&self) -> &FnState {
        self.functions.last().expect("at least one function must exist")
    }

    fn cur_mut(&mut self) -> &mut FnState {
        self.functions.last_mut().expect("at least one function must exist")
    }

    fn depth(&self) -> usize {
        self.functions.len()
    }

    fn set_pos(&mut self, line: u32, col: u32) {
        let f = self.cur_mut();
        f.cur_line = line;
        f.cur_col = col;
    }

    fn emit(&mut self, op: OpCode, line: u32, col: u32) -> usize {
        let f = self.cur_mut();
        let ip = f.code.len();
        f.code.push(op);
        f.lines.push((line, col));
        ip
    }

    fn emit_here(&mut self, op: OpCode) -> usize {
        let (l, c) = {
            let f = self.cur();
            (f.cur_line, f.cur_col)
        };
        self.emit(op, l, c)
    }

    /// Emits a top-of-stack type check for a built-in or named class type.
    fn emit_type_check(&mut self, ty: &TypeRef, line: u32, col: u32) {
        match ty {
            TypeRef::Builtin(tag) => {
                self.emit(OpCode::CheckType(*tag), line, col);
            }
            TypeRef::Named(name) => {
                let cidx = self.string_const(name);
                self.emit(OpCode::CheckTypeNamed(cidx), line, col);
            }
        }
    }

    /// Stores `DeclGlobal` metadata in the chunk and returns its index.
    fn add_decl(&mut self, info: DeclInfo) -> u32 {
        let f = self.cur_mut();
        let idx = f.decl_infos.len() as u32;
        f.decl_infos.push(info);
        idx
    }

    /// Wraps the current local slot value in a cell in place
    /// (`GetLocal`; `MakeCell`; `SetLocal`).
    fn emit_cell_wrap_slot(&mut self, slot: u16, line: u32, col: u32) {
        self.emit(OpCode::GetLocal(slot), line, col);
        self.emit(OpCode::MakeCell, line, col);
        self.emit(OpCode::SetLocal(slot), line, col);
    }

    fn emit_jump(&mut self) -> usize {
        self.emit_here(OpCode::Jump(u32::MAX))
    }

    fn patch_jump(&mut self, ip: usize, target: usize) {
        let f = self.cur_mut();
        match &mut f.code[ip] {
            OpCode::Jump(t)
            | OpCode::JumpIfFalse(t)
            | OpCode::JumpIfFalseKeep(t)
            | OpCode::JumpIfTrueKeep(t)
            | OpCode::JumpIfNotNil(t)
            | OpCode::IterNext(t)
            | OpCode::PushTry(t)
            | OpCode::GetIndexJumpIfFalse(t)
            | OpCode::LtJumpIfFalse(t)
            | OpCode::LeJumpIfFalse(t)
            | OpCode::GtJumpIfFalse(t)
            | OpCode::GeJumpIfFalse(t)
            | OpCode::EqJumpIfFalse(t)
            | OpCode::NeJumpIfFalse(t) => *t = target as u32,
            OpCode::CmpJump(idx) | OpCode::CmpJumpRet(idx) => {
                let idx = *idx as usize;
                let target = target as u32;
                if let Some(info) = f.cmp_jumps.get_mut(idx) {
                    info.target = target;
                }
            }
            other => panic!("patch_jump: not a jump opcode: {:?}", other),
        }
    }

    /// Target of any jump-like opcode already emitted with a concrete target.
    fn op_jump_target(&self, op: &OpCode) -> Option<u32> {
        match op {
            OpCode::Jump(t)
            | OpCode::JumpIfFalse(t)
            | OpCode::JumpIfFalseKeep(t)
            | OpCode::JumpIfTrueKeep(t)
            | OpCode::JumpIfNotNil(t)
            | OpCode::IterNext(t)
            | OpCode::PushTry(t)
            | OpCode::GetIndexJumpIfFalse(t)
            | OpCode::LtJumpIfFalse(t)
            | OpCode::LeJumpIfFalse(t)
            | OpCode::GtJumpIfFalse(t)
            | OpCode::GeJumpIfFalse(t)
            | OpCode::EqJumpIfFalse(t)
            | OpCode::NeJumpIfFalse(t) => (*t != u32::MAX).then_some(*t),
            OpCode::IncLocalJump { target, .. } | OpCode::DecLocalJump { target, .. } => {
                (*target != u32::MAX).then_some(*target)
            }
            OpCode::CmpJump(idx) | OpCode::CmpJumpRet(idx) => {
                let f = self.cur();
                f.cmp_jumps
                    .get(*idx as usize)
                    .map(|c| c.target)
                    .filter(|t| *t != u32::MAX)
            }
            _ => None,
        }
    }

    /// True when some already-patched jump targets `target`; fusing the last
    /// instruction into a branch would otherwise move that landing pad.
    fn has_jump_to(&self, target: usize) -> bool {
        let f = self.cur();
        f.code
            .iter()
            .any(|op| self.op_jump_target(op) == Some(target as u32))
    }

    /// Emits a branch-on-false for the condition just compiled. Fuses a
    /// trailing `GetIndex` / comparison into a combined branch instruction
    /// when nothing jumps to the current code end.
    fn emit_branch_jump(&mut self) -> usize {
        let (l, c) = {
            let f = self.cur();
            (f.cur_line, f.cur_col)
        };
        let len = self.cur().code.len();
        if len > 0 && !self.has_jump_to(len) {
            let fused = match self.cur().code[len - 1] {
                OpCode::GetIndex => Some(OpCode::GetIndexJumpIfFalse(u32::MAX)),
                OpCode::Lt => Some(OpCode::LtJumpIfFalse(u32::MAX)),
                OpCode::Le => Some(OpCode::LeJumpIfFalse(u32::MAX)),
                OpCode::Gt => Some(OpCode::GtJumpIfFalse(u32::MAX)),
                OpCode::Ge => Some(OpCode::GeJumpIfFalse(u32::MAX)),
                OpCode::Eq => Some(OpCode::EqJumpIfFalse(u32::MAX)),
                OpCode::Ne => Some(OpCode::NeJumpIfFalse(u32::MAX)),
                _ => None,
            };
            if let Some(op) = fused {
                self.cur_mut().code[len - 1] = op;
                return len - 1;
            }
        }
        self.emit(OpCode::JumpIfFalse(u32::MAX), l, c)
    }

    /// Compiles a condition followed by a branch-if-false and returns the
    /// branch instruction's ip (for `patch_jump`).
    fn emit_cond_jump(&mut self, cond: &Expr) -> Result<usize, LullError> {
        if let Some((op, lhs, rhs)) = self.cmp_cond_parts(cond) {
            let len = self.cur().code.len();
            // A typed-parameter check immediately before the first comparison
            // (e.g. `if n <= 1` at the top of a body) is folded in place.
            let check = match len.checked_sub(1).and_then(|i| self.cur().code.get(i)) {
                Some(&OpCode::CheckLocalType { slot, tag }) => Some((slot, tag)),
                _ => None,
            };
            let idx = self.cur().cmp_jumps.len() as u32;
            self.cur_mut().cmp_jumps.push(CmpJumpInfo {
                op,
                lhs,
                rhs,
                target: u32::MAX,
                check,
                ret: None,
            });
            if check.is_some() {
                let f = self.cur_mut();
                f.code[len - 1] = OpCode::CmpJump(idx);
                // The folded type check may have been emitted before the
                // condition's own source position was set; attribute the
                // combined instruction to the condition in that case.
                if let Some(line) = f.lines.get_mut(len - 1) {
                    if *line == (0, 0) {
                        *line = (cond.line, cond.col);
                    }
                }
                return Ok(len - 1);
            }
            self.set_pos(cond.line, cond.col);
            return Ok(self.emit_here(OpCode::CmpJump(idx)));
        }
        self.compile_expr(cond)?;
        Ok(self.emit_branch_jump())
    }

    /// Matches conditions of the form `<local|number> <cmp> <local|number>`.
    fn cmp_cond_parts(&self, cond: &Expr) -> Option<(BinOp, CmpOperand, CmpOperand)> {
        let ExprKind::Binary(op, a, b) = &cond.kind else {
            return None;
        };
        if !matches!(
            op,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
        ) {
            return None;
        }
        let lhs = self.cmp_operand(a)?;
        let rhs = self.cmp_operand(b)?;
        if matches!(lhs, CmpOperand::Number(_)) && matches!(rhs, CmpOperand::Number(_)) {
            return None;
        }
        Some((*op, lhs, rhs))
    }

    fn cmp_operand(&self, e: &Expr) -> Option<CmpOperand> {
        match &e.kind {
            ExprKind::Number(n) => Some(CmpOperand::Number(*n)),
            ExprKind::Ident(name) => {
                let slot = self.plain_local(name)?;
                Some(CmpOperand::Local(slot))
            }
            _ => None,
        }
    }

    /// Slot of a plain (non-temp) local variable named `name`.
    fn plain_local(&self, name: &str) -> Option<u16> {
        let lv = self.lookup_local(name)?;
        if lv.is_temp {
            None
        } else {
            Some(lv.slot)
        }
    }

    /// Peephole for `global(local)` / `global(local <op> const)` / `global(const)`:
    /// collapses the callee + single argument into `CallGlobalArg`.
    fn try_fuse_global_call(&mut self, start_ip: usize) -> bool {
        let f = self.cur();
        let end = f.code.len();
        if end <= start_ip + 1 {
            return false;
        }
        let OpCode::GetGlobal(name) = f.code[start_ip] else {
            return false;
        };
        let args = &f.code[start_ip + 1..end];
        let kind = match args {
            [OpCode::GetLocal(slot)] => Some(CallArgKind::Local(*slot)),
            [OpCode::GetLocal(slot), opc] => {
                let (op, cidx) = match opc {
                    OpCode::AddConst(c) => (BinOp::Add, *c),
                    OpCode::SubConst(c) => (BinOp::Sub, *c),
                    OpCode::MulConst(c) => (BinOp::Mul, *c),
                    OpCode::DivConst(c) => (BinOp::Div, *c),
                    OpCode::ModConst(c) => (BinOp::Mod, *c),
                    _ => return false,
                };
                if matches!(f.constants.get(cidx as usize), Some(Constant::Number(_))) {
                    Some(CallArgKind::LocalConst {
                        slot: *slot,
                        op,
                        cidx,
                    })
                } else {
                    None
                }
            }
            [OpCode::Const(cidx)] => match f.constants.get(*cidx as usize) {
                Some(Constant::Number(_)) => Some(CallArgKind::Const(*cidx)),
                _ => None,
            },
            _ => None,
        };
        let Some(kind) = kind else {
            return false;
        };
        let f = self.cur_mut();
        let idx = f.call_args.len() as u32;
        f.call_args.push(CallArgInfo { name, kind });
        f.code.truncate(start_ip + 1);
        f.lines.truncate(start_ip + 1);
        f.code[start_ip] = OpCode::CallGlobalArg(idx);
        true
    }

    /// Opcode for `BinOp` with a Number constant on the right.
    fn bin_const_opcode(op: BinOp, cidx: u32) -> Option<OpCode> {
        Some(match op {
            BinOp::Add => OpCode::AddConst(cidx),
            BinOp::Sub => OpCode::SubConst(cidx),
            BinOp::Mul => OpCode::MulConst(cidx),
            BinOp::Div => OpCode::DivConst(cidx),
            BinOp::Mod => OpCode::ModConst(cidx),
            BinOp::Lt => OpCode::LtConst(cidx),
            BinOp::Le => OpCode::LeConst(cidx),
            BinOp::Gt => OpCode::GtConst(cidx),
            BinOp::Ge => OpCode::GeConst(cidx),
            BinOp::Eq => OpCode::EqConst(cidx),
            BinOp::Ne => OpCode::NeConst(cidx),
            BinOp::Pow | BinOp::And | BinOp::Or => return None,
        })
    }

    /// Opcode for `BinOp` with both operands in plain locals.
    fn bin_local_opcode(op: BinOp, a: u16, b: u16) -> Option<OpCode> {
        Some(match op {
            BinOp::Add => OpCode::AddLocal(a, b),
            BinOp::Sub => OpCode::SubLocal(a, b),
            BinOp::Mul => OpCode::MulLocal(a, b),
            BinOp::Div => OpCode::DivLocal(a, b),
            BinOp::Mod => OpCode::ModLocal(a, b),
            BinOp::Lt => OpCode::LtLocal(a, b),
            BinOp::Le => OpCode::LeLocal(a, b),
            BinOp::Gt => OpCode::GtLocal(a, b),
            BinOp::Ge => OpCode::GeLocal(a, b),
            BinOp::Eq => OpCode::EqLocal(a, b),
            BinOp::Ne => OpCode::NeLocal(a, b),
            BinOp::Pow | BinOp::And | BinOp::Or => return None,
        })
    }

    /// Maps a compound assignment operator to the binary operator it applies.
    fn assign_binop(op: AssignOp) -> Option<BinOp> {
        Some(match op {
            AssignOp::Add => BinOp::Add,
            AssignOp::Sub => BinOp::Sub,
            AssignOp::Mul => BinOp::Mul,
            AssignOp::Div => BinOp::Div,
            AssignOp::Mod => BinOp::Mod,
            AssignOp::Pow => BinOp::Pow,
            AssignOp::Assign => return None,
        })
    }

    fn add_const(&mut self, c: Constant) -> u32 {
        let key = match &c {
            Constant::Number(n) => Some(ConstKey::NumberBits(if *n == 0.0 {
                0.0f64.to_bits()
            } else {
                n.to_bits()
            })),
            Constant::String(s) => Some(ConstKey::String(s.to_string())),
            Constant::Function(_) | Constant::Class(_) => None,
        };
        let f = self.cur_mut();
        if let Some(key) = key {
            if let Some(&idx) = f.constant_map.get(&key) {
                return idx;
            }
            let idx = f.constants.len() as u32;
            f.constants.push(c);
            f.constant_map.insert(key, idx);
            idx
        } else {
            let idx = f.constants.len() as u32;
            f.constants.push(c);
            idx
        }
    }

    fn string_const(&mut self, s: &str) -> u32 {
        self.add_const(Constant::String(Arc::from(s)))
    }

    fn number_const(&mut self, n: f64) -> u32 {
        self.add_const(Constant::Number(n))
    }

    fn add_temp_ref(&mut self, r: TempRef) -> u32 {
        let f = self.cur_mut();
        let tid = f.temp_refs.len() as u32;
        f.temp_refs.push(r);
        tid
    }

    // ------------------------------------------------------------------
    // Scope / local helpers
    // ------------------------------------------------------------------

    fn open_scope(&mut self) {
        self.cur_mut().scopes.push(Scope::default());
    }

    fn close_scope(&mut self) {
        let scope = self.cur_mut().scopes.pop().unwrap_or_default();
        let count = scope.locals.len();
        for _ in 0..count {
            self.emit_here(OpCode::Pop);
            self.cur_mut().next_slot -= 1;
        }
        self.restore_flags(scope.saved_flags);
    }

    fn drop_scope_no_emit(&mut self) {
        let scope = self.cur_mut().scopes.pop().unwrap_or_default();
        self.cur_mut().next_slot -= scope.locals.len() as u16;
        self.restore_flags(scope.saved_flags);
    }

    fn restore_flags(&mut self, saved: Vec<(u16, LocalFlag)>) {
        let f = self.cur_mut();
        for (slot, flag) in saved.into_iter().rev() {
            if let Some(entry) = f.local_flags.get_mut(slot as usize) {
                *entry = flag;
            }
        }
    }

    fn declare_local(
        &mut self,
        name: &str,
        is_val: bool,
        is_temp: bool,
        temp_target: Option<TempTarget>,
        type_tag: Option<TypeRef>,
    ) -> u16 {
        let f = self.cur_mut();
        let slot = f.next_slot;
        f.next_slot += 1;
        if f.local_flags.len() <= slot as usize {
            f.local_flags.resize(slot as usize + 1, LocalFlag::default());
        }
        let prev_flag = f.local_flags[slot as usize].clone();
        let scope = f.scopes.last_mut().expect("at least one scope must exist");
        scope.saved_flags.push((slot, prev_flag));
        let is_cell = f.captured.contains(name);
        f.local_flags[slot as usize] = LocalFlag {
            is_val,
            type_tag: type_tag.clone(),
            is_cell,
        };
        if f.next_slot > f.local_count {
            f.local_count = f.next_slot;
        }
        f.scopes
            .last_mut()
            .expect("at least one scope must exist")
            .locals
            .push(LocalVar {
                name: name.to_string(),
                slot,
                is_val,
                is_temp,
                temp_target,
                type_tag,
            });
        slot
    }

    fn lookup_local(&self, name: &str) -> Option<LocalVar> {
        let f = self.cur();
        for scope in f.scopes.iter().rev() {
            for lv in scope.locals.iter().rev() {
                if lv.name == name {
                    return Some(lv.clone());
                }
            }
        }
        None
    }

    fn lookup_local_in(f: &FnState, name: &str) -> Option<LocalVar> {
        for scope in f.scopes.iter().rev() {
            for lv in scope.locals.iter().rev() {
                if lv.name == name {
                    return Some(lv.clone());
                }
            }
        }
        None
    }

    /// Adds an entry for `name` to the current function's (index `self.functions.len()-1`)
    /// upvalue list; if needed, creates chained upvalues in enclosing functions.
    /// Returns `None` if not found.
    fn resolve_upvalue(&mut self, name: &str) -> Option<u16> {
        self.resolve_upvalue_in(self.functions.len() - 1, name)
    }

    fn resolve_upvalue_in(&mut self, fn_idx: usize, name: &str) -> Option<u16> {
        if fn_idx == 0 {
            return None;
        }
        if let Some(existing) = self.functions[fn_idx]
            .upvalues
            .iter()
            .position(|u| u.name.as_ref() == name)
        {
            return Some(existing as u16);
        }
        let parent_idx = fn_idx - 1;
        if let Some(lv) = Self::lookup_local_in(&self.functions[parent_idx], name) {
            if lv.is_temp {
                // temp variables cannot be captured by closures.
                return None;
            }
            // The parent local must be a cell (the pre-analysis guarantees this).
            self.functions[parent_idx].captured.insert(name.to_string());
            let desc = UpvalueDesc {
                source: UpvalueSource::ParentLocal(lv.slot),
                name: Arc::from(name),
                is_val: lv.is_val,
                type_tag: lv.type_tag,
            };
            let idx = self.functions[fn_idx].upvalues.len() as u16;
            self.functions[fn_idx].upvalues.push(desc);
            return Some(idx);
        }
        if let Some(pidx) = self.resolve_upvalue_in(parent_idx, name) {
            let pdesc = self.functions[parent_idx].upvalues[pidx as usize].clone();
            let desc = UpvalueDesc {
                source: UpvalueSource::ParentUpvalue(pidx),
                name: Arc::from(name),
                is_val: pdesc.is_val,
                type_tag: pdesc.type_tag,
            };
            let idx = self.functions[fn_idx].upvalues.len() as u16;
            self.functions[fn_idx].upvalues.push(desc);
            return Some(idx);
        }
        None
    }

    /// Rejects a `temp` local declaration whose name is captured by a closure.
    fn reject_captured_temp(&self, name: &str, line: u32, col: u32) -> Result<(), LullError> {
        if self.cur().captured.contains(name) {
            let (site_line, site_col) = self
                .cur()
                .capture_sites
                .get(name)
                .copied()
                .unwrap_or((line, col));
            return Err(LullError::at(
                ErrorKind::TempError,
                format!(
                    "temp '{}' variable cannot be captured by a closure (declared at line {})",
                    name, line
                ),
                site_line,
                site_col,
            ));
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Statement compilation
    // ------------------------------------------------------------------

    fn compile_items(&mut self, items: &[Stmt]) -> Result<(), LullError> {
        for s in items {
            self.compile_stmt(s)?;
        }
        Ok(())
    }

    fn compile_block_scoped(&mut self, block: &Block) -> Result<(), LullError> {
        self.open_scope();
        self.compile_items(block)?;
        self.close_scope();
        Ok(())
    }

    fn compile_stmt(&mut self, stmt: &Stmt) -> Result<(), LullError> {
        self.set_pos(stmt.line, stmt.col);
        match &stmt.kind {
            StmtKind::VarDecl {
                visibility,
                mutability,
                temp,
                name,
                ty,
                init,
            } => self.compile_var_decl(
                *visibility,
                *mutability,
                *temp,
                name,
                ty.clone(),
                init.as_ref(),
                stmt.line,
                stmt.col,
            ),
            StmtKind::Function(decl) => self.compile_fn_decl(decl, stmt.line, stmt.col),
            StmtKind::Expr(e) => {
                self.compile_expr(e)?;
                self.emit(OpCode::Pop, stmt.line, stmt.col);
                Ok(())
            }
            StmtKind::Assign { target, op, value } => {
                self.compile_assign(target, *op, value, stmt.line, stmt.col)
            }
            StmtKind::Update { target, inc } => self.compile_update(target, *inc, stmt.line, stmt.col),
            StmtKind::Return(opt) => {
                self.cur_mut().has_explicit_return = true;
                match opt {
                    Some(e) => match self.cur().return_type.clone() {
                        Some(TypeRef::Builtin(tag)) => {
                            if let ExprKind::Ident(name) = &e.kind {
                                if name != "_" {
                                    if let Some(slot) = self.plain_local(name) {
                                        self.emit(
                                            OpCode::LocalReturnTyped { slot, tag },
                                            stmt.line,
                                            stmt.col,
                                        );
                                        return Ok(());
                                    }
                                }
                            }
                            self.compile_expr(e)?;
                            let len = self.cur().code.len();
                            let bin = if len > 0
                                && !self.has_jump_to(len)
                                && !self.has_jump_to(len - 1)
                            {
                                match self.cur().code[len - 1] {
                                    OpCode::Add => Some(BinOp::Add),
                                    OpCode::Sub => Some(BinOp::Sub),
                                    OpCode::Mul => Some(BinOp::Mul),
                                    OpCode::Div => Some(BinOp::Div),
                                    OpCode::Mod => Some(BinOp::Mod),
                                    _ => None,
                                }
                            } else {
                                None
                            };
                            if let Some(op) = bin {
                                let f = self.cur_mut();
                                f.code[len - 1] = OpCode::BinReturnTyped { op, tag };
                                f.lines[len - 1] = (stmt.line, stmt.col);
                            } else {
                                self.emit(OpCode::ReturnTyped(tag), stmt.line, stmt.col);
                            }
                        }
                        Some(TypeRef::Named(name)) => {
                            self.compile_expr(e)?;
                            let cidx = self.string_const(&name);
                            self.emit(OpCode::CheckTypeNamed(cidx), stmt.line, stmt.col);
                            self.emit(OpCode::Return, stmt.line, stmt.col);
                        }
                        None => {
                            self.compile_expr(e)?;
                            self.emit(OpCode::Return, stmt.line, stmt.col);
                        }
                    },
                    None => {
                        self.emit(OpCode::ReturnNil, stmt.line, stmt.col);
                    }
                }
                Ok(())
            }
            StmtKind::If {
                cond,
                then_block,
                elifs,
                else_block,
            } => self.compile_if(cond, then_block, elifs, else_block.as_ref()),
            StmtKind::While { cond, body } => self.compile_while(cond, body),
            StmtKind::Loop { delay, body } => self.compile_loop(delay.as_ref(), body),
            StmtKind::Repeat { body, until } => self.compile_repeat(body, until),
            StmtKind::ForC {
                var,
                ty,
                init,
                cond,
                step,
                body,
            } => self.compile_for_c(var, ty.clone(), init, cond, step, body, stmt.line, stmt.col),
            StmtKind::ForIn {
                key,
                value,
                iterable,
                body,
            } => self.compile_for_in(key, value, iterable, body, stmt.line, stmt.col),
            StmtKind::Switch {
                subject,
                cases,
                default,
            } => self.compile_switch(subject.as_ref(), cases, default.as_ref(), stmt.line, stmt.col),
            StmtKind::Break(target) => self.compile_break(*target, stmt.line, stmt.col),
            StmtKind::Continue => self.compile_continue(stmt.line, stmt.col),
            StmtKind::Try {
                body,
                catch_name,
                catch_kind,
                catch_body,
            } => self.compile_try(
                body,
                catch_name,
                catch_kind.as_deref(),
                catch_body,
                stmt.line,
                stmt.col,
            ),
            StmtKind::Block(b) => self.compile_block_scoped(b),
            StmtKind::Empty => Ok(()),
        }
    }

    // ------------------------------------------------------------------
    // Function compilation
    // ------------------------------------------------------------------

    fn compile_fn_decl(&mut self, decl: &FnDecl, line: u32, col: u32) -> Result<(), LullError> {
        let is_global = (decl.visibility.is_public() || self.repl_globals) && self.depth() == 1;
        if is_global {
            // Public/global function: bound to the global environment and exported.
            let closure_const = self.compile_function_proto(
                &decl.name,
                &decl.params,
                decl.return_type.clone(),
                &decl.body,
                false,
                None,
                line,
                col,
            )?;
            self.emit(OpCode::MakeClosure(closure_const), line, col);
            let name_const = self.string_const(&decl.name);
            let decl_idx = self.add_decl(DeclInfo {
                name: name_const,
                is_val: false,
                is_temp: false,
                read: None,
                write: None,
                type_tag: None,
            });
            self.emit(OpCode::DeclGlobal(decl_idx), line, col);
            self.globals.insert(
                decl.name.clone(),
                GlobalSym {
                    name: decl.name.clone(),
                    is_val: false,
                    is_temp: false,
                    type_tag: None,
                },
            );
            if self.depth() == 1 && !self.cur().exports.iter().any(|e| e.as_ref() == decl.name) {
                self.cur_mut().exports.push(Arc::from(decl.name.as_str()));
            }
            return Ok(());
        }

        // Local function: the slot (a cell if needed) is prepared first, then the
        // body is compiled (the name must be visible for recursion).
        let captured = self.cur().captured.contains(&decl.name);
        let slot;
        if captured {
            self.emit(OpCode::Nil, line, col);
            self.emit(OpCode::MakeCell, line, col);
            slot = self.declare_local(&decl.name, false, false, None, None);
            let closure_const = self.compile_function_proto(
                &decl.name,
                &decl.params,
                decl.return_type.clone(),
                &decl.body,
                false,
                None,
                line,
                col,
            )?;
            self.emit(OpCode::MakeClosure(closure_const), line, col);
            self.emit(OpCode::SetLocal(slot), line, col);
        } else {
            let closure_const = self.compile_function_proto(
                &decl.name,
                &decl.params,
                decl.return_type.clone(),
                &decl.body,
                false,
                None,
                line,
                col,
            )?;
            self.emit(OpCode::MakeClosure(closure_const), line, col);
            slot = self.declare_local(&decl.name, false, false, None, None);
        }
        let _ = slot;
        Ok(())
    }

    /// Compiles a function/method/field-initializer prototype and adds it to the
    /// current function's constant pool as `Constant::Function`, returning its index.
    #[allow(clippy::too_many_arguments)]
    fn compile_function_proto(
        &mut self,
        name: &str,
        params: &[Param],
        return_type: Option<TypeRef>,
        body: &Block,
        is_method: bool,
        owner_class: Option<Arc<str>>,
        line: u32,
        col: u32,
    ) -> Result<u32, LullError> {
        let captured = scan_function_captures(params, body, is_method);
        // Parameter names are not removed from the captured set: the body resolves
        // its own parameters as locals; the pre-analysis only matters for outer locals.
        let mut state = FnState::new(Arc::from(name), captured);
        state.is_method = is_method;
        let mut arity = 0u8;
        let mut min_arity = 0u8;
        let mut has_defaults = false;
        for p in params {
            if p.default.is_some() {
                has_defaults = true;
            } else {
                min_arity = min_arity.saturating_add(1);
            }
            arity = arity.saturating_add(1);
        }
        // Store parameter names in the prototype (for disasm / future debugging).
        let mut param_names = Vec::with_capacity(params.len());
        for p in params {
            param_names.push(Arc::from(p.name.as_str()));
        }
        state.arity = arity;
        state.min_arity = min_arity;
        state.has_defaults = has_defaults;
        state.return_type = return_type.clone();
        state.cur_line = line;
        state.cur_col = col;

        self.functions.push(state);
        let result =
            self.compile_function_body(params, return_type, body, is_method, line, col);
        let state = self.functions.pop().expect("function state");
        result?;

        let mut proto = finish_state(state, self.source_name.clone(), is_method, false);
        proto.param_names = param_names;
        proto.owner_class = owner_class;
        let idx = self.add_const(Constant::Function(Arc::new(proto)));
        Ok(idx)
    }

    fn compile_function_body(
        &mut self,
        params: &[Param],
        return_type: Option<TypeRef>,
        body: &Block,
        is_method: bool,
        fn_line: u32,
        fn_col: u32,
    ) -> Result<(), LullError> {
        // Slot 0: `self` in methods.
        if is_method {
            self.declare_local("self", true, false, None, None);
        }
        let first_param_slot = if is_method { 1u16 } else { 0u16 };
        for p in params {
            self.declare_local(&p.name, false, false, None, p.ty.clone());
        }
        // Captured parameters (and `self` in methods) are wrapped in a cell before
        // the body runs; closures share this cell.
        if is_method && self.cur().captured.contains("self") {
            self.emit_cell_wrap_slot(0, 0, 0);
        }
        for (i, p) in params.iter().enumerate() {
            if self.cur().captured.contains(&p.name) {
                let slot = first_param_slot + i as u16;
                self.emit_cell_wrap_slot(slot, 0, 0);
            }
        }
        // Default parameter prologue: evaluate if the argument is missing/nil.
        for (i, p) in params.iter().enumerate() {
            if let Some(default) = &p.default {
                let slot = first_param_slot + i as u16;
                let line = default.line;
                let col = default.col;
                self.set_pos(line, col);
                self.emit(OpCode::GetLocal(slot), line, col);
                let j_not_nil = self.emit_here(OpCode::JumpIfNotNil(u32::MAX));
                self.emit_here(OpCode::Pop);
                self.compile_expr(default)?;
                self.emit_here(OpCode::SetLocal(slot));
                let j_end = self.emit_jump();
                let not_nil_ip = self.cur().code.len();
                self.patch_jump(j_not_nil, not_nil_ip);
                self.emit_here(OpCode::Pop);
                let end_ip = self.cur().code.len();
                self.patch_jump(j_end, end_ip);
            }
        }
        // Typed parameter checks. Attribute failures to the function's
        // declaration site (parameters carry no source span of their own).
        for (i, p) in params.iter().enumerate() {
            if let Some(ty) = p.ty.clone() {
                let slot = first_param_slot + i as u16;
                let (line, col) = (fn_line, fn_col);
                match ty {
                    TypeRef::Builtin(tag) => {
                        self.emit(OpCode::CheckLocalType { slot, tag }, line, col);
                    }
                    TypeRef::Named(name) => {
                        self.emit(OpCode::GetLocal(slot), line, col);
                        let cidx = self.string_const(&name);
                        self.emit(OpCode::CheckTypeNamed(cidx), line, col);
                        self.emit(OpCode::Pop, line, col);
                    }
                }
            }
        }
        // Body.
        self.compile_items(body)?;
        // Implicit return.
        let (line, col) = {
            let f = self.cur();
            (f.cur_line, f.cur_col)
        };
        let _ = (return_type, line, col);
        self.emit(OpCode::ReturnNil, 0, 0);
        Ok(())
    }

    // ------------------------------------------------------------------
    // Variable declaration
    // ------------------------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn compile_var_decl(
        &mut self,
        visibility: Visibility,
        mutability: Mutability,
        temp: Option<TempQuota>,
        name: &str,
        ty: Option<TypeRef>,
        init: Option<&Expr>,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let is_val = mutability == Mutability::Val;
        let is_top = self.depth() == 1;
        let is_global = (visibility.is_public() || self.repl_globals) && is_top;

        if let Some(init) = init {
            // `val Fighter = class { ... }`: name the class after the variable
            // so it can be used as a type annotation.
            if let ExprKind::Class(members) = &init.kind {
                self.compile_class_expr(members, Some(name), init.line, init.col)?;
            } else {
                self.compile_expr(init)?;
            }
        } else {
            self.emit(OpCode::Nil, line, col);
        }

        if is_global {
            let name_const = self.string_const(name);
            let (is_temp, read, write) = match temp {
                Some(q) => (true, q.read, q.write),
                None => (false, None, None),
            };
            if let Some(t) = ty.as_ref() {
                self.emit_type_check(t, line, col);
            }
            let decl_idx = self.add_decl(DeclInfo {
                name: name_const,
                is_val,
                is_temp,
                read,
                write,
                type_tag: ty.clone(),
            });
            self.emit(OpCode::DeclGlobal(decl_idx), line, col);
            self.globals.insert(
                name.to_string(),
                GlobalSym {
                    name: name.to_string(),
                    is_val,
                    is_temp,
                    type_tag: ty,
                },
            );
            if is_top && !self.cur().exports.iter().any(|e| e.as_ref() == name) {
                self.cur_mut().exports.push(Arc::from(name));
            }
        } else {
            if temp.is_some() {
                self.reject_captured_temp(name, line, col)?;
            }
            let temp_target = if let Some(q) = temp {
                let slot = self.cur().next_slot;
                let info_idx = self.cur().temp_infos.len();
                self.cur_mut().temp_infos.push(TempInfo {
                    name: Arc::from(name),
                    slot,
                    init_read: q.read,
                    init_write: q.write,
                    is_val,
                });
                let tid = self.add_temp_ref(TempRef::FrameTemp(
                    u16::try_from(info_idx).expect("temp count exceeded the u16 limit"),
                ));
                self.emit(OpCode::InitTemp(info_idx as u32), line, col);
                Some(TempTarget::Local { slot, tid })
            } else {
                None
            };
            if let Some(t) = ty.as_ref() {
                self.emit_type_check(t, line, col);
            }
            // If the local is captured, wrap its value in a cell.
            let is_cell = self.cur().captured.contains(name);
            if is_cell {
                self.emit(OpCode::MakeCell, line, col);
            }
            self.declare_local(name, is_val, temp.is_some(), temp_target, ty);
        }
        Ok(())
    }

    // ------------------------------------------------------------------
    // Assignment / update
    // ------------------------------------------------------------------

    fn compile_ident_get(&mut self, name: &str, line: u32, col: u32) -> Result<(), LullError> {
        if let Some(lv) = self.lookup_local(name) {
            if lv.is_temp {
                if let Some(TempTarget::Local { tid, .. }) = lv.temp_target {
                    self.emit(OpCode::GetTemp(tid), line, col);
                } else {
                    unreachable!("must be a local temp target");
                }
            } else {
                self.emit(OpCode::GetLocal(lv.slot), line, col);
            }
            return Ok(());
        }
        if let Some(up) = self.resolve_upvalue(name) {
            self.emit(OpCode::GetUpvalue(up), line, col);
            return Ok(());
        }
        if let Some(g) = self.globals.get(name).cloned() {
            let name_const = self.string_const(&g.name);
            if g.is_temp {
                let tid = self.add_temp_ref(TempRef::GlobalTemp(name_const));
                self.emit(OpCode::GetTemp(tid), line, col);
            } else {
                self.emit(OpCode::GetGlobal(name_const), line, col);
            }
            return Ok(());
        }
        let name_const = self.string_const(name);
        self.emit(OpCode::GetGlobal(name_const), line, col);
        Ok(())
    }

    /// Writes the value on the stack to the target (with a type check if needed) and consumes it.
    fn compile_ident_set(
        &mut self,
        name: &str,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        if let Some(lv) = self.lookup_local(name) {
            let ty = lv.type_tag.clone();
            if lv.is_temp {
                if let Some(TempTarget::Local { tid, .. }) = lv.temp_target {
                    if let Some(t) = ty.as_ref() {
                        self.emit_type_check(t, line, col);
                    }
                    self.emit(OpCode::SetTemp(tid), line, col);
                } else {
                    unreachable!("must be a local temp target");
                }
            } else {
                if lv.is_val {
                    self.emit(OpCode::ThrowVal, line, col);
                }
                match (lv.is_val, ty) {
                    (false, Some(TypeRef::Builtin(tag))) => {
                        self.emit(
                            OpCode::SetLocalChecked { slot: lv.slot, tag },
                            line,
                            col,
                        );
                    }
                    (_, tag) => {
                        if let Some(t) = tag.as_ref() {
                            self.emit_type_check(t, line, col);
                        }
                        self.emit(OpCode::SetLocal(lv.slot), line, col);
                    }
                }
            }
            return Ok(());
        }
        if let Some(up) = self.resolve_upvalue(name) {
            let desc = self.cur().upvalues[up as usize].clone();
            if let Some(t) = desc.type_tag.as_ref() {
                self.emit_type_check(t, line, col);
            }
            self.emit(OpCode::SetUpvalue(up), line, col);
            return Ok(());
        }
        if let Some(g) = self.globals.get(name).cloned() {
            let name_const = self.string_const(&g.name);
            if g.is_temp {
                let tid = self.add_temp_ref(TempRef::GlobalTemp(name_const));
                if let Some(t) = g.type_tag.as_ref() {
                    self.emit_type_check(t, line, col);
                }
                self.emit(OpCode::SetTemp(tid), line, col);
            } else {
                if g.is_val {
                    self.emit(OpCode::ThrowVal, line, col);
                }
                if let Some(t) = g.type_tag.as_ref() {
                    self.emit_type_check(t, line, col);
                }
                self.emit(OpCode::SetGlobal(name_const), line, col);
            }
            return Ok(());
        }
        let name_const = self.string_const(name);
        self.emit(OpCode::SetGlobal(name_const), line, col);
        Ok(())
    }

    fn binop_opcode(op: AssignOp) -> Option<OpCode> {
        match op {
            AssignOp::Add => Some(OpCode::Add),
            AssignOp::Sub => Some(OpCode::Sub),
            AssignOp::Mul => Some(OpCode::Mul),
            AssignOp::Div => Some(OpCode::Div),
            AssignOp::Mod => Some(OpCode::Mod),
            AssignOp::Pow => Some(OpCode::Pow),
            AssignOp::Assign => None,
        }
    }

    fn emit_temp_mutability_check(&mut self, name: &str, line: u32, col: u32) {
        if let Some(lv) = self.lookup_local(name) {
            if lv.is_temp && lv.is_val {
                if let Some(TempTarget::Local { tid, .. }) = lv.temp_target {
                    self.emit(OpCode::CheckTempMutable(tid), line, col);
                }
            }
            return;
        }
        if let Some(g) = self.globals.get(name).cloned() {
            if g.is_temp && g.is_val {
                let name_const = self.string_const(&g.name);
                let tid = self.add_temp_ref(TempRef::GlobalTemp(name_const));
                self.emit(OpCode::CheckTempMutable(tid), line, col);
            }
        }
    }

    fn compile_assign(
        &mut self,
        target: &Expr,
        op: AssignOp,
        value: &Expr,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        match &target.kind {
            ExprKind::Ident(name) => {
                self.emit_temp_mutability_check(name, line, col);
                if op == AssignOp::Assign {
                    self.compile_expr(value)?;
                    self.compile_ident_set(name, line, col)
                } else {
                    self.compile_ident_get(name, target.line, target.col)?;
                    let mut fused = false;
                    if let (ExprKind::Number(n), Some(bop)) =
                        (&value.kind, Self::assign_binop(op))
                    {
                        if Self::bin_const_opcode(bop, 0).is_some() {
                            let c = self.number_const(*n);
                            let opc = Self::bin_const_opcode(bop, c).expect("supported op");
                            self.emit(opc, line, col);
                            fused = true;
                        }
                    }
                    if !fused {
                        self.compile_expr(value)?;
                        self.emit(Self::binop_opcode(op).unwrap(), line, col);
                    }
                    self.compile_ident_set(name, line, col)
                }
            }
            ExprKind::GetMember { object, name } => {
                if op == AssignOp::Assign {
                    // `local.member = value`: read the local after the value so
                    // only non-captured locals (unreachable from the RHS) fuse.
                    let slot = match &object.kind {
                        ExprKind::Ident(oname)
                            if oname != "_" && !self.cur().captured.contains(oname) =>
                        {
                            self.plain_local(oname)
                        }
                        _ => None,
                    };
                    if let Some(slot) = slot {
                        let name_const = self.string_const(name);
                        self.compile_expr(value)?;
                        self.emit(
                            OpCode::SetMemberLocal { slot, name: name_const },
                            line,
                            col,
                        );
                        return Ok(());
                    }
                }
                self.compile_expr(object)?;
                let name_const = self.string_const(name);
                if op == AssignOp::Assign {
                    self.compile_expr(value)?;
                    self.emit(OpCode::SetMember(name_const), line, col);
                } else {
                    self.emit_here(OpCode::Dup);
                    self.emit(OpCode::GetMember(name_const), line, col);
                    self.compile_expr(value)?;
                    self.emit(Self::binop_opcode(op).unwrap(), line, col);
                    self.emit(OpCode::SetMember(name_const), line, col);
                }
                Ok(())
            }
            ExprKind::GetIndex { object, key } => {
                self.compile_index_assign(object, key, op, value, line, col)
            }
            _ => Err(LullError::syntax(
                "Invalid assignment target",
                target.line,
                target.col,
            )),
        }
    }

    fn compile_update(
        &mut self,
        target: &Expr,
        inc: bool,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let delta = if inc { 1.0 } else { -1.0 };
        match &target.kind {
            ExprKind::Ident(name) => {
                self.emit_temp_mutability_check(name, line, col);
                // Plain numeric local `x++`/`x--`: one superinstruction. A
                // `Number` type check would always pass, so it is skipped too.
                if let Some(lv) = self.lookup_local(name) {
                    if !lv.is_temp
                        && !lv.is_val
                        && matches!(lv.type_tag, None | Some(TypeRef::Builtin(TypeTag::Number)))
                    {
                        let op = if inc {
                            OpCode::IncLocal(lv.slot)
                        } else {
                            OpCode::DecLocal(lv.slot)
                        };
                        self.emit(op, line, col);
                        return Ok(());
                    }
                }
                self.compile_ident_get(name, target.line, target.col)?;
                let c = self.number_const(delta);
                self.emit(OpCode::Const(c), line, col);
                self.emit(OpCode::Add, line, col);
                self.compile_ident_set(name, line, col)
            }
            ExprKind::GetMember { object, name } => {
                self.compile_expr(object)?;
                let name_const = self.string_const(name);
                self.emit_here(OpCode::Dup);
                self.emit(OpCode::GetMember(name_const), line, col);
                let c = self.number_const(delta);
                self.emit(OpCode::Const(c), line, col);
                self.emit(OpCode::Add, line, col);
                self.emit(OpCode::SetMember(name_const), line, col);
                Ok(())
            }
            ExprKind::GetIndex { object, key } => {
                let one = Expr::new(ExprKind::Number(delta), line, col);
                self.compile_index_assign(object, key, AssignOp::Add, &one, line, col)
            }
            _ => Err(LullError::syntax(
                "Invalid assignment target",
                target.line,
                target.col,
            )),
        }
    }

    fn compile_index_assign(
        &mut self,
        object: &Expr,
        key: &Expr,
        op: AssignOp,
        value: &Expr,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        if op == AssignOp::Assign {
            let fused = match (&object.kind, &key.kind) {
                (ExprKind::Ident(oname), ExprKind::Ident(kname))
                    if oname != "_"
                        && kname != "_"
                        && !self.cur().captured.contains(oname)
                        && !self.cur().captured.contains(kname) =>
                {
                    match (self.plain_local(oname), self.plain_local(kname)) {
                        (Some(a), Some(b)) => Some((a, b)),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some((obj, key_slot)) = fused {
                self.compile_expr(value)?;
                self.emit(OpCode::SetIndexLocals { obj, key: key_slot }, line, col);
                return Ok(());
            }
            self.compile_expr(object)?;
            self.compile_expr(key)?;
            self.compile_expr(value)?;
            self.emit(OpCode::SetIndex, line, col);
            return Ok(());
        }
        self.open_scope();
        self.compile_expr(object)?;
        let obj_slot = self.declare_local("%obj", false, false, None, None);
        self.compile_expr(key)?;
        let key_slot = self.declare_local("%key", false, false, None, None);
        self.emit(OpCode::GetLocal(obj_slot), line, col);
        self.emit(OpCode::GetLocal(key_slot), line, col);
        self.emit(OpCode::GetIndex, line, col);
        self.compile_expr(value)?;
        self.emit(Self::binop_opcode(op).unwrap(), line, col);
        let res_slot = self.declare_local("%res", false, false, None, None);
        self.emit(OpCode::GetLocal(obj_slot), line, col);
        self.emit(OpCode::GetLocal(key_slot), line, col);
        self.emit(OpCode::GetLocal(res_slot), line, col);
        self.emit(OpCode::SetIndex, line, col);
        self.close_scope();
        Ok(())
    }

    // ------------------------------------------------------------------
    // Expression compilation
    // ------------------------------------------------------------------

    fn compile_expr(&mut self, expr: &Expr) -> Result<(), LullError> {
        self.set_pos(expr.line, expr.col);
        match &expr.kind {
            ExprKind::Number(n) => {
                let c = self.number_const(*n);
                self.emit_here(OpCode::Const(c));
            }
            ExprKind::String(s) => {
                let c = self.string_const(s);
                self.emit_here(OpCode::Const(c));
            }
            ExprKind::InterpString(parts) => {
                let mut emitted = false;
                for part in parts {
                    match part {
                        InterpPart::Literal(s) => {
                            let c = self.string_const(s);
                            self.emit_here(OpCode::Const(c));
                        }
                        InterpPart::Expr(e) => {
                            self.compile_expr(e)?;
                            self.emit_here(OpCode::ToString);
                        }
                    }
                    if emitted {
                        self.emit_here(OpCode::Add);
                    }
                    emitted = true;
                }
                if !emitted {
                    let c = self.string_const("");
                    self.emit_here(OpCode::Const(c));
                }
            }
            ExprKind::Bool(true) => {
                self.emit_here(OpCode::True);
            }
            ExprKind::Bool(false) => {
                self.emit_here(OpCode::False);
            }
            ExprKind::Nil => {
                self.emit_here(OpCode::Nil);
            }
            ExprKind::Ident(name) => {
                if name == "_" {
                    self.emit_here(OpCode::Nil);
                } else {
                    self.compile_ident_get(name, expr.line, expr.col)?;
                }
            }
            ExprKind::Unary(op, inner) => {
                self.compile_expr(inner)?;
                match op {
                    UnOp::Neg => {
                        self.emit_here(OpCode::Neg);
                    }
                    UnOp::Not => {
                        self.emit_here(OpCode::Not);
                    }
                }
            }
            ExprKind::Binary(op, a, b) => self.compile_binary(*op, a, b)?,
            ExprKind::Ternary {
                cond,
                then_expr,
                else_expr,
            } => {
                self.compile_expr(cond)?;
                let jf = self.emit_here(OpCode::JumpIfFalse(u32::MAX));
                self.compile_expr(then_expr)?;
                let jend = self.emit_jump();
                let else_ip = self.cur().code.len();
                self.patch_jump(jf, else_ip);
                self.compile_expr(else_expr)?;
                let end = self.cur().code.len();
                self.patch_jump(jend, end);
            }
            ExprKind::Function {
                params,
                return_type,
                body,
            } => {
                let idx = self.compile_function_proto(
                    "<anon>",
                    params,
                    return_type.clone(),
                    body,
                    false,
                    None,
                    expr.line,
                    expr.col,
                )?;
                self.emit_here(OpCode::MakeClosure(idx));
            }
            ExprKind::Class(members) => {
                self.compile_class_expr(members, None, expr.line, expr.col)?
            }
            ExprKind::Table(entries) => {
                self.emit_here(OpCode::NewTable);
                for entry in entries {
                    match entry {
                        TableEntry::Positional(e) => {
                            self.compile_expr(e)?;
                            self.emit_here(OpCode::TableAppend);
                        }
                        TableEntry::Named { key, value } => {
                            self.compile_expr(value)?;
                            let kc = self.string_const(key);
                            self.emit_here(OpCode::TableSetConst(kc));
                        }
                        TableEntry::Dynamic { key, value } => {
                            self.compile_expr(key)?;
                            self.compile_expr(value)?;
                            self.emit_here(OpCode::TableSetKey);
                        }
                    }
                }
            }
            ExprKind::Call { callee, args } => {
                if args.len() > u16::MAX as usize {
                    return Err(LullError::at(
                        ErrorKind::SyntaxError,
                        "too many arguments",
                        expr.line,
                        expr.col,
                    ));
                }
                // Fused `object.name(args...)`: skips the intermediate
                // `GetMember` + `BoundMethod` allocation for the common case.
                if let ExprKind::GetMember { object, name } = &callee.kind {
                    self.compile_expr(object)?;
                    for a in args {
                        self.compile_expr(a)?;
                    }
                    let cidx = self.string_const(name);
                    self.emit_here(OpCode::CallMethod {
                        name: cidx,
                        argc: args.len() as u16,
                    });
                } else {
                    let start_ip = self.cur().code.len();
                    self.compile_expr(callee)?;
                    for a in args {
                        self.compile_expr(a)?;
                    }
                    if args.len() == 1 && self.try_fuse_global_call(start_ip) {
                        return Ok(());
                    }
                    self.emit_here(OpCode::Call(args.len() as u16));
                }
            }
            ExprKind::GetMember { object, name } => {
                if let ExprKind::Ident(oname) = &object.kind {
                    if oname != "_" {
                        if let Some(slot) = self.plain_local(oname) {
                            self.set_pos(object.line, object.col);
                            let c = self.string_const(name);
                            self.emit_here(OpCode::GetMemberLocal { slot, name: c });
                            return Ok(());
                        }
                    }
                }
                self.compile_expr(object)?;
                let c = self.string_const(name);
                self.emit_here(OpCode::GetMember(c));
            }
            ExprKind::GetIndex { object, key } => {
                if let (ExprKind::Ident(oname), ExprKind::Ident(kname)) =
                    (&object.kind, &key.kind)
                {
                    if oname != "_" && kname != "_" {
                        if let (Some(oslot), Some(kslot)) =
                            (self.plain_local(oname), self.plain_local(kname))
                        {
                            self.set_pos(key.line, key.col);
                            self.emit_here(OpCode::GetIndexLocals {
                                obj: oslot,
                                key: kslot,
                            });
                            return Ok(());
                        }
                    }
                }
                self.compile_expr(object)?;
                if let ExprKind::Ident(kname) = &key.kind {
                    if kname != "_" {
                        if let Some(slot) = self.plain_local(kname) {
                            self.set_pos(key.line, key.col);
                            self.emit_here(OpCode::GetIndexLocal(slot));
                            return Ok(());
                        }
                    }
                }
                self.compile_expr(key)?;
                self.emit_here(OpCode::GetIndex);
            }
            ExprKind::Import(path) => {
                self.compile_expr(path)?;
                self.emit_here(OpCode::Import);
            }
            ExprKind::TempOp { op, target, args } => {
                self.compile_temp_op(*op, target, args, expr.line, expr.col)?;
            }
        }
        Ok(())
    }

    fn compile_class_expr(
        &mut self,
        members: &[ClassMember],
        class_name: Option<&str>,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let resolved_name: Arc<str> = Arc::from(class_name.unwrap_or("<class>"));
        let mut fields: Vec<ClassFieldDef> = Vec::new();
        let mut methods: Vec<ClassMethodDef> = Vec::new();
        let mut field_closures: Vec<u32> = Vec::new();
        let mut method_closures: Vec<u32> = Vec::new();

        for m in members {
            match m {
                ClassMember::Field {
                    visibility,
                    mutability,
                    name,
                    ty,
                    init,
                } => {
                    let is_public = visibility.is_public();
                    // Field initializer: a hidden method with `self` in slot 0.
                    let body = vec![Stmt::new(
                        StmtKind::Return(Some(init.clone())),
                        init.line,
                        init.col,
                    )];
                    let idx = self.compile_function_proto(
                        &format!("<field:{}>", name),
                        &[],
                        ty.clone(),
                        &body,
                        true,
                        Some(resolved_name.clone()),
                        init.line,
                        init.col,
                    )?;
                    field_closures.push(idx);
                    fields.push(ClassFieldDef {
                        name: Arc::from(name.as_str()),
                        is_public,
                        is_val: *mutability == Mutability::Val,
                        type_tag: ty.clone(),
                    });
                }
                ClassMember::Method {
                    visibility,
                    name,
                    params,
                    return_type,
                    body,
                } => {
                    let idx = self.compile_function_proto(
                        name,
                        params,
                        return_type.clone(),
                        body,
                        true,
                        Some(resolved_name.clone()),
                        line,
                        col,
                    )?;
                    method_closures.push(idx);
                    methods.push(ClassMethodDef {
                        name: Arc::from(name.as_str()),
                        is_public: visibility.is_public(),
                    });
                }
            }
        }

        // Push the closures onto the stack: fields first, then methods.
        for cidx in &field_closures {
            self.set_pos(line, col);
            self.emit_here(OpCode::MakeClosure(*cidx));
        }
        for cidx in &method_closures {
            self.set_pos(line, col);
            self.emit_here(OpCode::MakeClosure(*cidx));
        }
        let class_def = ClassDef {
            name: resolved_name,
            fields,
            methods,
        };
        let cidx = self.add_const(Constant::Class(Arc::new(class_def)));
        self.emit(OpCode::MakeClass(cidx), line, col);
        Ok(())
    }

    /// Decomposes `a <op> number` chains rooted at a plain local into up to
    /// three `(op, number)` steps, returning the local's slot.
    fn collect_const_chain(
        &self,
        op: BinOp,
        a: &Expr,
        b: &Expr,
        out: &mut Vec<(BinOp, f64)>,
    ) -> Option<u16> {
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod => {}
            _ => return None,
        }
        let ExprKind::Number(n) = &b.kind else {
            return None;
        };
        if out.len() >= 3 {
            return None;
        }
        let slot = self.collect_const_chain_expr(a, out)?;
        // The recursive call may have filled all three slots; re-check before
        // pushing the outer step so the chain never exceeds the metadata size.
        if out.len() >= 3 {
            return None;
        }
        out.push((op, *n));
        Some(slot)
    }

    fn collect_const_chain_expr(&self, e: &Expr, out: &mut Vec<(BinOp, f64)>) -> Option<u16> {
        match &e.kind {
            ExprKind::Ident(name) if name != "_" => self.plain_local(name),
            ExprKind::Binary(op, a, b) => self.collect_const_chain(*op, a, b, out),
            _ => None,
        }
    }

    fn compile_binary(&mut self, op: BinOp, a: &Expr, b: &Expr) -> Result<(), LullError> {
        match op {
            BinOp::And => {
                self.compile_expr(a)?;
                let j = self.emit_here(OpCode::JumpIfFalseKeep(u32::MAX));
                // Truthy fallthrough: drop `a` before evaluating `b` so the
                // expression leaves exactly one value (the short-circuit path
                // keeps `a` and jumps past this pop).
                self.emit_here(OpCode::Pop);
                self.compile_expr(b)?;
                let end = self.cur().code.len();
                self.patch_jump(j, end);
                Ok(())
            }
            BinOp::Or => {
                self.compile_expr(a)?;
                let j = self.emit_here(OpCode::JumpIfTrueKeep(u32::MAX));
                // Falsy fallthrough: drop `a` before evaluating `b`.
                self.emit_here(OpCode::Pop);
                self.compile_expr(b)?;
                let end = self.cur().code.len();
                self.patch_jump(j, end);
                Ok(())
            }
            _ => {
                // `local <op> const <op> const ...` → one fused opcode.
                let mut steps: Vec<(BinOp, f64)> = Vec::new();
                if let Some(slot) = self.collect_const_chain(op, a, b, &mut steps) {
                    let mut arr = [ConstChainStep {
                        op: BinOp::Add,
                        value: 0.0,
                    }; 3];
                    for (i, s) in steps.iter().enumerate() {
                        arr[i] = ConstChainStep {
                            op: s.0,
                            value: s.1,
                        };
                    }
                    let idx = self.cur().const_chains.len() as u32;
                    self.cur_mut().const_chains.push(ConstChainInfo {
                        slot,
                        count: steps.len() as u8,
                        steps: arr,
                    });
                    self.set_pos(b.line, b.col);
                    self.emit_here(OpCode::LocalConstChain(idx));
                    return Ok(());
                }
                // `expr <op> <number literal>` → fused op with the constant in
                // the instruction (no `CONST` dispatch).
                if let ExprKind::Number(n) = &b.kind {
                    if Self::bin_const_opcode(op, 0).is_some() {
                        self.compile_expr(a)?;
                        self.set_pos(b.line, b.col);
                        let c = self.number_const(*n);
                        let opc = Self::bin_const_opcode(op, c).expect("supported op");
                        self.emit_here(opc);
                        return Ok(());
                    }
                }
                // `local <op> local` → one instruction reading both slots.
                if let (ExprKind::Ident(an), ExprKind::Ident(bn)) = (&a.kind, &b.kind) {
                    if an != "_" && bn != "_" {
                        if let (Some(sa), Some(sb)) =
                            (self.plain_local(an), self.plain_local(bn))
                        {
                            if let Some(opc) = Self::bin_local_opcode(op, sa, sb) {
                                self.set_pos(b.line, b.col);
                                self.emit_here(opc);
                                return Ok(());
                            }
                        }
                    }
                }
                self.compile_expr(a)?;
                self.compile_expr(b)?;
                let oc = match op {
                    BinOp::Eq => OpCode::Eq,
                    BinOp::Ne => OpCode::Ne,
                    BinOp::Lt => OpCode::Lt,
                    BinOp::Le => OpCode::Le,
                    BinOp::Gt => OpCode::Gt,
                    BinOp::Ge => OpCode::Ge,
                    BinOp::Add => OpCode::Add,
                    BinOp::Sub => OpCode::Sub,
                    BinOp::Mul => OpCode::Mul,
                    BinOp::Div => OpCode::Div,
                    BinOp::Mod => OpCode::Mod,
                    BinOp::Pow => OpCode::Pow,
                    BinOp::And | BinOp::Or => unreachable!(),
                };
                self.emit_here(oc);
                Ok(())
            }
        }
    }

    fn compile_temp_op(
        &mut self,
        op: TempOpKind,
        target: &Expr,
        args: &[Expr],
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let helper = match op {
            TempOpKind::Left => "left",
            TempOpKind::Set => "set",
            TempOpKind::Reset => "reset",
            TempOpKind::Add => "add",
            TempOpKind::Lock => "lock",
        };
        let name = match &target.kind {
            ExprKind::Ident(name) => name.as_str(),
            _ => {
                return Err(LullError::at(
                    ErrorKind::TempError,
                    format!("temp.{} target must be a variable name", helper),
                    target.line,
                    target.col,
                ));
            }
        };
        let tid = match self.lookup_local(name) {
            Some(lv) => match lv.temp_target {
                Some(TempTarget::Local { tid, .. }) => tid,
                _ => {
                    return Err(LullError::at(
                        ErrorKind::TempError,
                        format!("temp.{} target '{}' is not a temp variable", helper, name),
                        target.line,
                        target.col,
                    ));
                }
            },
            None => {
                // A temp cannot be captured as an upvalue; check the global temp.
                match self.globals.get(name).cloned() {
                    Some(g) if g.is_temp => {
                        let name_const = self.string_const(&g.name);
                        self.add_temp_ref(TempRef::GlobalTemp(name_const))
                    }
                    Some(_) => {
                        return Err(LullError::at(
                            ErrorKind::TempError,
                            format!("temp.{} target '{}' is not a temp variable", helper, name),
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
        };

        match op {
            TempOpKind::Left => {
                self.emit(OpCode::TempLeft(tid), line, col);
            }
            TempOpKind::Lock => {
                self.emit(OpCode::TempLock(tid), line, col);
            }
            TempOpKind::Set | TempOpKind::Reset | TempOpKind::Add => {
                for a in args {
                    self.compile_quota_expr(a, line, col)?;
                }
                if matches!(op, TempOpKind::Set | TempOpKind::Reset) {
                    self.emit(OpCode::TempSet(tid), line, col);
                } else {
                    self.emit(OpCode::TempAdd(tid), line, col);
                }
            }
        }
        Ok(())
    }

    fn compile_quota_expr(&mut self, e: &Expr, line: u32, col: u32) -> Result<(), LullError> {
        match &e.kind {
            ExprKind::Ident(s) if s == "_" => {
                self.emit(OpCode::Nil, line, col);
                Ok(())
            }
            ExprKind::Number(n) => {
                let c = self.number_const(*n);
                self.emit(OpCode::Const(c), line, col);
                Ok(())
            }
            ExprKind::Unary(UnOp::Neg, inner) => match &inner.kind {
                ExprKind::Number(n) => {
                    let c = self.number_const(-*n);
                    self.emit(OpCode::Const(c), line, col);
                    Ok(())
                }
                _ => Err(LullError::at(
                    ErrorKind::TempError,
                    "temp quota must be '_' or an integer literal",
                    e.line,
                    e.col,
                )),
            },
            _ => Err(LullError::at(
                ErrorKind::TempError,
                "temp quota must be '_' or an integer literal",
                e.line,
                e.col,
            )),
        }
    }

    // ------------------------------------------------------------------
    // Control flow: if / while / loop / repeat / for / switch / try
    // ------------------------------------------------------------------

    fn compile_if(
        &mut self,
        cond: &Expr,
        then_block: &Block,
        elifs: &[(Expr, Block)],
        else_block: Option<&Block>,
    ) -> Result<(), LullError> {
        let mut end_jumps = Vec::new();
        let jf = self.emit_cond_jump(cond)?;
        self.compile_block_scoped(then_block)?;
        // `if cond { return local }`: fold the return into the comparison.
        // The original return instruction stays behind as unreachable code so
        // existing jump targets need no adjustment.
        let fuse_ret = if let OpCode::CmpJump(idx) = self.cur().code[jf] {
            match self.cur().code.get(jf + 1) {
                Some(&OpCode::LocalReturnTyped { slot, tag }) => Some((idx, slot, tag)),
                _ => None,
            }
        } else {
            None
        };
        if let Some((idx, slot, tag)) = fuse_ret {
            let f = self.cur_mut();
            f.code[jf] = OpCode::CmpJumpRet(idx);
            f.cmp_jumps[idx as usize].ret = Some((slot, tag));
        }
        end_jumps.push(self.emit_jump());
        let mut next = self.cur().code.len();
        self.patch_jump(jf, next);
        for (c, b) in elifs {
            let jf2 = self.emit_cond_jump(c)?;
            self.compile_block_scoped(b)?;
            end_jumps.push(self.emit_jump());
            next = self.cur().code.len();
            self.patch_jump(jf2, next);
        }
        if let Some(eb) = else_block {
            self.compile_block_scoped(eb)?;
        }
        let end = self.cur().code.len();
        for j in end_jumps {
            self.patch_jump(j, end);
        }
        Ok(())
    }

    fn emit_unwind(&mut self, target_depth: u16, target_try_depth: usize) {
        let (next_slot, try_len) = {
            let f = self.cur();
            (f.next_slot, f.try_stack.len())
        };
        let pops = next_slot.saturating_sub(target_depth);
        for _ in 0..pops {
            self.emit_here(OpCode::Pop);
        }
        let tries = try_len.saturating_sub(target_try_depth);
        for _ in 0..tries {
            self.emit_here(OpCode::PopTry);
        }
    }

    fn compile_while(&mut self, cond: &Expr, body: &Block) -> Result<(), LullError> {
        let cond_ip = self.cur().code.len();
        let jf = self.emit_cond_jump(cond)?;
        let depth = self.cur().next_slot;
        let try_depth = self.cur().try_stack.len();
        self.cur_mut().ctrls.push(Ctrl {
            is_loop: true,
            is_repeat: false,
            break_jumps: Vec::new(),
            continue_jumps: Vec::new(),
            break_depth: depth,
            continue_depth: depth,
            try_depth,
            repeat_scope_idx: 0,
            repeat_body_base: depth,
            repeat_sites: Vec::new(),
        });
        self.compile_block_scoped(body)?;
        self.emit_here(OpCode::Jump(cond_ip as u32));
        let end = self.cur().code.len();
        let ctrl = self.cur_mut().ctrls.pop().unwrap();
        self.patch_jump(jf, end);
        for j in ctrl.break_jumps {
            self.patch_jump(j, end);
        }
        for j in ctrl.continue_jumps {
            self.patch_jump(j, cond_ip);
        }
        Ok(())
    }

    fn compile_loop(&mut self, delay: Option<&Expr>, body: &Block) -> Result<(), LullError> {
        let outer_depth = self.cur().next_slot;
        self.open_scope();
        let mut delay_slot = None;
        if let Some(d) = delay {
            self.compile_expr(d)?;
            let slot = self.declare_local("%delay", false, false, None, None);
            delay_slot = Some(slot);
        }
        let loop_start = self.cur().code.len();
        if let Some(slot) = delay_slot {
            self.emit_here(OpCode::LoopDelay(slot));
        }
        let body_depth = self.cur().next_slot;
        let try_depth = self.cur().try_stack.len();
        self.cur_mut().ctrls.push(Ctrl {
            is_loop: true,
            is_repeat: false,
            break_jumps: Vec::new(),
            continue_jumps: Vec::new(),
            break_depth: outer_depth,
            continue_depth: body_depth,
            try_depth,
            repeat_scope_idx: 0,
            repeat_body_base: outer_depth,
            repeat_sites: Vec::new(),
        });
        self.compile_block_scoped(body)?;
        self.emit_here(OpCode::Jump(loop_start as u32));
        let end = self.cur().code.len();
        let ctrl = self.cur_mut().ctrls.pop().unwrap();
        for j in ctrl.break_jumps {
            self.patch_jump(j, end);
        }
        for j in ctrl.continue_jumps {
            self.patch_jump(j, loop_start);
        }
        self.drop_scope_no_emit();
        debug_assert_eq!(self.cur().next_slot, outer_depth);
        Ok(())
    }

    fn compile_repeat(&mut self, body: &Block, until: &Expr) -> Result<(), LullError> {
        let outer_depth = self.cur().next_slot;
        self.open_scope();
        let repeat_scope_idx = self.cur().scopes.len() - 1;
        let try_depth = self.cur().try_stack.len();
        self.cur_mut().ctrls.push(Ctrl {
            is_loop: true,
            is_repeat: true,
            break_jumps: Vec::new(),
            continue_jumps: Vec::new(),
            break_depth: outer_depth,
            continue_depth: outer_depth,
            try_depth,
            repeat_scope_idx,
            repeat_body_base: outer_depth,
            repeat_sites: Vec::new(),
        });
        let loop_start = self.cur().code.len();
        self.compile_items(body)?;
        let body_locals = self.cur().scopes[repeat_scope_idx].locals.len() as u16;
        let cond_ip = self.cur().code.len();
        let jf = self.emit_cond_jump(until)?;
        for _ in 0..body_locals {
            self.emit_here(OpCode::Pop);
        }
        let jend = self.emit_jump();
        let false_ip = self.cur().code.len();
        self.patch_jump(jf, false_ip);
        for _ in 0..body_locals {
            self.emit_here(OpCode::Pop);
        }
        self.emit_here(OpCode::Jump(loop_start as u32));
        let mut ctrl = self.cur_mut().ctrls.pop().unwrap();
        for (j, m) in ctrl.repeat_sites.drain(..) {
            if m == body_locals {
                self.patch_jump(j, cond_ip);
            } else {
                let stub_ip = self.cur().code.len();
                for _ in m..body_locals {
                    self.emit_here(OpCode::Nil);
                }
                self.emit_here(OpCode::Jump(cond_ip as u32));
                self.patch_jump(j, stub_ip);
            }
        }
        let end = self.cur().code.len();
        self.patch_jump(jend, end);
        for j in ctrl.break_jumps {
            self.patch_jump(j, end);
        }
        self.drop_scope_no_emit();
        debug_assert_eq!(self.cur().next_slot, outer_depth);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_for_c(
        &mut self,
        var: &str,
        ty: Option<TypeRef>,
        init: &Expr,
        cond: &Expr,
        step: &Stmt,
        body: &Block,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let outer_depth = self.cur().next_slot;
        self.open_scope();
        self.compile_expr(init)?;
        if let Some(t) = ty.as_ref() {
            self.emit_type_check(t, line, col);
        }
        if self.cur().captured.contains(var) {
            self.emit(OpCode::MakeCell, line, col);
        }
        self.declare_local(var, false, false, None, ty);
        let cond_ip = self.cur().code.len();
        let jf = self.emit_cond_jump(cond)?;
        let body_depth = self.cur().next_slot;
        let try_depth = self.cur().try_stack.len();
        self.cur_mut().ctrls.push(Ctrl {
            is_loop: true,
            is_repeat: false,
            break_jumps: Vec::new(),
            continue_jumps: Vec::new(),
            break_depth: outer_depth,
            continue_depth: body_depth,
            try_depth,
            repeat_scope_idx: 0,
            repeat_body_base: outer_depth,
            repeat_sites: Vec::new(),
        });
        self.compile_block_scoped(body)?;
        let step_ip = self.cur().code.len();
        self.compile_stmt(step)?;
        let step_end = self.cur().code.len();
        // `i++` / `i--` step: fold the increment and the back-edge jump into one
        // instruction (it still runs the loop back-edge cancellation check).
        let fused_step = if step_end == step_ip + 1 && !self.has_jump_to(step_end) {
            match self.cur().code[step_ip] {
                OpCode::IncLocal(slot) => Some(OpCode::IncLocalJump {
                    slot,
                    target: cond_ip as u32,
                }),
                OpCode::DecLocal(slot) => Some(OpCode::DecLocalJump {
                    slot,
                    target: cond_ip as u32,
                }),
                _ => None,
            }
        } else {
            None
        };
        if let Some(opc) = fused_step {
            self.cur_mut().code[step_ip] = opc;
        } else {
            self.emit_here(OpCode::Jump(cond_ip as u32));
        }
        let pop_ip = self.cur().code.len();
        self.close_scope();
        let end = self.cur().code.len();
        let ctrl = self.cur_mut().ctrls.pop().unwrap();
        self.patch_jump(jf, pop_ip);
        for j in ctrl.break_jumps {
            self.patch_jump(j, end);
        }
        for j in ctrl.continue_jumps {
            self.patch_jump(j, step_ip);
        }
        Ok(())
    }

    fn compile_for_in(
        &mut self,
        key: &str,
        value: &str,
        iterable: &Expr,
        body: &Block,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let outer_depth = self.cur().next_slot;
        self.open_scope();
        let arg = match &iterable.kind {
            ExprKind::Call { args, .. } if args.len() == 1 => &args[0],
            _ => {
                return Err(LullError::syntax(
                    "for-in only supports the 'pairs(table)' form",
                    iterable.line,
                    iterable.col,
                ));
            }
        };
        self.compile_expr(arg)?;
        self.emit(OpCode::IterNew, line, col);
        self.declare_local("%iter", false, false, None, None);
        let key_slot = self.declare_local(key, false, false, None, None);
        let value_slot = self.declare_local(value, false, false, None, None);
        let iter_next_ip = self.cur().code.len();
        let iter_next = self.emit_here(OpCode::IterNext(u32::MAX));
        // IterNext pushes key/value onto the stack on the success branch; wrap a fresh
        // cell each iteration so closures capture that iteration's value.
        if self.cur().captured.contains(key) {
            self.emit_cell_wrap_slot(key_slot, line, col);
        }
        if self.cur().captured.contains(value) {
            self.emit_cell_wrap_slot(value_slot, line, col);
        }
        let body_depth = self.cur().next_slot;
        let try_depth = self.cur().try_stack.len();
        self.cur_mut().ctrls.push(Ctrl {
            is_loop: true,
            is_repeat: false,
            break_jumps: Vec::new(),
            continue_jumps: Vec::new(),
            break_depth: outer_depth,
            continue_depth: body_depth,
            try_depth,
            repeat_scope_idx: 0,
            repeat_body_base: outer_depth,
            repeat_sites: Vec::new(),
        });
        self.compile_block_scoped(body)?;
        let cont_target = self.cur().code.len();
        self.emit_here(OpCode::Pop);
        self.emit_here(OpCode::Pop);
        self.emit_here(OpCode::Jump(iter_next_ip as u32));
        let exit_ip = self.cur().code.len();
        self.patch_jump(iter_next, exit_ip);
        self.emit_here(OpCode::Pop);
        let end = self.cur().code.len();
        let ctrl = self.cur_mut().ctrls.pop().unwrap();
        for j in ctrl.break_jumps {
            self.patch_jump(j, end);
        }
        for j in ctrl.continue_jumps {
            self.patch_jump(j, cont_target);
        }
        self.drop_scope_no_emit();
        debug_assert_eq!(self.cur().next_slot, outer_depth);
        Ok(())
    }

    fn compile_break(
        &mut self,
        target: Option<BreakTarget>,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let pos = match target {
            None => self.cur().ctrls.len().checked_sub(1),
            Some(BreakTarget::Loop) => self.cur().ctrls.iter().rposition(|c| c.is_loop),
            Some(BreakTarget::Switch) => self.cur().ctrls.iter().rposition(|c| !c.is_loop),
        };
        let Some(pos) = pos else {
            let msg = match target {
                Some(BreakTarget::Loop) => "'break loop' can only be used inside a loop",
                Some(BreakTarget::Switch) => "'break switch' can only be used inside a switch",
                None => "'break' can only be used inside a loop or switch",
            };
            return Err(LullError::syntax(msg, line, col));
        };
        let (target_depth, try_depth) = {
            let c = &self.cur().ctrls[pos];
            (c.break_depth, c.try_depth)
        };
        self.emit_unwind(target_depth, try_depth);
        let j = self.emit_jump();
        self.cur_mut().ctrls[pos].break_jumps.push(j);
        Ok(())
    }

    fn compile_continue(&mut self, line: u32, col: u32) -> Result<(), LullError> {
        let Some(pos) = self.cur().ctrls.iter().rposition(|c| c.is_loop) else {
            return Err(LullError::syntax(
                "'continue' can only be used inside a loop",
                line,
                col,
            ));
        };
        let (is_repeat, target_depth, try_depth, repeat_scope_idx, repeat_body_base) = {
            let f = self.cur();
            let c = &f.ctrls[pos];
            (
                c.is_repeat,
                c.continue_depth,
                c.try_depth,
                c.repeat_scope_idx,
                c.repeat_body_base,
            )
        };
        if is_repeat {
            let m = if repeat_scope_idx < self.cur().scopes.len() {
                self.cur().scopes[repeat_scope_idx].locals.len() as u16
            } else {
                0
            };
            self.emit_unwind(repeat_body_base + m, try_depth);
            let j = self.emit_jump();
            self.cur_mut().ctrls[pos].repeat_sites.push((j, m));
        } else {
            self.emit_unwind(target_depth, try_depth);
            let j = self.emit_jump();
            self.cur_mut().ctrls[pos].continue_jumps.push(j);
        }
        Ok(())
    }

    fn compile_switch(
        &mut self,
        subject: Option<&Expr>,
        cases: &[SwitchCase],
        default: Option<&Block>,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let outer_depth = self.cur().next_slot;
        let try_depth = self.cur().try_stack.len();
        self.open_scope();
        let subject_slot = if let Some(s) = subject {
            self.compile_expr(s)?;
            Some(self.declare_local("%subject", false, false, None, None))
        } else {
            None
        };
        self.emit(OpCode::False, line, col);
        let matched_slot = self.declare_local("%matched", false, false, None, None);

        self.cur_mut().ctrls.push(Ctrl {
            is_loop: false,
            is_repeat: false,
            break_jumps: Vec::new(),
            continue_jumps: Vec::new(),
            break_depth: outer_depth,
            continue_depth: outer_depth,
            try_depth,
            repeat_scope_idx: 0,
            repeat_body_base: outer_depth,
            repeat_sites: Vec::new(),
        });

        for case in cases {
            self.set_pos(case.line, case.col);
            let mut true_jumps = Vec::new();
            let mut skip_jumps = Vec::new();
            let test_count = case.tests.len();
            for (i, test) in case.tests.iter().enumerate() {
                self.compile_case_test(subject_slot, test, case.line, case.col)?;
                if i + 1 < test_count {
                    let jt = self.emit_here(OpCode::JumpIfTrueKeep(u32::MAX));
                    true_jumps.push(jt);
                    self.emit_here(OpCode::Pop);
                } else {
                    let jf = self.emit_here(OpCode::JumpIfFalse(u32::MAX));
                    skip_jumps.push(jf);
                }
            }
            if !true_jumps.is_empty() {
                let j_last = self.emit_jump();
                let retain_ip = self.cur().code.len();
                self.emit_here(OpCode::Pop);
                for j in true_jumps {
                    self.patch_jump(j, retain_ip);
                }
                let body_entry = self.cur().code.len();
                self.patch_jump(j_last, body_entry);
            }
            self.emit(OpCode::True, case.line, case.col);
            self.emit(OpCode::SetLocal(matched_slot), case.line, case.col);
            self.compile_block_scoped(&case.body)?;
            let next_ip = self.cur().code.len();
            for j in skip_jumps {
                self.patch_jump(j, next_ip);
            }
        }

        if let Some(db) = default {
            self.emit(OpCode::GetLocal(matched_slot), line, col);
            self.emit(OpCode::Not, line, col);
            let jf_default = self.emit_here(OpCode::JumpIfFalse(u32::MAX));
            self.compile_block_scoped(db)?;
            let skip_ip = self.cur().code.len();
            self.patch_jump(jf_default, skip_ip);
        }

        self.close_scope();
        let end = self.cur().code.len();
        let ctrl = self.cur_mut().ctrls.pop().unwrap();
        for j in ctrl.break_jumps {
            self.patch_jump(j, end);
        }
        debug_assert_eq!(self.cur().next_slot, outer_depth);
        Ok(())
    }

    fn compile_case_test(
        &mut self,
        subject_slot: Option<u16>,
        test: &CaseTest,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        match test {
            CaseTest::Expr(e) => {
                self.compile_expr(e)?;
            }
            CaseTest::Eq(e) => {
                let Some(s) = subject_slot else {
                    return Err(LullError::syntax(
                        "'case' in a condition-mode switch must be a full expression",
                        line,
                        col,
                    ));
                };
                self.emit(OpCode::GetLocal(s), line, col);
                self.compile_expr(e)?;
                self.emit(OpCode::Eq, line, col);
            }
            CaseTest::Rel(op, e) => {
                let Some(s) = subject_slot else {
                    return Err(LullError::syntax(
                        "'case' in a condition-mode switch must be a full expression",
                        line,
                        col,
                    ));
                };
                self.emit(OpCode::GetLocal(s), line, col);
                self.compile_expr(e)?;
                let oc = match op {
                    RelOp::Lt => OpCode::Lt,
                    RelOp::Le => OpCode::Le,
                    RelOp::Gt => OpCode::Gt,
                    RelOp::Ge => OpCode::Ge,
                };
                self.emit(oc, line, col);
            }
        }
        Ok(())
    }

    fn compile_try(
        &mut self,
        body: &Block,
        catch_name: &str,
        catch_kind: Option<&str>,
        catch_body: &Block,
        line: u32,
        col: u32,
    ) -> Result<(), LullError> {
        let push_ip = self.emit(OpCode::PushTry(u32::MAX), line, col);
        let try_depth = self.cur().try_stack.len();
        self.cur_mut().try_stack.push(try_depth);
        self.compile_block_scoped(body)?;
        self.cur_mut().try_stack.pop();
        self.emit(OpCode::PopTry, line, col);
        let jend = self.emit_jump();
        let catch_ip = self.cur().code.len();
        self.patch_jump(push_ip, catch_ip);
        self.open_scope();
        let catch_slot = self.declare_local(catch_name, false, false, None, None);
        if self.cur().captured.contains(catch_name) {
            self.emit_cell_wrap_slot(catch_slot, line, col);
        }
        if let Some(kind) = catch_kind {
            // `catch err: Kind { ... }`: run the body only when `err.kind` matches,
            // otherwise rethrow the original error so an outer clause can handle it.
            let key_const = self.string_const("kind");
            let kind_const = self.string_const(kind);
            self.emit(OpCode::GetLocal(catch_slot), line, col);
            self.emit(OpCode::GetMember(key_const), line, col);
            self.emit(OpCode::Const(kind_const), line, col);
            self.emit(OpCode::Eq, line, col);
            let j_match = self.emit_here(OpCode::JumpIfFalse(u32::MAX));
            self.compile_items(catch_body)?;
            let j_done = self.emit_jump();
            let rethrow_ip = self.cur().code.len();
            self.patch_jump(j_match, rethrow_ip);
            self.emit(OpCode::GetLocal(catch_slot), line, col);
            self.emit(OpCode::Throw, line, col);
            let done_ip = self.cur().code.len();
            self.patch_jump(j_done, done_ip);
        } else {
            self.compile_items(catch_body)?;
        }
        self.close_scope();
        let end = self.cur().code.len();
        self.patch_jump(jend, end);
        Ok(())
    }
}
