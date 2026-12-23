//! `lull` parser: produces an AST from a token stream (SPEC §2-§12).
//!
//! Recursive-descent + Pratt-like precedence climbing. All errors
//! return `LullError` (mostly `SyntaxError`, `TempError` for `temp.*`).

use crate::ast::*;
use crate::error::{ErrorKind, LullError};
use crate::token::{StringPart, Token, TokenKind};

/// Parses the expression source embedded in a `{...}` string interpolation.
/// The token positions are shifted to the interpolation's real location.
fn parse_interpolation_expr(source: &str, line: u32, col: u32) -> Result<Expr, LullError> {
    let mut toks = match crate::lexer::lex(source, "<interpolation>") {
        Ok(t) => t,
        Err(mut e) => {
            if let Some(l) = e.line {
                if l == 1 {
                    if let Some(c) = e.col {
                        e.col = Some(col + c - 1);
                    }
                }
                e.line = Some(line + l - 1);
            }
            return Err(e);
        }
    };
    fn shift_pos(p_line: &mut u32, p_col: &mut u32, line: u32, col: u32) {
        if *p_line == 1 {
            *p_col = col + *p_col - 1;
            *p_line = line;
        } else {
            *p_line = line + *p_line - 1;
        }
    }
    for t in toks.iter_mut() {
        shift_pos(&mut t.line, &mut t.col, line, col);
        if let TokenKind::InterpString(parts) = &mut t.kind {
            for part in parts.iter_mut() {
                if let StringPart::Expr {
                    line: ref mut pl,
                    col: ref mut pc,
                    ..
                } = part
                {
                    shift_pos(pl, pc, line, col);
                }
            }
        }
    }
    let mut p = Parser {
        toks: &toks,
        pos: 0,
        ctx: Vec::new(),
    };
    let expr = p.parse_expr()?;
    if !p.is(&TokenKind::Eof) {
        return p.err("unexpected token in string interpolation");
    }
    Ok(expr)
}

/// Turns the token stream into an AST. `tokens` must end with `TokenKind::Eof`
/// (the lexer output guarantees this).
pub fn parse(_source_name: &str, tokens: &[Token]) -> Result<Program, LullError> {
    let mut p = Parser {
        toks: tokens,
        pos: 0,
        ctx: Vec::new(),
    };
    p.parse_program()
}

/// `break` / `continue` context tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Loop,
    Switch,
}

struct Parser<'a> {
    toks: &'a [Token],
    pos: usize,
    ctx: Vec<Ctx>,
}

impl<'a> Parser<'a> {
    // ------------------------------------------------------------------
    // Token helpers
    // ------------------------------------------------------------------

    fn last_idx(&self) -> usize {
        self.toks.len().saturating_sub(1)
    }

    fn peek(&self) -> &Token {
        &self.toks[self.pos.min(self.last_idx())]
    }

    fn peek_at(&self, k: usize) -> &Token {
        &self.toks[(self.pos + k).min(self.last_idx())]
    }

    fn peek_kind(&self) -> &TokenKind {
        &self.peek().kind
    }

    fn peek_kind_at(&self, k: usize) -> &TokenKind {
        &self.peek_at(k).kind
    }

    fn advance(&mut self) -> Token {
        let t = self.peek().clone();
        if self.pos < self.last_idx() {
            self.pos += 1;
        }
        t
    }

    fn is(&self, kind: &TokenKind) -> bool {
        self.peek().kind.same_variant(kind)
    }

    fn is_at(&self, k: usize, kind: &TokenKind) -> bool {
        self.peek_kind_at(k).same_variant(kind)
    }

    fn eat(&mut self, kind: &TokenKind) -> bool {
        if self.is(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, LullError> {
        let t = self.peek();
        Err(LullError::syntax(msg, t.line, t.col))
    }

    fn err_at<T>(&self, tok: &Token, msg: impl Into<String>) -> Result<T, LullError> {
        Err(LullError::syntax(msg, tok.line, tok.col))
    }

    fn found(&self) -> String {
        self.peek().kind.mnemonic()
    }

    fn expect(&mut self, kind: &TokenKind, what: &str) -> Result<Token, LullError> {
        if self.is(kind) {
            Ok(self.advance())
        } else {
            let found = self.found();
            self.err(format!("{} expected, found: {}", what, found))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Token), LullError> {
        if let TokenKind::Ident(name) = self.peek_kind().clone() {
            let tok = self.advance();
            Ok((name, tok))
        } else {
            let found = self.found();
            self.err(format!("{} expected, found: {}", what, found))
        }
    }

    // ------------------------------------------------------------------
    // Program / block / statement
    // ------------------------------------------------------------------

    fn parse_program(&mut self) -> Result<Program, LullError> {
        let mut items = Vec::new();
        while !self.is(&TokenKind::Eof) {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            items.push(self.parse_stmt()?);
            // Optional semicolon.
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok(Program { items })
    }

    /// `{ ... }` control block (block body is required).
    fn parse_block(&mut self) -> Result<Block, LullError> {
        self.expect(&TokenKind::LBrace, "'{'")?;
        self.parse_block_after_lbrace()
    }

    fn parse_block_after_lbrace(&mut self) -> Result<Block, LullError> {
        let mut stmts = Vec::new();
        loop {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            if self.is(&TokenKind::RBrace) {
                self.advance();
                break;
            }
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated block: expected '}'");
            }
            stmts.push(self.parse_stmt()?);
            // Optional `;`
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok(stmts)
    }

    /// Optional `then` / `do` keyword.
    fn eat_optional_kw(&mut self, kind: &TokenKind) {
        if self.is(kind) {
            self.advance();
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, LullError> {
        let start = self.peek().clone();
        let line = start.line;
        let col = start.col;

        // Visibility-prefixed declarations: `local/private/global/public var|val|function`
        if matches!(
            self.peek_kind(),
            TokenKind::Local | TokenKind::Private | TokenKind::Global | TokenKind::Public
        ) {
            let vis = self.parse_visibility_alias();
            return self.parse_after_visibility(vis, line, col);
        }

        match self.peek_kind() {
            TokenKind::Temp => {
                // Is it a `temp(...)` declaration or a `temp.*(...)` expression?
                if self.is_at(1, &TokenKind::Dot) {
                    self.parse_expr_statement()
                } else if self.is_at(1, &TokenKind::LParen) {
                    self.parse_temp_decl()
                } else {
                    self.err("'temp' can only be used as a temp(r,w) declaration or temp.left/set/reset/add/lock")
                }
            }
            TokenKind::Var | TokenKind::Val => {
                self.parse_after_visibility(Visibility::Local, line, col)
            }
            TokenKind::Function => {
                if self.is_at(1, &TokenKind::LParen) {
                    // `function(...) { ... }` anonymous function in expression position.
                    self.parse_expr_statement()
                } else {
                    let vis = Visibility::default_visibility();
                    self.parse_after_visibility(vis, line, col)
                }
            }
            TokenKind::If => self.parse_if(),
            TokenKind::While => self.parse_while(),
            TokenKind::For => self.parse_for(),
            TokenKind::Loop => self.parse_loop(),
            TokenKind::Repeat => self.parse_repeat(),
            TokenKind::Switch => self.parse_switch(),
            TokenKind::Break => {
                self.advance();
                let target = if !self.peek().newline_before {
                    match self.peek_kind() {
                        TokenKind::Loop => {
                            self.advance();
                            Some(BreakTarget::Loop)
                        }
                        TokenKind::Switch => {
                            self.advance();
                            Some(BreakTarget::Switch)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                self.check_no_trailing_stmt_expr()?;
                let valid = match target {
                    Some(BreakTarget::Loop) => self.ctx.iter().any(|c| matches!(c, Ctx::Loop)),
                    Some(BreakTarget::Switch) => self.ctx.iter().any(|c| matches!(c, Ctx::Switch)),
                    None => self.ctx.iter().any(|c| matches!(c, Ctx::Loop | Ctx::Switch)),
                };
                if !valid {
                    let msg = match target {
                        Some(BreakTarget::Loop) => "'break loop' can only be used inside a loop",
                        Some(BreakTarget::Switch) => {
                            "'break switch' can only be used inside a switch"
                        }
                        None => "'break' can only be used inside a loop or switch",
                    };
                    return Err(LullError::syntax(msg, line, col));
                }
                Ok(Stmt::new(StmtKind::Break(target), line, col))
            }
            TokenKind::Continue => {
                self.advance();
                self.check_no_trailing_stmt_expr()?;
                if !self.ctx.iter().any(|c| matches!(c, Ctx::Loop)) {
                    return Err(LullError::syntax(
                        "'continue' can only be used inside a loop",
                        line,
                        col,
                    ));
                }
                Ok(Stmt::new(StmtKind::Continue, line, col))
            }
            TokenKind::Return => {
                self.advance();
                // `return` may carry a value; `{ ... }` is in expression position (closure).
                // No value: end of line, `}`, `;`, or end of file.
                let value = if self.is(&TokenKind::RBrace)
                    || self.is(&TokenKind::Eof)
                    || self.is(&TokenKind::Semicolon)
                    || self.peek().newline_before
                {
                    None
                } else {
                    Some(self.parse_expr()?)
                };
                Ok(Stmt::new(StmtKind::Return(value), line, col))
            }
            TokenKind::Try => self.parse_try(),
            _ => self.parse_expr_statement(),
        }
    }

    /// There must be no expression on the same line after `break` / `continue`.
    fn check_no_trailing_stmt_expr(&self) -> Result<(), LullError> {
        let t = self.peek();
        if t.newline_before
            || matches!(
                t.kind,
                TokenKind::RBrace | TokenKind::Semicolon | TokenKind::Eof
            )
        {
            return Ok(());
        }
        // Another token appears on the same line after `break`/`continue`.
        Err(LullError::syntax(
            "no expression is allowed on the same line after 'break'/'continue'",
            t.line,
            t.col,
        ))
    }

    fn parse_expr_statement(&mut self) -> Result<Stmt, LullError> {
        let start = self.peek().clone();
        let (line, col) = (start.line, start.col);
        let expr = self.parse_expr()?;

        // Assignment: `target = / += / -= / *= / /= / %= / ^= value`
        if let Some(op) = self.peek_assign_op() {
            self.advance();
            self.check_assign_target(&expr)?;
            let value = self.parse_expr()?;
            return Ok(Stmt::new(
                StmtKind::Assign {
                    target: expr,
                    op,
                    value,
                },
                line,
                col,
            ));
        }

        // Update: `target++` / `target--`
        if self.is(&TokenKind::PlusPlus) || self.is(&TokenKind::MinusMinus) {
            let inc = self.is(&TokenKind::PlusPlus);
            self.advance();
            self.check_assign_target(&expr)?;
            // Update is a statement; no expression may follow on the same line.
            let after = self.peek();
            if !after.newline_before
                && !matches!(
                    after.kind,
                    TokenKind::RBrace | TokenKind::Semicolon | TokenKind::Eof
                )
            {
                return Err(LullError::syntax(
                    format!(
                        "unexpected token after '{}': {}",
                        if inc { "++" } else { "--" },
                        after.kind.mnemonic()
                    ),
                    after.line,
                    after.col,
                ));
            }
            return Ok(Stmt::new(StmtKind::Update { target: expr, inc }, line, col));
        }

        Ok(Stmt::new(StmtKind::Expr(expr), line, col))
    }

    fn peek_assign_op(&self) -> Option<AssignOp> {
        match self.peek_kind() {
            TokenKind::Eq => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::Add),
            TokenKind::MinusEq => Some(AssignOp::Sub),
            TokenKind::StarEq => Some(AssignOp::Mul),
            TokenKind::SlashEq => Some(AssignOp::Div),
            TokenKind::PercentEq => Some(AssignOp::Mod),
            TokenKind::CaretEq => Some(AssignOp::Pow),
            _ => None,
        }
    }

    fn check_assign_target(&self, target: &Expr) -> Result<(), LullError> {
        match &target.kind {
            ExprKind::Ident(_) | ExprKind::GetMember { .. } | ExprKind::GetIndex { .. } => Ok(()),
            _ => Err(LullError::syntax(
                "Invalid assignment target: only a variable, .member or .(key) can be assigned",
                target.line,
                target.col,
            )),
        }
    }

    /// `local`/`private`/`global`/`public` -> `Visibility`.
    fn parse_visibility_alias(&mut self) -> Visibility {
        let tok = self.advance();
        match tok.kind {
            TokenKind::Local | TokenKind::Private => Visibility::Private,
            TokenKind::Global | TokenKind::Public => Visibility::Public,
            _ => unreachable!("parse_visibility_alias is only called with a visibility token"),
        }
    }

    /// After visibility: a `var`/`val` declaration or a `function` declaration.
    fn parse_after_visibility(
        &mut self,
        vis: Visibility,
        line: u32,
        col: u32,
    ) -> Result<Stmt, LullError> {
        match self.peek_kind() {
            TokenKind::Var => {
                let stmt = self.parse_var_decl(vis, None)?;
                Ok(Stmt::new(stmt, line, col))
            }
            TokenKind::Val => {
                let stmt = self.parse_var_decl(vis, None)?;
                Ok(Stmt::new(stmt, line, col))
            }
            TokenKind::Function => {
                let decl = self.parse_fn_decl(vis)?;
                Ok(Stmt::new(StmtKind::Function(decl), line, col))
            }
            _ => {
                let found = self.found();
                self.err(format!(
                    "'var', 'val' or 'function' expected, found: {}",
                    found
                ))
            }
        }
    }

    /// `temp(r, w)` declaration: `temp(...) [vis] var|val name[: T] = expr`.
    fn parse_temp_decl(&mut self) -> Result<Stmt, LullError> {
        let start = self.advance(); // temp
        let (line, col) = (start.line, start.col);
        let quota = self.parse_temp_quota()?;

        let vis = if matches!(
            self.peek_kind(),
            TokenKind::Local | TokenKind::Private | TokenKind::Global | TokenKind::Public
        ) {
            self.parse_visibility_alias()
        } else {
            Visibility::default_visibility()
        };

        let mutability = match self.peek_kind() {
            TokenKind::Var => {
                self.advance();
                Mutability::Var
            }
            TokenKind::Val => {
                self.advance();
                Mutability::Val
            }
            _ => {
                let found = self.found();
                return self.err(format!(
                    "expected 'var' or 'val' after temp declaration, found: {}",
                    found
                ));
            }
        };

        // S-2/SPEC §5: with `val`, the write quota can only be 0 (not `_`).
        if mutability == Mutability::Val {
            match quota.write {
                Some(0) => {}
                _ => {
                    return Err(LullError::syntax(
                        "temp(...) val requires a write quota of 0",
                        line,
                        col,
                    ));
                }
            }
        }

        let (name, _name_tok) = self.expect_ident("variable name")?;
        let ty = self.parse_optional_type()?;
        self.expect(&TokenKind::Eq, "'='")?;
        let init = self.parse_expr()?;
        Ok(Stmt::new(
            StmtKind::VarDecl {
                visibility: vis,
                mutability,
                temp: Some(quota),
                name,
                ty,
                init: Some(init),
            },
            line,
            col,
        ))
    }

    /// `( read , write )` — each is `_` or a non-negative integer literal.
    fn parse_temp_quota(&mut self) -> Result<TempQuota, LullError> {
        self.expect(&TokenKind::LParen, "'('")?;
        let read = self.parse_quota_value("temp read quota")?;
        self.expect(&TokenKind::Comma, "','")?;
        let write = self.parse_quota_value("temp write quota")?;
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(TempQuota { read, write })
    }

    fn parse_quota_value(&mut self, what: &str) -> Result<Option<u32>, LullError> {
        let tok = self.peek().clone();
        match &tok.kind {
            TokenKind::Ident(s) if s == "_" => {
                self.advance();
                Ok(None)
            }
            TokenKind::Number(n) => {
                let v = number_to_u32(*n).ok_or_else(|| {
                    LullError::syntax(
                        format!(
                            "{} must be a non-negative integer or '_', found: {}",
                            what, n
                        ),
                        tok.line,
                        tok.col,
                    )
                })?;
                self.advance();
                Ok(Some(v))
            }
            _ => {
                let found = tok.kind.mnemonic();
                self.err(format!(
                    "{} must be a non-negative integer or '_', found: {}",
                    what, found
                ))
            }
        }
    }

    /// `var`/`val` declaration (current token is `var` or `val`).
    fn parse_var_decl(
        &mut self,
        visibility: Visibility,
        temp: Option<TempQuota>,
    ) -> Result<StmtKind, LullError> {
        let kw = self.advance();
        let mutability = if matches!(kw.kind, TokenKind::Val) {
            Mutability::Val
        } else {
            Mutability::Var
        };
        let (name, _name_tok) = self.expect_ident("variable name")?;
        // Single-name rule: `var a, b = ...` is forbidden.
        if self.is(&TokenKind::Comma) {
            return self.err("A declaration can have only one variable name");
        }
        let ty = self.parse_optional_type()?;
        self.expect(&TokenKind::Eq, "'=' (variable initializer is required)")?;
        let init = self.parse_expr()?;

        // A trailing comma such as `val x = 1, 5` is forbidden.
        if self.is(&TokenKind::Comma) {
            let t = self.peek().clone();
            return self.err_at(
                &t,
                "A comma cannot be used in a declaration; one name and one initializer expression are required",
            );
        }

        Ok(StmtKind::VarDecl {
            visibility,
            mutability,
            temp,
            name,
            ty,
            init: Some(init),
        })
    }

    fn parse_optional_type(&mut self) -> Result<Option<TypeRef>, LullError> {
        if !self.eat(&TokenKind::Colon) {
            return Ok(None);
        }
        self.parse_type_name().map(Some)
    }

    fn parse_type_name(&mut self) -> Result<TypeRef, LullError> {
        let tok = self.peek().clone();
        match &tok.kind {
            TokenKind::Ident(name) => {
                // Built-in names map to `Builtin`; any other identifier is a
                // user-defined class annotation checked at runtime.
                let ty = TypeRef::from_name(name);
                self.advance();
                Ok(ty)
            }
            _ => {
                let found = tok.kind.mnemonic();
                self.err_at(&tok, format!("Type name expected, found: {}", found))
            }
        }
    }

    /// Named function: `function Name(params)[: Ret] { ... }`.
    fn parse_fn_decl(&mut self, visibility: Visibility) -> Result<FnDecl, LullError> {
        self.expect(&TokenKind::Function, "'function'")?;
        let (name, _name_tok) = self.expect_ident("function name")?;
        let (params, return_type) = self.parse_fn_signature_and_body_header()?;
        let body = self.parse_fn_body()?;
        Ok(FnDecl {
            visibility,
            name,
            params,
            return_type,
            body,
        })
    }

    /// Parses the `(params)[: Ret]` part (before the body `{`).
    fn parse_fn_signature_and_body_header(
        &mut self,
    ) -> Result<(Vec<Param>, Option<TypeRef>), LullError> {
        let params = self.parse_params()?;
        let return_type = self.parse_optional_type()?;
        Ok((params, return_type))
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, LullError> {
        self.expect(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        while !self.is(&TokenKind::RParen) {
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated parameter list: expected ')'");
            }
            let (name, _tok) = self.expect_ident("parameter name")?;
            // Duplicate parameter names are not a parser error (left to runtime/compiler).
            let ty = self.parse_optional_type()?;
            let default = if self.eat(&TokenKind::Eq) {
                Some(self.parse_expr()?)
            } else {
                None
            };
            params.push(Param { name, ty, default });
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            // Trailing comma
            if self.is(&TokenKind::RParen) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(params)
    }

    /// Function body: the context stack is reset (`break`/`continue` does not leak out).
    fn parse_fn_body(&mut self) -> Result<Block, LullError> {
        let saved = std::mem::take(&mut self.ctx);
        let res = self.parse_block();
        self.ctx = saved;
        res
    }

    fn parse_if(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // if
        let (line, col) = (kw.line, kw.col);
        let cond = self.parse_expr()?;
        self.eat_optional_kw(&TokenKind::Then);
        let then_block = self.parse_block()?;
        let mut elifs = Vec::new();
        while self.is(&TokenKind::Elseif) {
            self.advance();
            let c = self.parse_expr()?;
            self.eat_optional_kw(&TokenKind::Then);
            let b = self.parse_block()?;
            elifs.push((c, b));
        }
        let else_block = if self.is(&TokenKind::Else) {
            self.advance();
            Some(self.parse_block()?)
        } else {
            None
        };
        Ok(Stmt::new(
            StmtKind::If {
                cond,
                then_block,
                elifs,
                else_block,
            },
            line,
            col,
        ))
    }

    fn parse_while(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // while
        let (line, col) = (kw.line, kw.col);
        let cond = self.parse_expr()?;
        self.eat_optional_kw(&TokenKind::Do);
        let body = self.parse_loop_body()?;
        Ok(Stmt::new(StmtKind::While { cond, body }, line, col))
    }

    fn parse_loop(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // loop
        let (line, col) = (kw.line, kw.col);
        let delay = if self.eat(&TokenKind::LParen) {
            let e = self.parse_expr()?;
            self.expect(&TokenKind::RParen, "')'")?;
            Some(e)
        } else {
            None
        };
        let body = self.parse_loop_body()?;
        Ok(Stmt::new(StmtKind::Loop { delay, body }, line, col))
    }

    fn parse_repeat(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // repeat
        let (line, col) = (kw.line, kw.col);
        let body = self.parse_loop_body()?;
        self.expect(&TokenKind::Until, "'until'")?;
        let until = self.parse_expr()?;
        Ok(Stmt::new(StmtKind::Repeat { body, until }, line, col))
    }

    /// Loop body: `Loop` is pushed onto the context stack.
    fn parse_loop_body(&mut self) -> Result<Block, LullError> {
        self.ctx.push(Ctx::Loop);
        let res = self.parse_block();
        self.ctx.pop();
        res
    }

    fn parse_for(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // for
        let (line, col) = (kw.line, kw.col);
        let (first, _first_tok) = self.expect_ident("loop variable")?;

        // `for k, v in pairs(tbl)` (ForIn) or `for i [: T] = init, cond, step` (ForC)?
        if self.eat(&TokenKind::Comma) {
            let (value, _value_tok) = self.expect_ident("value variable")?;
            self.expect(&TokenKind::In, "'in'")?;
            let iterable = self.parse_for_in_iterable()?;
            self.eat_optional_kw(&TokenKind::Do);
            let body = self.parse_loop_body()?;
            return Ok(Stmt::new(
                StmtKind::ForIn {
                    key: first,
                    value,
                    iterable,
                    body,
                },
                line,
                col,
            ));
        }

        if self.is(&TokenKind::In) {
            return self.err(
                "The for-in form must be 'for key, value in pairs(table)'",
            );
        }

        let ty = self.parse_optional_type()?;
        self.expect(&TokenKind::Eq, "'='")?;
        let init = self.parse_expr()?;
        self.expect(&TokenKind::Comma, "',' (after for initializer)")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Comma, "',' (after for condition)")?;
        let step = self.parse_for_step()?;
        self.eat_optional_kw(&TokenKind::Do);
        let body = self.parse_loop_body()?;
        Ok(Stmt::new(
            StmtKind::ForC {
                var: first,
                ty,
                init,
                cond,
                step: Box::new(step),
                body,
            },
            line,
            col,
        ))
    }

    /// Only `pairs(expr)` is accepted after `in`.
    fn parse_for_in_iterable(&mut self) -> Result<Expr, LullError> {
        let tok = self.peek().clone();
        let is_pairs = matches!(&tok.kind, TokenKind::Ident(name) if name == "pairs");
        if !is_pairs {
            return self.err_at(
                &tok,
                "for-in only supports the 'pairs(table)' form",
            );
        }
        let (name, name_tok) = self.expect_ident("'pairs'")?;
        if !self.is(&TokenKind::LParen) || self.peek().newline_before {
            return self.err("'pairs' must be called immediately with '('");
        }
        self.advance(); // (
        let arg = self.parse_expr()?;
        if self.is(&TokenKind::Comma) {
            return self.err("pairs() takes exactly one argument");
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(Expr::new(
            ExprKind::Call {
                callee: Box::new(Expr::new(ExprKind::Ident(name), name_tok.line, name_tok.col)),
                args: vec![arg],
            },
            tok.line,
            tok.col,
        ))
    }

    /// `for` step statement: `Update` / `Assign` / `Expr` stmt.
    fn parse_for_step(&mut self) -> Result<Stmt, LullError> {
        let start = self.peek().clone();
        let (line, col) = (start.line, start.col);
        let expr = self.parse_expr()?;
        if let Some(op) = self.peek_assign_op() {
            self.advance();
            self.check_assign_target(&expr)?;
            let value = self.parse_expr()?;
            return Ok(Stmt::new(
                StmtKind::Assign {
                    target: expr,
                    op,
                    value,
                },
                line,
                col,
            ));
        }
        if self.is(&TokenKind::PlusPlus) || self.is(&TokenKind::MinusMinus) {
            let inc = self.is(&TokenKind::PlusPlus);
            self.advance();
            self.check_assign_target(&expr)?;
            return Ok(Stmt::new(StmtKind::Update { target: expr, inc }, line, col));
        }
        Ok(Stmt::new(StmtKind::Expr(expr), line, col))
    }

    fn parse_switch(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // switch
        let (line, col) = (kw.line, kw.col);
        // `switch { ... }` => condition mode; `switch expr { ... }` => value mode.
        let subject = if self.is(&TokenKind::LBrace) {
            None
        } else {
            Some(self.parse_expr()?)
        };
        self.expect(&TokenKind::LBrace, "'{'")?;

        self.ctx.push(Ctx::Switch);
        let res = self.parse_switch_body(subject.is_some());
        self.ctx.pop();
        let (cases, default) = res?;

        Ok(Stmt::new(
            StmtKind::Switch {
                subject,
                cases,
                default,
            },
            line,
            col,
        ))
    }

    fn parse_switch_body(
        &mut self,
        value_mode: bool,
    ) -> Result<(Vec<SwitchCase>, Option<Block>), LullError> {
        let mut cases = Vec::new();
        let mut default: Option<Block> = None;
        loop {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            if self.is(&TokenKind::RBrace) {
                self.advance();
                break;
            }
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated switch block: expected '}'");
            }
            match self.peek_kind() {
                TokenKind::Case => {
                    if default.is_some() {
                        return self.err("'case' cannot come after the 'default' branch");
                    }
                    let case_kw = self.advance();
                    let tests = self.parse_case_tests(value_mode)?;
                    let body = self.parse_block()?;
                    cases.push(SwitchCase {
                        tests,
                        body,
                        line: case_kw.line,
                        col: case_kw.col,
                    });
                }
                TokenKind::Default => {
                    if default.is_some() {
                        return self.err("a switch can have only one 'default'");
                    }
                    self.advance();
                    let body = self.parse_block()?;
                    default = Some(body);
                }
                _ => {
                    let found = self.found();
                    return self.err(format!(
                        "a switch body can contain only 'case' or 'default', found: {}",
                        found
                    ));
                }
            }
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok((cases, default))
    }

    /// Tests after `case`. In condition mode a single full expression; in value mode
    /// comma-separated `Eq` / `Rel` tests.
    fn parse_case_tests(&mut self, value_mode: bool) -> Result<Vec<CaseTest>, LullError> {
        if !value_mode {
            if self.is(&TokenKind::EqEq) {
                return self.err(
                    "drop '==' after 'case' in a condition-mode switch (write 'case expr')",
                );
            }
            let e = self.parse_expr()?;
            return Ok(vec![CaseTest::Expr(e)]);
        }
        let mut tests = Vec::new();
        loop {
            let rel = match self.peek_kind() {
                TokenKind::Lt => Some(RelOp::Lt),
                TokenKind::Le => Some(RelOp::Le),
                TokenKind::Gt => Some(RelOp::Gt),
                TokenKind::Ge => Some(RelOp::Ge),
                _ => None,
            };
            if let Some(op) = rel {
                self.advance();
                let e = self.parse_expr()?;
                tests.push(CaseTest::Rel(op, e));
            } else {
                // `case == expr` is accepted as a spelling of `case expr`.
                self.eat(&TokenKind::EqEq);
                let e = self.parse_expr()?;
                tests.push(CaseTest::Eq(e));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            if self.is(&TokenKind::LBrace) {
                return self.err("expected a test expression after the comma following 'case'");
            }
        }
        Ok(tests)
    }

    fn parse_try(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // try
        let (line, col) = (kw.line, kw.col);
        let mut body = Some(self.parse_block()?);
        let mut clauses: Vec<(String, Option<String>, Block)> = Vec::new();
        while self.is(&TokenKind::Catch) {
            self.advance(); // catch
            let (catch_name, _catch_tok) = self.expect_ident("catch error variable name")?;
            let catch_kind = if self.eat(&TokenKind::Colon) {
                let (kind, _kind_tok) = self.expect_ident("error kind name")?;
                Some(kind)
            } else {
                None
            };
            let catch_body = self.parse_block()?;
            clauses.push((catch_name, catch_kind, catch_body));
        }
        if clauses.is_empty() {
            return self.err("expected 'catch' after try block");
        }
        // Chained catches compile to nested try statements: the first clause is
        // the innermost handler, and a typed clause rethrows on a kind mismatch
        // so the following (outer) clause gets a chance to match.
        let mut clauses = clauses.into_iter();
        let (catch_name, catch_kind, catch_body) = clauses.next().expect("at least one catch clause");
        let mut current = Stmt::new(
            StmtKind::Try {
                body: body.take().expect("try body"),
                catch_name,
                catch_kind,
                catch_body,
            },
            line,
            col,
        );
        for (catch_name, catch_kind, catch_body) in clauses {
            current = Stmt::new(
                StmtKind::Try {
                    body: vec![current],
                    catch_name,
                    catch_kind,
                    catch_body,
                },
                line,
                col,
            );
        }
        Ok(current)
    }

    // ------------------------------------------------------------------
    // Expressions (precedence order in SPEC §7)
    // ------------------------------------------------------------------

    fn parse_expr(&mut self) -> Result<Expr, LullError> {
        self.parse_ternary()
    }

    fn bin(&self, op: BinOp, left: Expr, right: Expr) -> Expr {
        let (line, col) = (left.line, left.col);
        Expr::new(
            ExprKind::Binary(op, Box::new(left), Box::new(right)),
            line,
            col,
        )
    }

    fn parse_ternary(&mut self) -> Result<Expr, LullError> {
        let cond = self.parse_or()?;
        if self.is(&TokenKind::Question) {
            self.advance();
            let (line, col) = (cond.line, cond.col);
            let then_expr = self.parse_expr()?;
            self.expect(&TokenKind::Colon, "':' (ternary)")?;
            let else_expr = self.parse_expr()?;
            return Ok(Expr::new(
                ExprKind::Ternary {
                    cond: Box::new(cond),
                    then_expr: Box::new(then_expr),
                    else_expr: Box::new(else_expr),
                },
                line,
                col,
            ));
        }
        Ok(cond)
    }

    fn parse_or(&mut self) -> Result<Expr, LullError> {
        let mut left = self.parse_and()?;
        while self.eat(&TokenKind::Or) {
            let right = self.parse_and()?;
            left = self.bin(BinOp::Or, left, right);
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> Result<Expr, LullError> {
        let mut left = self.parse_equality()?;
        while self.eat(&TokenKind::And) {
            let right = self.parse_equality()?;
            left = self.bin(BinOp::And, left, right);
        }
        Ok(left)
    }

    fn parse_equality(&mut self) -> Result<Expr, LullError> {
        let mut left = self.parse_comparison()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::EqEq => BinOp::Eq,
                TokenKind::Ne => BinOp::Ne,
                _ => break,
            };
            self.advance();
            let right = self.parse_comparison()?;
            left = self.bin(op, left, right);
        }
        Ok(left)
    }

    fn parse_comparison(&mut self) -> Result<Expr, LullError> {
        let mut left = self.parse_additive()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Lt => BinOp::Lt,
                TokenKind::Le => BinOp::Le,
                TokenKind::Gt => BinOp::Gt,
                TokenKind::Ge => BinOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_additive()?;
            left = self.bin(op, left, right);
        }
        Ok(left)
    }

    fn parse_additive(&mut self) -> Result<Expr, LullError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Plus => BinOp::Add,
                TokenKind::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_multiplicative()?;
            left = self.bin(op, left, right);
        }
        Ok(left)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, LullError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_kind() {
                TokenKind::Star => BinOp::Mul,
                TokenKind::Slash => BinOp::Div,
                TokenKind::Percent => BinOp::Mod,
                _ => break,
            };
            self.advance();
            let right = self.parse_unary()?;
            left = self.bin(op, left, right);
        }
        Ok(left)
    }

    /// Unary `-` and `not`: lower precedence than `^` (`-2^2 == -(2^2)`).
    fn parse_unary(&mut self) -> Result<Expr, LullError> {
        match self.peek_kind() {
            TokenKind::Minus => {
                let tok = self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr::new(
                    ExprKind::Unary(UnOp::Neg, Box::new(operand)),
                    tok.line,
                    tok.col,
                ))
            }
            TokenKind::Not => {
                let tok = self.advance();
                let operand = self.parse_unary()?;
                Ok(Expr::new(
                    ExprKind::Unary(UnOp::Not, Box::new(operand)),
                    tok.line,
                    tok.col,
                ))
            }
            _ => self.parse_power(),
        }
    }

    /// `^` is right-associative: `2^3^2 == 2^(3^2)`; the right operand accepts unary (`2^-3`).
    fn parse_power(&mut self) -> Result<Expr, LullError> {
        let left = self.parse_postfix()?;
        if self.is(&TokenKind::Caret) {
            self.advance();
            let right = self.parse_unary()?;
            return Ok(self.bin(BinOp::Pow, left, right));
        }
        Ok(left)
    }

    /// Postfix chain: `.ident`, `.(expr)`, `(args)` on the same line.
    fn parse_postfix(&mut self) -> Result<Expr, LullError> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.is(&TokenKind::Dot) {
                // `.` may continue after the end of a line.
                self.advance();
                let next = self.peek().clone();
                match &next.kind {
                    TokenKind::LParen => {
                        self.advance();
                        let key = self.parse_expr()?;
                        self.expect(&TokenKind::RParen, "')'")?;
                        let (line, col) = (expr.line, expr.col);
                        expr = Expr::new(
                            ExprKind::GetIndex {
                                object: Box::new(expr),
                                key: Box::new(key),
                            },
                            line,
                            col,
                        );
                    }
                    TokenKind::Ident(name) => {
                        let name = name.clone();
                        self.advance();
                        let (line, col) = (expr.line, expr.col);
                        expr = Expr::new(
                            ExprKind::GetMember {
                                object: Box::new(expr),
                                name,
                            },
                            line,
                            col,
                        );
                    }
                    TokenKind::Number(n) => {
                        return self.err_at(
                            &next,
                            format!("Use parentheses for a number key: .({})", n),
                        );
                    }
                    _ => {
                        return self.err_at(
                            &next,
                            format!(
                                "expected a name or (expression) after '.', found: {}",
                                next.kind.mnemonic()
                            ),
                        );
                    }
                }
                continue;
            }

            if self.is(&TokenKind::LParen) {
                // Same-line call rule: `f\n(1)` is not a call.
                if self.peek().newline_before {
                    break;
                }
                self.advance();
                let args = self.parse_call_args()?;
                let (line, col) = (expr.line, expr.col);
                expr = Expr::new(
                    ExprKind::Call {
                        callee: Box::new(expr),
                        args,
                    },
                    line,
                    col,
                );
                continue;
            }

            if self.is(&TokenKind::LBracket) && !self.peek().newline_before {
                return self.err("in lull, access uses .() not []");
            }
            break;
        }
        Ok(expr)
    }

    /// Call arguments (opening `(` consumed, closing `)` expected).
    fn parse_call_args(&mut self) -> Result<Vec<Expr>, LullError> {
        let mut args = Vec::new();
        while !self.is(&TokenKind::RParen) {
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated call: expected ')'");
            }
            args.push(self.parse_expr()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            if self.is(&TokenKind::RParen) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;
        Ok(args)
    }

    fn parse_primary(&mut self) -> Result<Expr, LullError> {
        let tok = self.peek().clone();
        match tok.kind.clone() {
            TokenKind::Number(n) => {
                self.advance();
                Ok(Expr::new(ExprKind::Number(n), tok.line, tok.col))
            }
            TokenKind::String(s) => {
                self.advance();
                Ok(Expr::new(ExprKind::String(s), tok.line, tok.col))
            }
            TokenKind::InterpString(parts) => {
                let parts = parts.clone();
                self.advance();
                let mut out = Vec::with_capacity(parts.len());
                for part in parts {
                    match part {
                        StringPart::Literal(s) => out.push(InterpPart::Literal(s)),
                        StringPart::Expr {
                            source,
                            line,
                            col,
                        } => {
                            let e = parse_interpolation_expr(&source, line, col)?;
                            out.push(InterpPart::Expr(e));
                        }
                    }
                }
                Ok(Expr::new(ExprKind::InterpString(out), tok.line, tok.col))
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr::new(ExprKind::Bool(true), tok.line, tok.col))
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr::new(ExprKind::Bool(false), tok.line, tok.col))
            }
            TokenKind::Nil => {
                self.advance();
                Ok(Expr::new(ExprKind::Nil, tok.line, tok.col))
            }
            TokenKind::Ident(name) => {
                self.advance();
                Ok(Expr::new(ExprKind::Ident(name), tok.line, tok.col))
            }
            TokenKind::LParen => {
                self.advance();
                let e = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'")?;
                Ok(e)
            }
            TokenKind::LBracket => self.parse_table(),
            TokenKind::LBrace => {
                // `{ ... }` in expression position => zero-parameter anonymous function.
                let body = self.parse_fn_body()?;
                Ok(Expr::new(
                    ExprKind::Function {
                        params: Vec::new(),
                        return_type: None,
                        body,
                    },
                    tok.line,
                    tok.col,
                ))
            }
            TokenKind::Function => {
                self.advance();
                let (params, return_type) = self.parse_fn_signature_and_body_header()?;
                let body = self.parse_fn_body()?;
                Ok(Expr::new(
                    ExprKind::Function {
                        params,
                        return_type,
                        body,
                    },
                    tok.line,
                    tok.col,
                ))
            }
            TokenKind::Class => self.parse_class_expr(),
            TokenKind::Import => {
                self.advance();
                self.expect(&TokenKind::LParen, "'(' (import)")?;
                let path = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'")?;
                Ok(Expr::new(
                    ExprKind::Import(Box::new(path)),
                    tok.line,
                    tok.col,
                ))
            }
            TokenKind::Temp => self.parse_temp_op(),
            _ => self.err_at(
                &tok,
                format!("Expression expected, found: {}", tok.kind.mnemonic()),
            ),
        }
    }

    // ------------------------------------------------------------------
    // Table literal
    // ------------------------------------------------------------------

    fn parse_table(&mut self) -> Result<Expr, LullError> {
        let lb = self.advance(); // [
        let mut entries = Vec::new();

        while !self.is(&TokenKind::RBracket) {
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated table literal: expected ']'");
            }
            if self.is(&TokenKind::Colon) {
                return self.err("':' cannot be used inside a table; use '=' for key assignment");
            }

            // `name = expr` / `"name" = expr` => Named
            let named_key: Option<String> = match self.peek_kind() {
                TokenKind::Ident(s) if self.is_at(1, &TokenKind::Eq) => Some(s.clone()),
                TokenKind::String(s) if self.is_at(1, &TokenKind::Eq) => Some(s.clone()),
                _ => None,
            };
            if let Some(key) = named_key {
                self.advance(); // key
                self.advance(); // =
                let value = self.parse_expr()?;
                entries.push(TableEntry::Named { key, value });
            } else if self.is(&TokenKind::LParen) && self.paren_group_followed_by_eq() {
                // `(expr) = expr` => Dynamic
                self.advance(); // (
                let key = self.parse_expr()?;
                self.expect(&TokenKind::RParen, "')'")?;
                self.expect(&TokenKind::Eq, "'=' (dynamic key value)")?;
                let value = self.parse_expr()?;
                entries.push(TableEntry::Dynamic { key, value });
            } else {
                let e = self.parse_expr()?;
                if self.is(&TokenKind::Eq) {
                    return self.err(
                        "Invalid assignment inside a table; use (expression) = value for a dynamic key",
                    );
                }
                if self.is(&TokenKind::Colon) {
                    return self.err(
                        "':' cannot be used inside a table; use '=' for key assignment",
                    );
                }
                entries.push(TableEntry::Positional(e));
            }

            if !self.eat(&TokenKind::Comma) {
                break;
            }
            // trailing comma
            if self.is(&TokenKind::RBracket) {
                break;
            }
        }
        self.expect(&TokenKind::RBracket, "']'")?;
        Ok(Expr::new(
            ExprKind::Table(entries),
            lb.line,
            lb.col,
        ))
    }

    /// Is the `(` group at the current position immediately followed by `=`?
    fn paren_group_followed_by_eq(&self) -> bool {
        let mut depth: i32 = 0;
        let mut k = self.pos;
        while k < self.toks.len() {
            match self.toks[k].kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        return matches!(
                            self.toks.get(k + 1).map(|t| &t.kind),
                            Some(TokenKind::Eq)
                        );
                    }
                }
                TokenKind::Eof => return false,
                _ => {}
            }
            k += 1;
        }
        false
    }

    // ------------------------------------------------------------------
    // temp.* special forms (SPEC §5)
    // ------------------------------------------------------------------

    fn parse_temp_op(&mut self) -> Result<Expr, LullError> {
        let temp_tok = self.advance(); // temp
        if !self.is(&TokenKind::Dot) {
            return self.err_at(
                &temp_tok,
                "'temp' can only be used as a temp(r,w) declaration or temp.left/set/reset/add/lock",
            );
        }
        self.advance(); // .
        let (name, name_tok) = self.expect_ident("temp helper name (left/set/reset/add/lock)")?;
        let op = match name.as_str() {
            "left" => TempOpKind::Left,
            "set" => TempOpKind::Set,
            "reset" => TempOpKind::Reset,
            "add" => TempOpKind::Add,
            "lock" => TempOpKind::Lock,
            other => {
                return self.err_at(
                    &name_tok,
                    format!(
                        "Unknown temp helper: '{}' (left/set/reset/add/lock)",
                        other
                    ),
                );
            }
        };

        if !self.is(&TokenKind::LParen) {
            return self.err("temp helper must be called immediately with '('");
        }
        self.advance(); // (
        let mut args = Vec::new();
        while !self.is(&TokenKind::RParen) {
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated temp call: expected ')'");
            }
            args.push(self.parse_expr()?);
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            if self.is(&TokenKind::RParen) {
                break;
            }
        }
        self.expect(&TokenKind::RParen, "')'")?;

        let expected = match op {
            TempOpKind::Left | TempOpKind::Lock => 1,
            TempOpKind::Set | TempOpKind::Reset | TempOpKind::Add => 3,
        };
        if args.len() != expected {
            return Err(LullError::at(
                ErrorKind::TempError,
                format!(
                    "temp.{} takes exactly {} argument{}, got: {}",
                    name,
                    expected,
                    if expected == 1 { "" } else { "s" },
                    args.len()
                ),
                temp_tok.line,
                temp_tok.col,
            ));
        }

        // First argument: a temp variable identifier (cannot be `_`).
        let target = match &args[0].kind {
            ExprKind::Ident(s) if s != "_" => Box::new(args[0].clone()),
            _ => {
                return Err(LullError::at(
                    ErrorKind::TempError,
                    format!(
                        "temp.{} first argument must be a temp variable name",
                        name
                    ),
                    args[0].line,
                    args[0].col,
                ));
            }
        };

        let mut quota_args = Vec::new();
        if matches!(op, TempOpKind::Set | TempOpKind::Reset | TempOpKind::Add) {
            for (idx, arg) in args[1..].iter().enumerate() {
                if is_temp_integer_literal(arg) {
                    quota_args.push(arg.clone());
                    continue;
                }
                let which = if idx == 0 { "read" } else { "write" };
                return Err(LullError::at(
                    ErrorKind::TempError,
                    format!(
                        "temp.{} {} quota must be '_' or an integer literal (may be negative)",
                        name, which
                    ),
                    arg.line,
                    arg.col,
                ));
            }
        }

        Ok(Expr::new(
            ExprKind::TempOp {
                op,
                target,
                args: quota_args,
            },
            temp_tok.line,
            temp_tok.col,
        ))
    }

    // ------------------------------------------------------------------
    // class
    // ------------------------------------------------------------------

    fn parse_class_expr(&mut self) -> Result<Expr, LullError> {
        let kw = self.advance(); // class
        if self.is(&TokenKind::LParen) {
            return self.err("Inheritance (class(Parent)) is not supported in v0.5.0");
        }
        self.expect(&TokenKind::LBrace, "'{'")?;
        let members = self.parse_class_body()?;
        Ok(Expr::new(ExprKind::Class(members), kw.line, kw.col))
    }

    fn parse_class_body(&mut self) -> Result<Vec<ClassMember>, LullError> {
        let mut members = Vec::new();
        loop {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            if self.is(&TokenKind::RBrace) {
                self.advance();
                break;
            }
            if self.is(&TokenKind::Eof) {
                return self.err("Unterminated class block: expected '}'");
            }

            if self.is(&TokenKind::Temp) {
                return self.err(
                    "field-level temp(...) inside a class body is not supported in v0.5.0 (S-2)",
                );
            }
            if matches!(self.peek_kind(), TokenKind::Local | TokenKind::Global) {
                let kw = self.advance();
                let which = match kw.kind {
                    TokenKind::Local => "local",
                    _ => "global",
                };
                return self.err_at(
                    &kw,
                    format!(
                        "'{}' cannot be used inside a class body; use 'public' or 'private'",
                        which
                    ),
                );
            }

            // Class members default to `private` when no visibility keyword is written.
            let visibility = match self.peek_kind() {
                TokenKind::Public => {
                    self.advance();
                    Visibility::Public
                }
                TokenKind::Private => {
                    self.advance();
                    Visibility::Private
                }
                _ => Visibility::Private,
            };

            match self.peek_kind() {
                TokenKind::Var | TokenKind::Val => {
                    let kw = self.advance();
                    let mutability = if matches!(kw.kind, TokenKind::Val) {
                        Mutability::Val
                    } else {
                        Mutability::Var
                    };
                    let (name, _name_tok) = self.expect_ident("field name")?;
                    if self.is(&TokenKind::Comma) {
                        return self.err("A declaration can have only one field name");
                    }
                    let ty = self.parse_optional_type()?;
                    self.expect(&TokenKind::Eq, "'=' (field initializer is required)")?;
                    let init = self.parse_expr()?;
                    members.push(ClassMember::Field {
                        visibility,
                        mutability,
                        name,
                        ty,
                        init,
                    });
                }
                TokenKind::Function => {
                    self.advance(); // function
                    let (name, _name_tok) = self.expect_ident("method name")?;
                    let (params, return_type) = self.parse_fn_signature_and_body_header()?;
                    let body = self.parse_fn_body()?;
                    members.push(ClassMember::Method {
                        visibility,
                        name,
                        params,
                        return_type,
                        body,
                    });
                }
                _ => {
                    let found = self.found();
                    return self.err(format!(
                        "a class member must continue with 'var', 'val' or 'function', found: {}",
                        found
                    ));
                }
            }
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok(members)
    }
}

/// Converts a `Number` value to a non-negative integer `u32`.
fn number_to_u32(n: f64) -> Option<u32> {
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > u32::MAX as f64 {
        return None;
    }
    Some(n as u32)
}

/// `temp.set/add` quota argument: `_` or an integer literal (possibly negative).
fn is_temp_integer_literal(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Ident(s) => s == "_",
        ExprKind::Number(n) => n.is_finite() && n.fract() == 0.0,
        ExprKind::Unary(UnOp::Neg, inner) => matches!(
            &inner.kind,
            ExprKind::Number(n) if n.is_finite() && n.fract() == 0.0
        ),
        _ => false,
    }
}
