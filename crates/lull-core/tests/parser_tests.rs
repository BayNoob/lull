//! Phase 1 parser / AST tests (positive + negative edge cases).

use lull_core::ast::*;
use lull_core::error::{ErrorKind, LullError};
use lull_core::parse_program;

// ----------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------

fn parse_ok(src: &str) -> Program {
    match parse_program(src, "test.lull") {
        Ok(p) => p,
        Err(e) => panic!("unexpected error: {}\nsource:\n{}", e, src),
    }
}

fn parse_err(src: &str) -> LullError {
    match parse_program(src, "test.lull") {
        Ok(p) => panic!("expected an error but parse succeeded:\n{}\n{:?}", src, p),
        Err(e) => e,
    }
}

fn assert_syntax_err(src: &str) -> LullError {
    let e = parse_err(src);
    assert_eq!(
        e.kind,
        ErrorKind::SyntaxError,
        "expected SyntaxError, found: {} (source: {:?})",
        e,
        src
    );
    e
}

fn assert_temp_err(src: &str) -> LullError {
    let e = parse_err(src);
    assert_eq!(
        e.kind,
        ErrorKind::TempError,
        "expected TempError, found: {} (source: {:?})",
        e,
        src
    );
    e
}

fn first_stmt(src: &str) -> Stmt {
    parse_ok(src)
        .items
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("no statement: {:?}", src))
}

/// Expression node from a single `Expr` statement.
fn expr(src: &str) -> Expr {
    let prog = parse_ok(src);
    assert_eq!(prog.items.len(), 1, "expected a single expression: {:?}", src);
    match prog.items.into_iter().next().unwrap().kind {
        StmtKind::Expr(e) => e,
        other => panic!("expected an expression statement, found: {:?}", other),
    }
}

fn ident_expr(e: &Expr) -> &str {
    match &e.kind {
        ExprKind::Ident(s) => s,
        other => panic!("expected Ident, found: {:?}", other),
    }
}

/// Position-independent expression shape (s-expression).
fn shape(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Number(n) => format!("{}", n),
        ExprKind::String(s) => format!("{:?}", s),
        ExprKind::InterpString(parts) => {
            let rendered: Vec<String> = parts
                .iter()
                .map(|part| match part {
                    InterpPart::Literal(s) => format!("{:?}", s),
                    InterpPart::Expr(e) => format!("{{{}}}", shape(e)),
                })
                .collect();
            format!("(interp {})", rendered.join(" "))
        }
        ExprKind::Bool(b) => b.to_string(),
        ExprKind::Nil => "nil".into(),
        ExprKind::Ident(s) => s.clone(),
        ExprKind::Unary(op, inner) => {
            let name = match op {
                UnOp::Neg => "neg",
                UnOp::Not => "not",
            };
            format!("({} {})", name, shape(inner))
        }
        ExprKind::Binary(op, a, b) => {
            let name = match op {
                BinOp::Or => "or",
                BinOp::And => "and",
                BinOp::Eq => "==",
                BinOp::Ne => "!=",
                BinOp::Lt => "<",
                BinOp::Le => "<=",
                BinOp::Gt => ">",
                BinOp::Ge => ">=",
                BinOp::Add => "+",
                BinOp::Sub => "-",
                BinOp::Mul => "*",
                BinOp::Div => "/",
                BinOp::Mod => "%",
                BinOp::Pow => "^",
            };
            format!("({} {} {})", name, shape(a), shape(b))
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => format!(
            "(?: {} {} {})",
            shape(cond),
            shape(then_expr),
            shape(else_expr)
        ),
        ExprKind::Function { params, .. } => {
            format!("(fn/{})", params.len())
        }
        ExprKind::Class(_) => "(class)".into(),
        ExprKind::Table(entries) => {
            let parts: Vec<String> = entries
                .iter()
                .map(|en| match en {
                    TableEntry::Positional(e) => shape(e),
                    TableEntry::Named { key, value } => {
                        format!("(named {:?} {})", key, shape(value))
                    }
                    TableEntry::Dynamic { key, value } => {
                        format!("(dyn {} {})", shape(key), shape(value))
                    }
                })
                .collect();
            format!("[{}]", parts.join(" "))
        }
        ExprKind::Call { callee, args } => {
            let mut s = format!("(call {}", shape(callee));
            for a in args {
                s.push(' ');
                s.push_str(&shape(a));
            }
            s.push(')');
            s
        }
        ExprKind::GetMember { object, name } => format!("(get {} {})", shape(object), name),
        ExprKind::GetIndex { object, key } => {
            format!("(geti {} {})", shape(object), shape(key))
        }
        ExprKind::Import(path) => format!("(import {})", shape(path)),
        ExprKind::TempOp { op, target, args } => {
            let name = match op {
                TempOpKind::Left => "left",
                TempOpKind::Set => "set",
                TempOpKind::Reset => "reset",
                TempOpKind::Add => "add",
                TempOpKind::Lock => "lock",
            };
            let mut s = format!("(temp.{} {}", name, shape(target));
            for a in args {
                s.push(' ');
                s.push_str(&shape(a));
            }
            s.push(')');
            s
        }
    }
}

fn eshape(src: &str) -> String {
    shape(&expr(src))
}

/// Zeroes out positions shifted by optional words like `then` / `do`;
/// used for structural AST equality comparisons.
fn strip_expr(e: &Expr) -> Expr {
    let kind = match &e.kind {
        ExprKind::Number(n) => ExprKind::Number(*n),
        ExprKind::String(s) => ExprKind::String(s.clone()),
        ExprKind::InterpString(parts) => ExprKind::InterpString(
            parts
                .iter()
                .map(|part| match part {
                    InterpPart::Literal(s) => InterpPart::Literal(s.clone()),
                    InterpPart::Expr(e) => InterpPart::Expr(strip_expr(e)),
                })
                .collect(),
        ),
        ExprKind::Bool(b) => ExprKind::Bool(*b),
        ExprKind::Nil => ExprKind::Nil,
        ExprKind::Ident(s) => ExprKind::Ident(s.clone()),
        ExprKind::Unary(op, a) => ExprKind::Unary(*op, Box::new(strip_expr(a))),
        ExprKind::Binary(op, a, b) => {
            ExprKind::Binary(*op, Box::new(strip_expr(a)), Box::new(strip_expr(b)))
        }
        ExprKind::Ternary {
            cond,
            then_expr,
            else_expr,
        } => ExprKind::Ternary {
            cond: Box::new(strip_expr(cond)),
            then_expr: Box::new(strip_expr(then_expr)),
            else_expr: Box::new(strip_expr(else_expr)),
        },
        ExprKind::Function {
            params,
            return_type,
            body,
        } => ExprKind::Function {
            params: strip_params(params),
            return_type: return_type.clone(),
            body: strip_block(body),
        },
        ExprKind::Class(members) => ExprKind::Class(
            members
                .iter()
                .map(|m| match m {
                    ClassMember::Field {
                        visibility,
                        mutability,
                        name,
                        ty,
                        init,
                    } => ClassMember::Field {
                        visibility: *visibility,
                        mutability: *mutability,
                        name: name.clone(),
                        ty: ty.clone(),
                        init: strip_expr(init),
                    },
                    ClassMember::Method {
                        visibility,
                        name,
                        params,
                        return_type,
                        body,
                    } => ClassMember::Method {
                        visibility: *visibility,
                        name: name.clone(),
                        params: strip_params(params),
                        return_type: return_type.clone(),
                        body: strip_block(body),
                    },
                })
                .collect(),
        ),
        ExprKind::Table(entries) => ExprKind::Table(
            entries
                .iter()
                .map(|en| match en {
                    TableEntry::Positional(e) => TableEntry::Positional(strip_expr(e)),
                    TableEntry::Named { key, value } => TableEntry::Named {
                        key: key.clone(),
                        value: strip_expr(value),
                    },
                    TableEntry::Dynamic { key, value } => TableEntry::Dynamic {
                        key: strip_expr(key),
                        value: strip_expr(value),
                    },
                })
                .collect(),
        ),
        ExprKind::Call { callee, args } => ExprKind::Call {
            callee: Box::new(strip_expr(callee)),
            args: args.iter().map(strip_expr).collect(),
        },
        ExprKind::GetMember { object, name } => ExprKind::GetMember {
            object: Box::new(strip_expr(object)),
            name: name.clone(),
        },
        ExprKind::GetIndex { object, key } => ExprKind::GetIndex {
            object: Box::new(strip_expr(object)),
            key: Box::new(strip_expr(key)),
        },
        ExprKind::Import(p) => ExprKind::Import(Box::new(strip_expr(p))),
        ExprKind::TempOp { op, target, args } => ExprKind::TempOp {
            op: *op,
            target: Box::new(strip_expr(target)),
            args: args.iter().map(strip_expr).collect(),
        },
    };
    Expr::new(kind, 0, 0)
}

fn strip_params(params: &[Param]) -> Vec<Param> {
    params
        .iter()
        .map(|p| Param {
            name: p.name.clone(),
            ty: p.ty.clone(),
            default: p.default.as_ref().map(strip_expr),
        })
        .collect()
}

fn strip_block(block: &Block) -> Block {
    block.iter().map(strip_stmt).collect()
}

fn strip_stmt(s: &Stmt) -> Stmt {
    let kind = match &s.kind {
        StmtKind::VarDecl {
            visibility,
            mutability,
            temp,
            name,
            ty,
            init,
        } => StmtKind::VarDecl {
            visibility: *visibility,
            mutability: *mutability,
            temp: *temp,
            name: name.clone(),
            ty: ty.clone(),
            init: init.as_ref().map(strip_expr),
        },
        StmtKind::Function(d) => StmtKind::Function(FnDecl {
            visibility: d.visibility,
            name: d.name.clone(),
            params: strip_params(&d.params),
            return_type: d.return_type.clone(),
            body: strip_block(&d.body),
        }),
        StmtKind::Expr(e) => StmtKind::Expr(strip_expr(e)),
        StmtKind::Assign { target, op, value } => StmtKind::Assign {
            target: strip_expr(target),
            op: *op,
            value: strip_expr(value),
        },
        StmtKind::Update { target, inc } => StmtKind::Update {
            target: strip_expr(target),
            inc: *inc,
        },
        StmtKind::Return(opt) => StmtKind::Return(opt.as_ref().map(strip_expr)),
        StmtKind::If {
            cond,
            then_block,
            elifs,
            else_block,
        } => StmtKind::If {
            cond: strip_expr(cond),
            then_block: strip_block(then_block),
            elifs: elifs
                .iter()
                .map(|(c, b)| (strip_expr(c), strip_block(b)))
                .collect(),
            else_block: else_block.as_ref().map(|b| strip_block(b)),
        },
        StmtKind::While { cond, body } => StmtKind::While {
            cond: strip_expr(cond),
            body: strip_block(body),
        },
        StmtKind::Loop { delay, body } => StmtKind::Loop {
            delay: delay.as_ref().map(strip_expr),
            body: strip_block(body),
        },
        StmtKind::Repeat { body, until } => StmtKind::Repeat {
            body: strip_block(body),
            until: strip_expr(until),
        },
        StmtKind::ForC {
            var,
            ty,
            init,
            cond,
            step,
            body,
        } => StmtKind::ForC {
            var: var.clone(),
            ty: ty.clone(),
            init: strip_expr(init),
            cond: strip_expr(cond),
            step: Box::new(strip_stmt(step)),
            body: strip_block(body),
        },
        StmtKind::ForIn {
            key,
            value,
            iterable,
            body,
        } => StmtKind::ForIn {
            key: key.clone(),
            value: value.clone(),
            iterable: strip_expr(iterable),
            body: strip_block(body),
        },
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => StmtKind::Switch {
            subject: subject.as_ref().map(strip_expr),
            cases: cases
                .iter()
                .map(|c| SwitchCase {
                    tests: c
                        .tests
                        .iter()
                        .map(|t| match t {
                            CaseTest::Expr(e) => CaseTest::Expr(strip_expr(e)),
                            CaseTest::Eq(e) => CaseTest::Eq(strip_expr(e)),
                            CaseTest::Rel(op, e) => CaseTest::Rel(*op, strip_expr(e)),
                        })
                        .collect(),
                    body: strip_block(&c.body),
                    line: 0,
                    col: 0,
                })
                .collect(),
            default: default.as_ref().map(|b| strip_block(b)),
        },
        StmtKind::Break(t) => StmtKind::Break(*t),
        StmtKind::Continue => StmtKind::Continue,
        StmtKind::Try {
            body,
            catch_name,
            catch_kind,
            catch_body,
        } => StmtKind::Try {
            body: strip_block(body),
            catch_name: catch_name.clone(),
            catch_kind: catch_kind.clone(),
            catch_body: strip_block(catch_body),
        },
        StmtKind::Block(b) => StmtKind::Block(strip_block(b)),
        StmtKind::Empty => StmtKind::Empty,
    };
    Stmt::new(kind, 0, 0)
}

fn strip_program(p: &Program) -> Program {
    Program {
        items: p.items.iter().map(strip_stmt).collect(),
    }
}

/// Position-independent structural equality.
fn assert_same_shape(a: &str, b: &str) {
    assert_eq!(
        strip_program(&parse_ok(a)),
        strip_program(&parse_ok(b)),
        "AST structures must be identical:\n  a = {}\n  b = {}",
        a,
        b
    );
}

// ----------------------------------------------------------------------
// then / do optional — identical AST
// ----------------------------------------------------------------------

#[test]
fn then_do_optional_produce_identical_ast() {
    // `then`/`do` only shift positions; the resulting AST is identical.
    assert_same_shape(
        "if x { y() } elseif z { w() } else { q() }",
        "if x then { y() } elseif z then { w() } else { q() }",
    );
    assert_same_shape("while a < 10 { a++ }", "while a < 10 do { a++ }");
    assert_same_shape("for i = 0, i < 3, i++ { f(i) }", "for i = 0, i < 3, i++ do { f(i) }");
    assert_same_shape(
        "for k, v in pairs(t) { f(k, v) }",
        "for k, v in pairs(t) do { f(k, v) }",
    );
    assert_same_shape(
        "if x { y() } elseif z { w() }",
        "if x then { y() } elseif z then { w() }",
    );
    // No confusion between parentheses/ternary and `do` in a `while` condition.
    assert_same_shape(
        "while a ? b : c { d() }",
        "while a ? b : c do { d() }",
    );

    // `for i: Number = ...` fills the type field; the rest is the same.
    let with_ty = parse_ok("for i: Number = 0, i < 3, i++ { f(i) }");
    let without_ty = parse_ok("for i = 0, i < 3, i++ { f(i) }");
    match (&with_ty.items[0].kind, &without_ty.items[0].kind) {
        (
            StmtKind::ForC {
                var: v1,
                ty: t1,
                init: i1,
                cond: c1,
                step: s1,
                body: b1,
            },
            StmtKind::ForC {
                var: v2,
                ty: t2,
                init: i2,
                cond: c2,
                step: s2,
                body: b2,
            },
        ) => {
            assert_eq!(v1, v2);
            assert_eq!(*t1, Some(TypeRef::Builtin(TypeTag::Number)));
            assert_eq!(*t2, None);
            assert_eq!(shape(i1), shape(i2));
            assert_eq!(shape(c1), shape(c2));
            assert_eq!(strip_stmt(s1), strip_stmt(s2));
            assert_eq!(strip_block(b1), strip_block(b2));
        }
        other => panic!("expected ForC: {:?}", other),
    }
}

// ----------------------------------------------------------------------
// Precedence and associativity (SPEC §7)
// ----------------------------------------------------------------------

#[test]
fn precedence_unary_and_power() {
    assert_eq!(eshape("-2^2"), "(neg (^ 2 2))");
    assert_eq!(eshape("2^3^2"), "(^ 2 (^ 3 2))");
    assert_eq!(eshape("2^-3"), "(^ 2 (neg 3))");
    assert_eq!(eshape("-2^3^2"), "(neg (^ 2 (^ 3 2)))");
}

#[test]
fn precedence_ternary_right_assoc() {
    assert_eq!(
        eshape("a ? b : c ? d : e"),
        "(?: a b (?: c d e))"
    );
    assert_eq!(
        eshape("a ? b ? c : d : e"),
        "(?: a (?: b c d) e)"
    );
}

#[test]
fn precedence_and_or() {
    assert_eq!(eshape("a or b and c"), "(or a (and b c))");
    assert_eq!(eshape("a and b or c"), "(or (and a b) c)");
    assert_eq!(eshape("a or b or c"), "(or (or a b) c)");
}

#[test]
fn precedence_arithmetic_and_comparison() {
    assert_eq!(eshape("1 + 2 * 3"), "(+ 1 (* 2 3))");
    assert_eq!(eshape("(1 + 2) * 3"), "(* (+ 1 2) 3)");
    assert_eq!(eshape("a - b - c"), "(- (- a b) c)");
    assert_eq!(eshape("a / b % c"), "(% (/ a b) c)");
    assert_eq!(eshape("1 < 2 == true"), "(== (< 1 2) true)");
    assert_eq!(eshape("a + b < c * d"), "(< (+ a b) (* c d))");
    assert_eq!(eshape("a == b and c != d"), "(and (== a b) (!= c d))");
}

#[test]
fn precedence_not() {
    // SPEC §14.1: `not` precedence is `(not a) == b`.
    assert_eq!(eshape("not a == b"), "(== (not a) b)");
    assert_eq!(eshape("not a and b"), "(and (not a) b)");
    assert_eq!(eshape("not a.b"), "(not (get a b))");
    assert_eq!(eshape("not -x"), "(not (neg x))");
}

#[test]
fn precedence_string_concat_and_method() {
    assert_eq!(
        eshape("\"42 str=\" + 42.toString()"),
        "(+ \"42 str=\" (call (get 42 toString)))"
    );
}

// ----------------------------------------------------------------------
// Same-line call rule and access chains
// ----------------------------------------------------------------------

#[test]
fn newline_breaks_call_binding() {
    let prog = parse_ok("var a = f\n(1 + 2)");
    assert_eq!(prog.items.len(), 2, "expected two statements");
    match &prog.items[0].kind {
        StmtKind::VarDecl {
            name, init: Some(init), ..
        } => {
            assert_eq!(name, "a");
            assert_eq!(shape(init), "f");
        }
        other => panic!("expected VarDecl: {:?}", other),
    }
    match &prog.items[1].kind {
        StmtKind::Expr(e) => assert_eq!(shape(e), "(+ 1 2)"),
        other => panic!("expected Expr: {:?}", other),
    }
}

#[test]
fn same_line_call_binds() {
    assert_eq!(eshape("f(1, 2)"), "(call f 1 2)");
    assert_eq!(eshape("f()"), "(call f)");
    assert_eq!(eshape("f(1,)"), "(call f 1)");
    assert_eq!(eshape("f(g(x))(y)"), "(call (call f (call g x)) y)");
}

#[test]
fn newline_breaks_member_call_but_dot_continues() {
    // `.` continues after a newline, while `(` must be on the same line.
    let e = expr("data\n.name");
    assert_eq!(shape(&e), "(get data name)");

    let prog = parse_ok("var a = f\n.x()");
    assert_eq!(prog.items.len(), 1, "`.x()` must continue after a newline");
    match &prog.items[0].kind {
        StmtKind::VarDecl { init: Some(init), .. } => {
            assert_eq!(shape(init), "(call (get f x))");
        }
        other => panic!("expected VarDecl: {:?}", other),
    }

    let prog = parse_ok("f\n(x)");
    assert_eq!(prog.items.len(), 2, "`f\\n(x)` must not be a call");
}

#[test]
fn member_access_forms() {
    assert_eq!(eshape("data.name"), "(get data name)");
    assert_eq!(eshape("data.(\"name\")"), "(geti data \"name\")");
    assert_eq!(eshape("data.(0)"), "(geti data 0)");
    assert_eq!(eshape("data.(\"0\")"), "(geti data \"0\")");
    assert_eq!(eshape("data.(-1)"), "(geti data (neg 1))");
    assert_eq!(eshape("data.(dynamicKey)"), "(geti data dynamicKey)");
    assert_eq!(eshape("data.len()"), "(call (get data len))");
    assert_eq!(eshape("data.(\"len\")"), "(geti data \"len\")");
    assert_eq!(eshape("data.(\"game name\")"), "(geti data \"game name\")");
    assert_eq!(eshape("a.b.c()"), "(call (get (get a b) c))");
    assert_eq!(eshape("data.(0).name"), "(get (geti data 0) name)");
}

#[test]
fn dotted_number_key_is_syntax_error() {
    let e = assert_syntax_err("var x = data.0");
    assert!(
        e.message.contains(".(0)"),
        "message should mention the parenthesized form: {}",
        e.message
    );
    let e = assert_syntax_err("data.3.14");
    assert!(e.message.contains("3.14"), "message: {}", e.message);
}

#[test]
fn square_bracket_access_is_syntax_error() {
    let e = assert_syntax_err("data[0]");
    assert!(
        e.message.contains(".()"),
        "message should mention `.()`: {}",
        e.message
    );
    assert_syntax_err("var x = data[0]");
}

#[test]
fn eq_bang_is_syntax_error() {
    let e = assert_syntax_err("var x = 0 =! 0");
    assert!(e.message.contains("!="), "message: {}", e.message);
}

// ----------------------------------------------------------------------
// Table literals
// ----------------------------------------------------------------------

#[test]
fn table_positional_empty_and_trailing() {
    assert_eq!(eshape("[]"), "[]");
    assert_eq!(eshape("[1, 2, 3]"), "[1 2 3]");
    assert_eq!(eshape("[1, 2, 3,]"), "[1 2 3]");
    assert_eq!(eshape("[(1 + 2)]"), "[(+ 1 2)]");
}

#[test]
fn table_named_dynamic_positional_mixed() {
    let src = r#"[
        "a",
        "b",
        name = "lull",
        "game name" = "Lull Game",
        "0" = "str zero",
        (-1) = "minus",
        (dynamicKey) = "value"
    ]"#;
    assert_eq!(
        eshape(src),
        "[\"a\" \"b\" (named \"name\" \"lull\") (named \"game name\" \"Lull Game\") (named \"0\" \"str zero\") (dyn (neg 1) \"minus\") (dyn dynamicKey \"value\")]"
    );
}

#[test]
fn table_colon_is_syntax_error() {
    let e = assert_syntax_err("var t = [name: \"x\"]");
    assert!(e.message.contains("="), "message: {}", e.message);
    assert_syntax_err("var t = [1, 2, name: 3]");
    assert_syntax_err("var t = [\"name\": 1]");
}

#[test]
fn table_stray_assign_is_syntax_error() {
    assert_syntax_err("var t = [1 = 2]");
    assert_syntax_err("var t = [a.b = 2]");
}

#[test]
fn table_inside_expression_and_function_arg() {
    assert_eq!(
        eshape("f([1, x = 2])"),
        "(call f [1 (named \"x\" 2)])"
    );
}

// ----------------------------------------------------------------------
// for / while / loop / repeat
// ----------------------------------------------------------------------

#[test]
fn for_c_forms() {
    let s = first_stmt("for i = 0, i < 10, i++ { f(i) }");
    match &s.kind {
        StmtKind::ForC {
            var,
            ty,
            init,
            cond,
            step,
            body,
        } => {
            assert_eq!(var, "i");
            assert_eq!(*ty, None);
            assert_eq!(shape(init), "0");
            assert_eq!(shape(cond), "(< i 10)");
            match &step.kind {
                StmtKind::Update { target, inc } => {
                    assert_eq!(ident_expr(target), "i");
                    assert!(*inc);
                }
                other => panic!("expected Update: {:?}", other),
            }
            assert_eq!(body.len(), 1);
        }
        other => panic!("expected ForC: {:?}", other),
    }

    let s = first_stmt("for i: Number = 0, i < 10, i-- { }");
    match &s.kind {
        StmtKind::ForC { ty, step, .. } => {
            assert_eq!(*ty, Some(TypeRef::Builtin(TypeTag::Number)));
            match &step.kind {
                StmtKind::Update { inc, .. } => assert!(!*inc),
                other => panic!("expected Update: {:?}", other),
            }
        }
        other => panic!("expected ForC: {:?}", other),
    }
}

#[test]
fn for_c_step_assign_and_expr() {
    let s = first_stmt("for i = 0, i < 10, i += 2 { }");
    match &s.kind {
        StmtKind::ForC { step, .. } => match &step.kind {
            StmtKind::Assign { target, op, value } => {
                assert_eq!(ident_expr(target), "i");
                assert_eq!(*op, AssignOp::Add);
                assert_eq!(shape(value), "2");
            }
            other => panic!("expected Assign: {:?}", other),
        },
        other => panic!("expected ForC: {:?}", other),
    }

    let s = first_stmt("for i = 0, i < 10, step() { }");
    match &s.kind {
        StmtKind::ForC { step, .. } => match &step.kind {
            StmtKind::Expr(e) => assert_eq!(shape(e), "(call step)"),
            other => panic!("expected Expr: {:?}", other),
        },
        other => panic!("expected ForC: {:?}", other),
    }
}

#[test]
fn for_in_forms() {
    let s = first_stmt("for k, v in pairs(data) { f(k, v) }");
    match &s.kind {
        StmtKind::ForIn {
            key,
            value,
            iterable,
            body,
        } => {
            assert_eq!(key, "k");
            assert_eq!(value, "v");
            assert_eq!(shape(iterable), "(call pairs data)");
            assert_eq!(body.len(), 1);
        }
        other => panic!("expected ForIn: {:?}", other),
    }
}

#[test]
fn for_in_requires_pairs_call() {
    assert_syntax_err("for x in y { }");
    assert_syntax_err("for x in pairs(y) { }");
    assert_syntax_err("for k, v in other(t) { }");
    assert_syntax_err("for k, v in t { }");
    assert_syntax_err("for k, v in pairs(t, u) { }");
    assert_syntax_err("for k, v in pairs() { }");
    // `pairs` stays a normal identifier in other expressions.
    assert_eq!(eshape("pairs(t)"), "(call pairs t)");
}

#[test]
fn repeat_loop_while_forms() {
    let s = first_stmt("repeat { var x = 1 } until x == 1");
    match &s.kind {
        StmtKind::Repeat { body, until } => {
            assert_eq!(body.len(), 1);
            assert_eq!(shape(until), "(== x 1)");
        }
        other => panic!("expected Repeat: {:?}", other),
    }

    let s = first_stmt("loop { break }");
    match &s.kind {
        StmtKind::Loop { delay, body } => {
            assert!(delay.is_none());
            assert!(matches!(body[0].kind, StmtKind::Break(None)));
        }
        other => panic!("expected Loop: {:?}", other),
    }

    let s = first_stmt("loop(500) { break }");
    match &s.kind {
        StmtKind::Loop { delay, .. } => {
            assert_eq!(shape(delay.as_ref().unwrap()), "500");
        }
        other => panic!("expected Loop: {:?}", other),
    }

    let s = first_stmt("while a < 10 do { a++ }");
    match &s.kind {
        StmtKind::While { cond, body } => {
            assert_eq!(shape(cond), "(< a 10)");
            assert_eq!(body.len(), 1);
        }
        other => panic!("expected While: {:?}", other),
    }
}

// ----------------------------------------------------------------------
// switch
// ----------------------------------------------------------------------

#[test]
fn switch_condition_mode() {
    let s = first_stmt(
        r#"switch {
            case score == 1 { print("one") }
            case score > 5 { print("large") }
            default { print("none") }
        }"#,
    );
    match &s.kind {
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            assert!(subject.is_none());
            assert_eq!(cases.len(), 2);
            assert!(matches!(&cases[0].tests[..], [CaseTest::Expr(e)] if shape(e) == "(== score 1)"));
            assert!(matches!(&cases[1].tests[..], [CaseTest::Expr(e)] if shape(e) == "(> score 5)"));
            assert!(default.is_some());
        }
        other => panic!("expected Switch: {:?}", other),
    }
}

#[test]
fn switch_value_mode_tests() {
    let s = first_stmt(
        r#"switch x {
            case 1 { a() }
            case > 5 { b() }
            case 10, 20 { c() }
            case 1, > 5 { d() }
            case <= 3, 7, >= 9 { e() }
            default { f() }
        }"#,
    );
    match &s.kind {
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            assert_eq!(shape(subject.as_ref().unwrap()), "x");
            assert_eq!(cases.len(), 5);

            let tests = |i: usize| -> &[CaseTest] { &cases[i].tests };
            assert!(matches!(tests(0), [CaseTest::Eq(e)] if shape(e) == "1"));
            assert!(matches!(tests(1), [CaseTest::Rel(RelOp::Gt, e)] if shape(e) == "5"));
            assert!(matches!(
                tests(2),
                [CaseTest::Eq(a), CaseTest::Eq(b)] if shape(a) == "10" && shape(b) == "20"
            ));
            assert!(matches!(
                tests(3),
                [CaseTest::Eq(a), CaseTest::Rel(RelOp::Gt, b)] if shape(a) == "1" && shape(b) == "5"
            ));
            match tests(4) {
                [
                    CaseTest::Rel(RelOp::Le, a),
                    CaseTest::Eq(b),
                    CaseTest::Rel(RelOp::Ge, c),
                ] => {
                    assert_eq!(shape(a), "3");
                    assert_eq!(shape(b), "7");
                    assert_eq!(shape(c), "9");
                }
                other => panic!("unexpected tests: {:?}", other),
            }
            assert!(default.is_some());
        }
        other => panic!("expected Switch: {:?}", other),
    }
}

#[test]
fn switch_body_only_allows_case_and_default() {
    assert_syntax_err("switch x { var y = 1 }");
    assert_syntax_err("switch { print(1) }");
    assert_syntax_err("switch x { default {} case 1 {} }");
    assert_syntax_err("switch x { default {} default {} }");
    assert_syntax_err("switch x { case 1 { }");
    // An empty switch is valid.
    let s = first_stmt("switch x { }");
    match s.kind {
        StmtKind::Switch {
            subject,
            cases,
            default,
        } => {
            assert!(subject.is_some());
            assert!(cases.is_empty());
            assert!(default.is_none());
        }
        other => panic!("expected Switch: {:?}", other),
    }
}

#[test]
fn switch_break_binds_to_switch_and_continue_needs_loop() {
    // break inside a switch is valid.
    parse_ok("switch x { case 1 { break } default { break } }");
    // continue inside a switch (no loop) is invalid.
    assert_syntax_err("switch x { case 1 { continue } }");
    // break and continue inside a switch within a loop are valid.
    parse_ok("for i = 0, i < 3, i++ { switch i { case 1 { break } case 2 { continue } } }");
    // break inside a function within a switch is invalid.
    assert_syntax_err("switch x { case 1 { var f = { break } } }");
}

// ----------------------------------------------------------------------
// break / continue contexts
// ----------------------------------------------------------------------

#[test]
fn break_continue_context_errors() {
    assert_syntax_err("break");
    assert_syntax_err("continue");
    assert_syntax_err("if x { break }");
    assert_syntax_err("if x { continue }");
    assert_syntax_err("function f() { break }");
    assert_syntax_err("function f() { continue }");
    assert_syntax_err("while x { function f() { continue } }");
    assert_syntax_err("for i = 0, i < 3, i++ { var f = function() { break } }");
}

#[test]
fn break_continue_valid_contexts() {
    parse_ok("while x { break }");
    parse_ok("while x { continue }");
    parse_ok("loop { if x { break } else { continue } }");
    parse_ok("repeat { continue } until x");
    parse_ok("for k, v in pairs(t) { if k == 1 { continue } break }");
}

#[test]
fn break_continue_trailing_statement_same_line_error() {
    assert_syntax_err("while x { break y }");
    assert_syntax_err("while x { continue y }");
    // An expression may follow on the next line.
    parse_ok("while x {\n break\n y()\n}");
    // `}` or `;` may be on the same line.
    parse_ok("while x { break; }");
    parse_ok("while x { if y { break } }");
}

// ----------------------------------------------------------------------
// temp declarations and temp.* forms
// ----------------------------------------------------------------------

fn var_decl_fields(src: &str) -> (Visibility, Mutability, Option<TempQuota>, String, Option<TypeRef>) {
    match first_stmt(src).kind {
        StmtKind::VarDecl {
            visibility,
            mutability,
            temp,
            name,
            ty,
            init,
        } => {
            assert!(init.is_some(), "init is required");
            (visibility, mutability, temp, name, ty)
        }
        other => panic!("expected VarDecl: {:?}", other),
    }
}

#[test]
fn temp_declarations_four_forms() {
    let (vis, mutab, temp, name, ty) =
        var_decl_fields(r#"temp(4, 8) public var key: String = "ABC""#);
    assert_eq!(vis, Visibility::Public);
    assert_eq!(mutab, Mutability::Var);
    assert_eq!(temp, Some(TempQuota { read: Some(4), write: Some(8) }));
    assert_eq!(name, "key");
    assert_eq!(ty, Some(TypeRef::Builtin(TypeTag::String)));

    let (vis, mutab, temp, name, ty) = var_decl_fields(r#"temp(2, 0) val token: String = "ONCE""#);
    assert_eq!(vis, Visibility::Local);
    assert_eq!(mutab, Mutability::Val);
    assert_eq!(temp, Some(TempQuota { read: Some(2), write: Some(0) }));
    assert_eq!(name, "token");
    assert_eq!(ty, Some(TypeRef::Builtin(TypeTag::String)));

    let (_, mutab, temp, name, _) = var_decl_fields("temp(3, _) var counter: Number = 0");
    assert_eq!(mutab, Mutability::Var);
    assert_eq!(temp, Some(TempQuota { read: Some(3), write: None }));
    assert_eq!(name, "counter");

    let (_, _, temp, name, _) = var_decl_fields(r#"temp(_, 2) var writeOnly: String = "A""#);
    assert_eq!(temp, Some(TempQuota { read: None, write: Some(2) }));
    assert_eq!(name, "writeOnly");

    // `private`/`local`/`global` are accepted too.
    let (vis, _, _, _, _) = var_decl_fields("temp(1, 1) private var a = 1");
    assert_eq!(vis, Visibility::Private);
    let (vis, _, _, _, _) = var_decl_fields("temp(1, 1) global var b = 1");
    assert_eq!(vis, Visibility::Public);
    let (vis, _, _, _, _) = var_decl_fields("temp(1, 1) var c = 1");
    assert_eq!(vis, Visibility::Local);
}

#[test]
fn temp_val_requires_zero_write() {
    let e = assert_syntax_err("temp(1, 1) val x = 0");
    assert!(e.message.contains("0"), "message: {}", e.message);
    assert_syntax_err("temp(1, _) val x = 0");
    // Valid ones:
    parse_ok("temp(1, 0) val x = 0");
    parse_ok("temp(1, 0) public val C = class { }");
    parse_ok("temp(1, _) var x = 0");
}

#[test]
fn temp_quota_values_validation() {
    assert_syntax_err("temp(-1, 2) var x = 0");
    assert_syntax_err("temp(1, -2) var x = 0");
    assert_syntax_err("temp(1.5, 2) var x = 0");
    assert_syntax_err("temp(a, 2) var x = 0");
    assert_syntax_err("temp(1) var x = 0");
    assert_syntax_err("temp(1, 2, 3) var x = 0");
    assert_syntax_err("temp(1, 2) var x");
    assert_syntax_err("temp(1, 2) var x = 1, 5");
    assert_syntax_err("temp(1, 2) function f() { }");
    // `_` is only allowed in quota position; it cannot be a target.
    assert_temp_err("temp.left(_)");
}

#[test]
fn temp_other_usages_are_syntax_error() {
    assert_syntax_err("temp");
    assert_syntax_err("temp x");
    assert_syntax_err("var x = temp");
    assert_syntax_err("var x = temp(1, 2)");
    assert_syntax_err("var x = temp.foo(a)");
    assert_syntax_err("temp.left");
}

#[test]
fn temp_op_forms() {
    assert_eq!(eshape("temp.left(x)"), "(temp.left x)");
    assert_eq!(eshape("temp.lock(x)"), "(temp.lock x)");
    assert_eq!(eshape("temp.set(x, 2, 1)"), "(temp.set x 2 1)");
    assert_eq!(eshape("temp.add(x, 1, _)"), "(temp.add x 1 _)");
    assert_eq!(eshape("temp.add(x, -1, 2)"), "(temp.add x (neg 1) 2)");
    assert_eq!(eshape("temp.set(x, _, _)"), "(temp.set x _ _)");

    // The ExprKind really is TempOp (not GetMember+Call).
    match expr("temp.left(x)").kind {
        ExprKind::TempOp { op, target, args } => {
            assert_eq!(op, TempOpKind::Left);
            assert_eq!(ident_expr(&target), "x");
            assert!(args.is_empty());
        }
        other => panic!("expected TempOp: {:?}", other),
    }
}

#[test]
fn temp_op_result_usable_in_expression_and_member_chain() {
    assert_eq!(eshape("temp.left(key).read"), "(get (temp.left key) read)");
    assert_eq!(
        eshape("\"left read=\" + toString(temp.left(key).read)"),
        "(+ \"left read=\" (call toString (get (temp.left key) read)))"
    );
    // `temp.left(x)` can be a call argument, a condition and an assignment value.
    assert_eq!(eshape("f(temp.left(x))"), "(call f (temp.left x))");
    assert_eq!(eshape("temp.left(x).read > 0"), "(> (get (temp.left x) read) 0)");
    parse_ok("var r = temp.left(x).read");
    parse_ok("temp.set(x, 2, 1)");
}

#[test]
fn temp_op_argument_errors() {
    // Target is not an identifier => TempError.
    assert_temp_err("temp.left(1)");
    assert_temp_err("temp.left(\"x\")");
    assert_temp_err("temp.lock(a.b)");
    // Arity errors => TempError.
    assert_temp_err("temp.left()");
    assert_temp_err("temp.left(a, b)");
    assert_temp_err("temp.lock(a, b)");
    assert_temp_err("temp.set(a, 1)");
    assert_temp_err("temp.add(a)");
    // Quota argument is not an integer literal or `_` => TempError.
    assert_temp_err("temp.set(a, b, 1)");
    assert_temp_err("temp.set(a, 1.5, 1)");
    assert_temp_err("temp.add(a, 1, \"x\")");
    assert_temp_err("temp.set(a, 2 + 2, 1)");
    // The first argument of set/add must also be an identifier.
    assert_temp_err("temp.set(1, 2, 1)");
}

// ----------------------------------------------------------------------
// Functions / closure / `{}` distinction
// ----------------------------------------------------------------------

#[test]
fn named_function_typed_defaults_and_return() {
    let s = first_stmt("function f(a: Number, b: Number = 0): Number { return a + b }");
    match s.kind {
        StmtKind::Function(decl) => {
            assert_eq!(decl.visibility, Visibility::Local);
            assert_eq!(decl.name, "f");
            assert_eq!(decl.params.len(), 2);
            assert_eq!(decl.params[0].name, "a");
            assert_eq!(decl.params[0].ty, Some(TypeRef::Builtin(TypeTag::Number)));
            assert!(decl.params[0].default.is_none());
            assert_eq!(decl.params[1].name, "b");
            assert_eq!(decl.params[1].ty, Some(TypeRef::Builtin(TypeTag::Number)));
            assert_eq!(shape(decl.params[1].default.as_ref().unwrap()), "0");
            assert_eq!(decl.return_type, Some(TypeRef::Builtin(TypeTag::Number)));
            assert_eq!(decl.body.len(), 1);
            assert!(matches!(decl.body[0].kind, StmtKind::Return(Some(_))));
        }
        other => panic!("expected Function: {:?}", other),
    }

    // Untyped parameter with a default value.
    let s = first_stmt("function g(x = [1, 2]) { }");
    match s.kind {
        StmtKind::Function(decl) => {
            assert_eq!(decl.return_type, None);
            assert_eq!(shape(decl.params[0].default.as_ref().unwrap()), "[1 2]");
        }
        other => panic!("expected Function: {:?}", other),
    }
}

#[test]
fn visibility_prefixes_on_functions() {
    for (src, vis) in [
        ("local function f() {}", Visibility::Private),
        ("private function f() {}", Visibility::Private),
        ("global function f() {}", Visibility::Public),
        ("public function f() {}", Visibility::Public),
        ("function f() {}", Visibility::Local),
    ] {
        match first_stmt(src).kind {
            StmtKind::Function(d) => {
                assert_eq!(d.visibility, vis, "source: {}", src);
                assert_eq!(d.name, "f");
            }
            other => panic!("expected Function: {:?}", other),
        }
    }
}

#[test]
fn anonymous_function_and_brace_closures() {
    assert_eq!(
        eshape("function(a: Number, b: Number): Number { return a + b }"),
        "(fn/2)"
    );
    assert_eq!(eshape("{ return 1 }"), "(fn/0)");

    // `{}` in expression position is a 0-parameter closure.
    let s = first_stmt("var f = { return 1 }");
    match s.kind {
        StmtKind::VarDecl { init: Some(init), .. } => match init.kind {
            ExprKind::Function {
                params,
                return_type,
                body,
            } => {
                assert!(params.is_empty());
                assert!(return_type.is_none());
                assert_eq!(body.len(), 1);
            }
            other => panic!("expected Function: {:?}", other),
        },
        other => panic!("expected VarDecl: {:?}", other),
    }

    assert_eq!(eshape("task.spawn({ return 1 })"), "(call (get task spawn) (fn/0))");
    assert_eq!(eshape("[{ }]"), "[(fn/0)]");
    assert_eq!(eshape("f({ })"), "(call f (fn/0))");
    match first_stmt("return { return 1 }").kind {
        StmtKind::Return(Some(e)) => assert_eq!(shape(&e), "(fn/0)"),
        other => panic!("expected Return: {:?}", other),
    }
    // A ternary branch in expression position -> closure.
    assert_eq!(eshape("a ? { } : { }"), "(?: a (fn/0) (fn/0))");
    // A `{` after a control keyword is a block.
    assert!(matches!(
        first_stmt("if x { y() }").kind,
        StmtKind::If { .. }
    ));
}

#[test]
fn function_body_scoping_of_break_context() {
    // `break` inside a named function within a loop is invalid; the outer loop continues.
    assert_syntax_err("while x { function f() { continue } }");
    parse_ok("while x { function f() { return } continue }");
}

// ----------------------------------------------------------------------
// class
// ----------------------------------------------------------------------

#[test]
fn class_player_members() {
    let s = first_stmt(
        r#"public val Player = class {
            public var name: String = "Anonymous"
            private var health: Number = 100

            public function init(name: String, health: Number) {
                self.name = name
                self.health = health
            }

            public function takeDamage(m: Number) {
                self.health = self.health - m
                if self.health < 0 { self.health = 0 }
            }

            public function getHealth(): Number {
                return self.health
            }
        }"#,
    );
    match s.kind {
        StmtKind::VarDecl {
            visibility,
            mutability,
            temp,
            name,
            ty,
            init,
        } => {
            assert_eq!(visibility, Visibility::Public);
            assert_eq!(mutability, Mutability::Val);
            assert!(temp.is_none());
            assert_eq!(name, "Player");
            assert_eq!(ty, None);
            match init.unwrap().kind {
                ExprKind::Class(members) => {
                    assert_eq!(members.len(), 5);
                    match &members[0] {
                        ClassMember::Field {
                            visibility,
                            mutability,
                            name,
                            ty,
                            init,
                        } => {
                            assert_eq!(*visibility, Visibility::Public);
                            assert_eq!(*mutability, Mutability::Var);
                            assert_eq!(name, "name");
                            assert_eq!(*ty, Some(TypeRef::Builtin(TypeTag::String)));
                            assert_eq!(shape(init), "\"Anonymous\"");
                        }
                        other => panic!("expected Field: {:?}", other),
                    }
                    match &members[1] {
                        ClassMember::Field {
                            visibility,
                            name,
                            ty,
                            ..
                        } => {
                            assert_eq!(*visibility, Visibility::Private);
                            assert_eq!(name, "health");
                            assert_eq!(*ty, Some(TypeRef::Builtin(TypeTag::Number)));
                        }
                        other => panic!("expected Field: {:?}", other),
                    }
                    match &members[4] {
                        ClassMember::Method {
                            visibility,
                            name,
                            params,
                            return_type,
                            body,
                        } => {
                            assert_eq!(*visibility, Visibility::Public);
                            assert_eq!(name, "getHealth");
                            assert!(params.is_empty());
                            assert_eq!(*return_type, Some(TypeRef::Builtin(TypeTag::Number)));
                            assert_eq!(body.len(), 1);
                        }
                        other => panic!("expected Method: {:?}", other),
                    }
                }
                other => panic!("expected Class: {:?}", other),
            }
        }
        other => panic!("expected VarDecl: {:?}", other),
    }
}

#[test]
fn class_rejects_local_and_global_members() {
    let e = assert_syntax_err("var C = class { local var x = 1 }");
    assert!(e.message.contains("public"), "message: {}", e.message);
    assert_syntax_err("var C = class { global var x = 1 }");
    assert_syntax_err("var C = class { local function f() {} }");
    assert_syntax_err("var C = class { global function f() {} }");
}

#[test]
fn class_rejects_field_level_temp() {
    // S-2 / SPEC §14.1: field-level temp(...) declarations inside a class body are forbidden.
    assert_syntax_err("var C = class { temp(1, 0) val x = 1 }");
    assert_syntax_err("var C = class { public temp(1, 0) val x = 1 }");
    assert_syntax_err("var C = class { private temp(1, 0) var x = 1 }");
    assert_syntax_err("var C = class { public var x = 1\n temp(1, 0) val y = 2 }");
    // However, a `temp.*` call on an outer temp inside a field initializer is syntactically valid;
    // `temp_check` verifies whether the target is really a temp (engine_tests).
    parse_ok("var C = class { public var x = temp.left(y).read }");
}

#[test]
fn class_members_default_to_private() {
    // Omitting an explicit visibility makes the member private.
    let s = first_stmt("var C = class { var x = 1 }");
    match s.kind {
        StmtKind::VarDecl { init: Some(init), .. } => match init.kind {
            ExprKind::Class(members) => match &members[0] {
                ClassMember::Field { visibility, mutability, name, .. } => {
                    assert_eq!(*visibility, Visibility::Private);
                    assert_eq!(*mutability, Mutability::Var);
                    assert_eq!(name, "x");
                }
                other => panic!("expected Field: {:?}", other),
            },
            other => panic!("expected Class: {:?}", other),
        },
        other => panic!("expected VarDecl: {:?}", other),
    }
    let s = first_stmt("var C = class { function f() {} }");
    match s.kind {
        StmtKind::VarDecl { init: Some(init), .. } => match init.kind {
            ExprKind::Class(members) => match &members[0] {
                ClassMember::Method { visibility, name, .. } => {
                    assert_eq!(*visibility, Visibility::Private);
                    assert_eq!(name, "f");
                }
                other => panic!("expected Method: {:?}", other),
            },
            other => panic!("expected Class: {:?}", other),
        },
        other => panic!("expected VarDecl: {:?}", other),
    }
    assert_syntax_err("var C = class { 1 }");
    // A field initializer is required.
    assert_syntax_err("var C = class { public var x }");
    parse_ok("var C = class { public val x = 1 }");
    parse_ok("var C = class { private function f() { temp(1, 1) var t = 0; return t } }");
}

#[test]
fn class_inheritance_is_syntax_error() {
    let e = assert_syntax_err("var C = class(Parent) { }");
    assert!(e.message.contains("Inheritance") || e.message.contains("v0.5.0"), "message: {}", e.message);
    assert_syntax_err("var C = class (Parent) { }");
}

#[test]
fn class_is_expression() {
    assert_eq!(eshape("class { }"), "(class)");
    parse_ok("f(class { public var x = 1 })");
    parse_ok("return class { }");
}

// ----------------------------------------------------------------------
// try / catch / import
// ----------------------------------------------------------------------

#[test]
fn try_catch_requires_name() {
    let s = first_stmt(r#"try { error("x") } catch err { print(err.kind) }"#);
    match s.kind {
        StmtKind::Try {
            body,
            catch_name,
            catch_kind,
            catch_body,
        } => {
            assert_eq!(body.len(), 1);
            assert_eq!(catch_name, "err");
            assert_eq!(catch_kind, None);
            assert_eq!(catch_body.len(), 1);
        }
        other => panic!("expected Try: {:?}", other),
    }

    assert_syntax_err("try { } catch { }");
    assert_syntax_err("try { } catch err");
    assert_syntax_err("try { } err { }");
    assert_syntax_err("try { } catch 1 { }");
    // break inside try/catch binds to the outer loop.
    parse_ok("while x { try { break } catch e { continue } }");
}

#[test]
fn import_forms() {
    let s = first_stmt(r#"var m = import("math_util.lull")"#);
    match s.kind {
        StmtKind::VarDecl { init: Some(init), .. } => {
            assert_eq!(shape(&init), "(import \"math_util.lull\")");
        }
        other => panic!("expected VarDecl: {:?}", other),
    }
    assert_eq!(eshape("import(path + \".lull\")"), "(import (+ path \".lull\"))");
    assert_syntax_err("import()");
    assert_syntax_err("import");
    // `import` is a keyword and cannot be a variable name.
    assert_syntax_err("var import = 1");
}

// ----------------------------------------------------------------------
// var/val, visibility, assignment/update, return
// ----------------------------------------------------------------------

#[test]
fn var_val_declaration_rules() {
    // init is required
    assert_syntax_err("var x");
    assert_syntax_err("val x");
    assert_syntax_err("var x: Number");
    // single name
    assert_syntax_err("var x = 1, y = 2");
    assert_syntax_err("var x, y = 1");
    assert_syntax_err("val x = 1, 5");
    // Any identifier is accepted as a type name (user-defined classes are checked at runtime).
    let (_, _, _, _, ty) = var_decl_fields("var x: Bogus = 1");
    assert_eq!(ty, Some(TypeRef::Named("Bogus".to_string())));
    // valid forms
    let (vis, mutab, temp, name, ty) = var_decl_fields(r#"var x: String = "z""#);
    assert_eq!((vis, mutab, temp, name, ty), (Visibility::Local, Mutability::Var, None, "x".into(), Some(TypeRef::Builtin(TypeTag::String))));
    let (_, mutab, _, _, ty) = var_decl_fields("val y: Number = 0");
    assert_eq!(mutab, Mutability::Val);
    assert_eq!(ty, Some(TypeRef::Builtin(TypeTag::Number)));
    let (_, _, _, _, ty) = var_decl_fields("var plain = 42");
    assert_eq!(ty, None);
    // All types
    for (name, tag) in [
        ("Number", TypeTag::Number),
        ("String", TypeTag::String),
        ("Boolean", TypeTag::Boolean),
        ("Table", TypeTag::Table),
        ("Function", TypeTag::Function),
        ("Class", TypeTag::Class),
        ("Instance", TypeTag::Instance),
        ("Thread", TypeTag::Thread),
        ("Channel", TypeTag::Channel),
        ("Any", TypeTag::Any),
        ("Nil", TypeTag::Nil),
    ] {
        let src = format!("var x: {} = nil", name);
        let (_, _, _, _, ty) = var_decl_fields(&src);
        assert_eq!(ty, Some(TypeRef::Builtin(tag)), "type: {}", name);
    }
}

#[test]
fn visibility_aliases_at_file_and_function_scope() {
    for (src, vis) in [
        ("local var a = 1", Visibility::Private),
        ("private var a = 1", Visibility::Private),
        ("global var a = 1", Visibility::Public),
        ("public var a = 1", Visibility::Public),
        ("var a = 1", Visibility::Local),
        ("val a = 1", Visibility::Local),
    ] {
        let (v, _, _, _, _) = var_decl_fields(src);
        assert_eq!(v, vis, "source: {}", src);
    }
    // Also valid inside a function body.
    match first_stmt("function f() { local var a = 1 global var b = 2 private val c = 3 public val d = 4 }").kind {
        StmtKind::Function(d) => {
            assert_eq!(d.body.len(), 4);
            match &d.body[0].kind {
                StmtKind::VarDecl { visibility, .. } => assert_eq!(*visibility, Visibility::Private),
                other => panic!("{:?}", other),
            }
            match &d.body[1].kind {
                StmtKind::VarDecl { visibility, .. } => assert_eq!(*visibility, Visibility::Public),
                other => panic!("{:?}", other),
            }
        }
        other => panic!("expected Function: {:?}", other),
    }
}

#[test]
fn assignments_and_updates() {
    for (src, op, rhs) in [
        ("x = 1", AssignOp::Assign, "1"),
        ("x += 1", AssignOp::Add, "1"),
        ("x -= 1", AssignOp::Sub, "1"),
        ("x *= 2", AssignOp::Mul, "2"),
        ("x /= 2", AssignOp::Div, "2"),
        ("x %= 2", AssignOp::Mod, "2"),
        ("x ^= 2", AssignOp::Pow, "2"),
    ] {
        let s = first_stmt(src);
        match s.kind {
            StmtKind::Assign { target, op: got, value } => {
                assert_eq!(ident_expr(&target), "x", "source: {}", src);
                assert_eq!(got, op, "source: {}", src);
                assert_eq!(shape(&value), rhs, "source: {}", src);
            }
            other => panic!("expected Assign ({}): {:?}", src, other),
        }
    }

    // Member access targets
    let s = first_stmt("data.(1) = \"B\"");
    match s.kind {
        StmtKind::Assign { target, op, value } => {
            assert_eq!(op, AssignOp::Assign);
            assert_eq!(shape(&target), "(geti data 1)");
            assert_eq!(shape(&value), "\"B\"");
        }
        other => panic!("expected Assign: {:?}", other),
    }
    let s = first_stmt("data.name = \"lull 0.1\"");
    assert!(matches!(s.kind, StmtKind::Assign { .. }));
    let s = first_stmt("self.health = self.health - m");
    match s.kind {
        StmtKind::Assign { target, value, .. } => {
            assert_eq!(shape(&target), "(get self health)");
            assert_eq!(shape(&value), "(- (get self health) m)");
        }
        other => panic!("expected Assign: {:?}", other),
    }

    let s = first_stmt("rounds++");
    match s.kind {
        StmtKind::Update { target, inc } => {
            assert_eq!(ident_expr(&target), "rounds");
            assert!(inc);
        }
        other => panic!("expected Update: {:?}", other),
    }
    let s = first_stmt("data.name--");
    match s.kind {
        StmtKind::Update { target, inc } => {
            assert_eq!(shape(&target), "(get data name)");
            assert!(!inc);
        }
        other => panic!("expected Update: {:?}", other),
    }
}

#[test]
fn invalid_assignment_targets() {
    assert_syntax_err("1 = 2");
    assert_syntax_err("\"a\" = 1");
    assert_syntax_err("f() = 1");
    assert_syntax_err("(a + b) = 1");
    assert_syntax_err("a + b = 1");
    assert_syntax_err("nil++");
    assert_syntax_err("f()++");
    // Chained assignment is not a statement.
    assert_syntax_err("a = b = c");
    // No expression may follow an update on the same line.
    assert_syntax_err("x++ y");
    parse_ok("x++\ny");
}

#[test]
fn return_forms() {
    match first_stmt("function f() { return }").kind {
        StmtKind::Function(d) => assert!(matches!(d.body[0].kind, StmtKind::Return(None))),
        other => panic!("expected Function: {:?}", other),
    }
    match first_stmt("function f() { return 1 + 2 }").kind {
        StmtKind::Function(d) => match &d.body[0].kind {
            StmtKind::Return(Some(e)) => assert_eq!(shape(e), "(+ 1 2)"),
            other => panic!("expected Return: {:?}", other),
        },
        other => panic!("expected Function: {:?}", other),
    }
    // A value after a newline is a different statement.
    let prog = parse_ok("function f() {\n return\n x()\n}");
    match &prog.items[0].kind {
        StmtKind::Function(d) => {
            assert_eq!(d.body.len(), 2);
            assert!(matches!(d.body[0].kind, StmtKind::Return(None)));
            assert!(matches!(d.body[1].kind, StmtKind::Expr(_)));
        }
        other => panic!("expected Function: {:?}", other),
    }
    // If `}` comes immediately, there is no value.
    match first_stmt("function f() { return }").kind {
        StmtKind::Function(d) => assert!(matches!(d.body[0].kind, StmtKind::Return(None))),
        other => panic!("expected Function: {:?}", other),
    }
}

#[test]
fn semicolons_and_empty_statements_skipped() {
    let prog = parse_ok(";;; var a = 1;;; var b = 2; ;");
    assert_eq!(prog.items.len(), 2);
    let prog = parse_ok("");
    assert!(prog.items.is_empty());
    let prog = parse_ok("# only a comment\n#[[ block ]]");
    assert!(prog.items.is_empty());
}

#[test]
fn underscore_is_ident_in_expressions() {
    // `_` in expression position is represented as Ident("_") (AST documentation).
    assert_eq!(eshape("_"), "_");
    parse_ok("var x = _");
}

#[test]
fn nested_blocks_and_if_elseif_else() {
    let s = first_stmt("if a then { b() } elseif c { d() } elseif e then { f() } else { g() }");
    match s.kind {
        StmtKind::If {
            cond,
            then_block,
            elifs,
            else_block,
        } => {
            assert_eq!(shape(&cond), "a");
            assert_eq!(then_block.len(), 1);
            assert_eq!(elifs.len(), 2);
            assert_eq!(shape(&elifs[0].0), "c");
            assert_eq!(shape(&elifs[1].0), "e");
            assert!(else_block.is_some());
        }
        other => panic!("expected If: {:?}", other),
    }
    // Without else it is None.
    match first_stmt("if a { b() }").kind {
        StmtKind::If { else_block, .. } => assert!(else_block.is_none()),
        other => panic!("expected If: {:?}", other),
    }
}

#[test]
fn nested_control_blocks_parse() {
    parse_ok(
        r#"
        while a {
            if b then {
                for i = 0, i < 3, i++ {
                    switch i {
                        case 0, 1 { continue }
                        default { break }
                    }
                }
            }
        }
        "#,
    );
}

// ----------------------------------------------------------------------
// Example files
// ----------------------------------------------------------------------

#[test]
fn examples_parse() {
    let main_src = include_str!("../../../examples/main.lull");
    let math_src = include_str!("../../../examples/math_util.lull");
    let main = parse_ok(main_src);
    let math = parse_ok(math_src);
    assert!(!main.items.is_empty());
    assert_eq!(math.items.len(), 3);
    match &math.items[0].kind {
        StmtKind::Function(d) => {
            assert_eq!(d.visibility, Visibility::Public);
            assert_eq!(d.name, "add");
            assert_eq!(d.return_type, Some(TypeRef::Builtin(TypeTag::Number)));
        }
        other => panic!("expected Function: {:?}", other),
    }
    match &math.items[1].kind {
        StmtKind::VarDecl { visibility, name, .. } => {
            assert_eq!(*visibility, Visibility::Private);
            assert_eq!(name, "hiddenFactor");
        }
        other => panic!("expected VarDecl: {:?}", other),
    }
}

#[test]
fn parse_accepts_token_slice_directly() {
    // `parse(source_name, &tokens)` can be used directly.
    let toks = lull_core::lex("var x = 1 + 2", "direct.lull").unwrap();
    let prog = lull_core::parse("direct.lull", &toks).unwrap();
    assert_eq!(prog.items.len(), 1);
}

#[test]
fn error_messages_have_line_and_col() {
    let e = assert_syntax_err("var x = 1\nvar y = data.0\n");
    assert_eq!(e.line, Some(2));
    assert!(e.col.is_some());
    let e = assert_temp_err("temp.left(1)");
    assert_eq!(e.line, Some(1));
    // The position is the start of the invalid argument (`temp.left(|1)`).
    assert_eq!(e.col, Some(11));
}

// ----------------------------------------------------------------------
// String interpolation
// ----------------------------------------------------------------------

#[test]
fn interpolation_expression_parses_to_ast_parts() {
    assert_eq!(eshape("\"score: {score}\""), "(interp \"score: \" {score})");
    assert_eq!(eshape("\"{a + 1} and {b * 2}\""), "(interp {(+ a 1)} \" and \" {(* b 2)})");
    assert_eq!(eshape("\"{a}{b}\""), "(interp {a} {b})");
    assert_eq!(eshape("\"plain\""), "\"plain\"");

    let e = expr("\"x={a.b(1)}\"");
    match e.kind {
        ExprKind::InterpString(parts) => {
            assert_eq!(parts.len(), 2);
            assert_eq!(parts[0], InterpPart::Literal("x=".into()));
            match &parts[1] {
                InterpPart::Expr(expr) => assert_eq!(shape(expr), "(call (get a b) 1)"),
                other => panic!("expected expression part, found: {:?}", other),
            }
        }
        other => panic!("expected InterpString, found: {:?}", other),
    }
}

#[test]
fn interpolation_supports_nested_strings_and_tables() {
    assert_eq!(
        eshape("\"a {\"b {c}\"} d\""),
        "(interp \"a \" {(interp \"b \" {c})} \" d\")"
    );
    assert_eq!(
        eshape("\"t={ [name = \"x\"] }\""),
        "(interp \"t=\" {[(named \"name\" \"x\")]})"
    );
    assert_eq!(eshape("\"\\{not\\} {x}\""), "(interp \"{not} \" {x})");
}

#[test]
fn interpolation_errors_are_syntax_errors_with_positions() {
    let e = assert_syntax_err("\"a {} b\"");
    assert!(e.message.contains("Empty interpolation"), "message: {}", e.message);
    assert_eq!((e.line, e.col), (Some(1), Some(4)));

    let e = assert_syntax_err("var x = 0\nvar s = \"v: {1 + @}\"");
    assert_eq!(e.kind, ErrorKind::SyntaxError);
    assert_eq!((e.line, e.col), (Some(2), Some(18)), "message: {}", e.message);

    let e = assert_syntax_err("var x = 0\nvar s = \"{1 2}\"");
    assert_eq!(e.kind, ErrorKind::SyntaxError);
    assert!(
        e.message.contains("string interpolation"),
        "message: {}",
        e.message
    );
    assert_eq!((e.line, e.col), (Some(2), Some(13)), "message: {}", e.message);

    // Errors inside a nested interpolation inside a nested string keep real positions.
    let e = assert_syntax_err("var x = 0\nvar s = \"out {\"in {1 +}\"} end\"");
    assert_eq!(e.kind, ErrorKind::SyntaxError);
    assert!(e.line.is_some(), "line missing: {}", e);
}
