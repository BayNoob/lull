//! `lull` parser: token akışından AST üretir (SPEC §2-§12).
//!
//! Recursive-descent + Pratt benzeri öncelik tırmanışı. Tüm hatalar
//! `LullError` (çoğunlukla `SyntaxError`, `temp.*` için `TempError`) döner.

use crate::ast::*;
use crate::error::{ErrorKind, LullError};
use crate::token::{Token, TokenKind};

/// Token akışını AST'ye çevirir. `tokens` `TokenKind::Eof` ile bitmelidir
/// (lexer çıktısı bu garantiyi verir).
pub fn parse(_source_name: &str, tokens: &[Token]) -> Result<Program, LullError> {
    let mut p = Parser {
        toks: tokens,
        pos: 0,
        ctx: Vec::new(),
    };
    p.parse_program()
}

/// `break` / `continue` bağlam etiketi.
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
    // Token yardımcıları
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
            self.err(format!("{} bekleniyordu, bulunan: {}", what, found))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Token), LullError> {
        if let TokenKind::Ident(name) = self.peek_kind().clone() {
            let tok = self.advance();
            Ok((name, tok))
        } else {
            let found = self.found();
            self.err(format!("{} bekleniyordu, bulunan: {}", what, found))
        }
    }

    // ------------------------------------------------------------------
    // Program / blok / statement
    // ------------------------------------------------------------------

    fn parse_program(&mut self) -> Result<Program, LullError> {
        let mut items = Vec::new();
        while !self.is(&TokenKind::Eof) {
            if self.eat(&TokenKind::Semicolon) {
                continue;
            }
            items.push(self.parse_stmt()?);
            // Opsiyonel noktalı virgül.
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok(Program { items })
    }

    /// `{ ... }` kontrol bloğu (blok gövdesi zorunlu).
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
                return self.err("Blok kapatilmadi: '}' bekleniyordu");
            }
            stmts.push(self.parse_stmt()?);
            // Opsiyonel `;`
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok(stmts)
    }

    /// `then` / `do` opsiyonel anahtar kelimesi.
    fn eat_optional_kw(&mut self, kind: &TokenKind) {
        if self.is(kind) {
            self.advance();
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, LullError> {
        let start = self.peek().clone();
        let line = start.line;
        let col = start.col;

        // Görünürlük önekli bildirimler: `local/private/global/public var|val|function`
        if matches!(
            self.peek_kind(),
            TokenKind::Local | TokenKind::Private | TokenKind::Global | TokenKind::Public
        ) {
            let vis = self.parse_visibility_alias();
            return self.parse_after_visibility(vis, line, col);
        }

        match self.peek_kind() {
            TokenKind::Temp => {
                // `temp(...)` bildirimi mi, `temp.*(...)` ifadesi mi?
                if self.is_at(1, &TokenKind::Dot) {
                    self.parse_expr_statement()
                } else if self.is_at(1, &TokenKind::LParen) {
                    self.parse_temp_decl()
                } else {
                    self.err("'temp' yalnizca temp(r,w) bildirimi veya temp.left/set/add/lock olarak kullanilabilir")
                }
            }
            TokenKind::Var | TokenKind::Val => {
                self.parse_after_visibility(Visibility::Local, line, col)
            }
            TokenKind::Function => {
                if self.is_at(1, &TokenKind::LParen) {
                    // `function(...) { ... }` ifade konumunda anonim fonksiyon.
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
                self.check_no_trailing_stmt_expr()?;
                if !self.ctx.iter().any(|c| matches!(c, Ctx::Loop | Ctx::Switch)) {
                    return Err(LullError::syntax(
                        "'break' yalnizca dongu veya switch icinde kullanilabilir",
                        line,
                        col,
                    ));
                }
                Ok(Stmt::new(StmtKind::Break, line, col))
            }
            TokenKind::Continue => {
                self.advance();
                self.check_no_trailing_stmt_expr()?;
                if !self.ctx.iter().any(|c| matches!(c, Ctx::Loop)) {
                    return Err(LullError::syntax(
                        "'continue' yalnizca dongu icinde kullanilabilir",
                        line,
                        col,
                    ));
                }
                Ok(Stmt::new(StmtKind::Continue, line, col))
            }
            TokenKind::Return => {
                self.advance();
                // `return` degerli olabilir; `{ ... }` ifade konumundadir (closure).
                // Deger yoktur: satir sonu, `}`, `;` veya dosya sonu.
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

    /// `break` / `continue` sonrasında aynı satırda ifade olmamalıdır.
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
        // `break`/`continue` sonrası aynı satırda başka bir token var.
        Err(LullError::syntax(
            "'break'/'continue' sonrasinda ayni satirda ifade olamaz",
            t.line,
            t.col,
        ))
    }

    fn parse_expr_statement(&mut self) -> Result<Stmt, LullError> {
        let start = self.peek().clone();
        let (line, col) = (start.line, start.col);
        let expr = self.parse_expr()?;

        // Atama: `hedef = / += / -= / *= / /= / %= / ^= deger`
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

        // Güncelleme: `hedef++` / `hedef--`
        if self.is(&TokenKind::PlusPlus) || self.is(&TokenKind::MinusMinus) {
            let inc = self.is(&TokenKind::PlusPlus);
            self.advance();
            self.check_assign_target(&expr)?;
            // Update bir statement'tır; aynı satırda devam eden bir ifade olamaz.
            let after = self.peek();
            if !after.newline_before
                && !matches!(
                    after.kind,
                    TokenKind::RBrace | TokenKind::Semicolon | TokenKind::Eof
                )
            {
                return Err(LullError::syntax(
                    format!(
                        "'{}' sonrasinda beklenmeyen token: {}",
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
                "Gecersiz atama hedefi: yalnizca degisken, .uyesi veya .(key) atanabilir",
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
            _ => unreachable!("parse_visibility_alias yalnizca gorunurluk token'i ile cagrilir"),
        }
    }

    /// Görünürlük sonrası: `var`/`val` bildirimi ya da `function` bildirimi.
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
                    "'var', 'val' veya 'function' bekleniyordu, bulunan: {}",
                    found
                ))
            }
        }
    }

    /// `temp(r, w)` bildirimi: `temp(...) [vis] var|val ad[: T] = expr`.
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
                    "temp bildiriminden sonra 'var' veya 'val' bekleniyordu, bulunan: {}",
                    found
                ));
            }
        };

        // S-2/SPEC §5: `val` ile write kotasi yalnizca 0 (veya `_` degil) olabilir.
        if mutability == Mutability::Val {
            match quota.write {
                Some(0) => {}
                _ => {
                    return Err(LullError::syntax(
                        "temp(...) val icin yazma kotasi 0 olmalidir",
                        line,
                        col,
                    ));
                }
            }
        }

        let (name, _name_tok) = self.expect_ident("Degisken adi")?;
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

    /// `( read , write )` — her biri `_` veya negatif olmayan tam sayi literal.
    fn parse_temp_quota(&mut self) -> Result<TempQuota, LullError> {
        self.expect(&TokenKind::LParen, "'('")?;
        let read = self.parse_quota_value("temp okuma kotasi")?;
        self.expect(&TokenKind::Comma, "','")?;
        let write = self.parse_quota_value("temp yazma kotasi")?;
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
                            "{} negatif olmayan tam sayi veya '_' olmalidir, bulunan: {}",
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
                    "{} negatif olmayan tam sayi veya '_' olmalidir, bulunan: {}",
                    what, found
                ))
            }
        }
    }

    /// `var`/`val` bildirimi (mevcut token `var` ya da `val`).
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
        let (name, _name_tok) = self.expect_ident("Degisken adi")?;
        // Tek isim kurali: `var a, b = ...` yasak.
        if self.is(&TokenKind::Comma) {
            return self.err("Tek bildirimde yalnizca bir degisken adi olabilir");
        }
        let ty = self.parse_optional_type()?;
        self.expect(&TokenKind::Eq, "'=' (degisken baslatmasi zorunlu)")?;
        let init = self.parse_expr()?;

        // `val x = 1, 5` gibi virgülle devam yasak.
        if self.is(&TokenKind::Comma) {
            let t = self.peek().clone();
            return self.err_at(
                &t,
                "Bildirimde virgul kullanilamaz; tek isim ve tek baslatici ifade olmalidir",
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

    fn parse_optional_type(&mut self) -> Result<Option<TypeTag>, LullError> {
        if !self.eat(&TokenKind::Colon) {
            return Ok(None);
        }
        self.parse_type_name().map(Some)
    }

    fn parse_type_name(&mut self) -> Result<TypeTag, LullError> {
        let tok = self.peek().clone();
        match &tok.kind {
            TokenKind::Ident(name) => match TypeTag::from_name(name) {
                Some(t) => {
                    self.advance();
                    Ok(t)
                }
                None => self.err_at(&tok, format!("Bilinmeyen tip: '{}'", name)),
            },
            _ => {
                let found = tok.kind.mnemonic();
                self.err_at(&tok, format!("Tip adi bekleniyordu, bulunan: {}", found))
            }
        }
    }

    /// İsimli fonksiyon: `function Ad(params)[: Ret] { ... }`.
    fn parse_fn_decl(&mut self, visibility: Visibility) -> Result<FnDecl, LullError> {
        self.expect(&TokenKind::Function, "'function'")?;
        let (name, _name_tok) = self.expect_ident("Fonksiyon adi")?;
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

    /// `(paramlar)[: Ret]` kısmını ayrıştırır (gövde `{`'sinden önce).
    fn parse_fn_signature_and_body_header(
        &mut self,
    ) -> Result<(Vec<Param>, Option<TypeTag>), LullError> {
        let params = self.parse_params()?;
        let return_type = self.parse_optional_type()?;
        Ok((params, return_type))
    }

    fn parse_params(&mut self) -> Result<Vec<Param>, LullError> {
        self.expect(&TokenKind::LParen, "'('")?;
        let mut params = Vec::new();
        while !self.is(&TokenKind::RParen) {
            if self.is(&TokenKind::Eof) {
                return self.err("Parametre listesi kapatilmadi: ')' bekleniyordu");
            }
            let (name, _tok) = self.expect_ident("Parametre adi")?;
            // Parametre adlarinin tekrarı parser'da hata degil (runtime/derleyici karari).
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

    /// Fonksiyon gövdesi: bağlam yığını sıfırlanır (`break`/`continue` dışarı sızmaz).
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

    /// Döngü gövdesi: bağlam yığınına `Loop` eklenir.
    fn parse_loop_body(&mut self) -> Result<Block, LullError> {
        self.ctx.push(Ctx::Loop);
        let res = self.parse_block();
        self.ctx.pop();
        res
    }

    fn parse_for(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // for
        let (line, col) = (kw.line, kw.col);
        let (first, _first_tok) = self.expect_ident("Dongu degiskeni")?;

        // `for k, v in pairs(tbl)` (ForIn) mi, `for i [: T] = init, cond, step` (ForC) mi?
        if self.eat(&TokenKind::Comma) {
            let (value, _value_tok) = self.expect_ident("Deger degiskeni")?;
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
                "For-in formu 'for anahtar, deger in pairs(tablo)' seklinde olmalidir",
            );
        }

        let ty = self.parse_optional_type()?;
        self.expect(&TokenKind::Eq, "'='")?;
        let init = self.parse_expr()?;
        self.expect(&TokenKind::Comma, "',' (for baslatma sonrasi)")?;
        let cond = self.parse_expr()?;
        self.expect(&TokenKind::Comma, "',' (for kosulu sonrasi)")?;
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

    /// `in` sonrası yalnızca `pairs(expr)` kabul edilir.
    fn parse_for_in_iterable(&mut self) -> Result<Expr, LullError> {
        let tok = self.peek().clone();
        let is_pairs = matches!(&tok.kind, TokenKind::Ident(name) if name == "pairs");
        if !is_pairs {
            return self.err_at(
                &tok,
                "for-in yalnizca 'pairs(tablo)' formunu destekler",
            );
        }
        let (name, name_tok) = self.expect_ident("'pairs'")?;
        if !self.is(&TokenKind::LParen) || self.peek().newline_before {
            return self.err("'pairs' hemen '(' ile cagrilmalidir");
        }
        self.advance(); // (
        let arg = self.parse_expr()?;
        if self.is(&TokenKind::Comma) {
            return self.err("pairs() tam olarak bir arguman alir");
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

    /// `for` adım ifadesi: `Update` / `Assign` / `Expr` stmt.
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
        // `switch { ... }` => koşul modu; `switch expr { ... }` => değer modu.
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
                return self.err("switch blogu kapatilmadi: '}' bekleniyordu");
            }
            match self.peek_kind() {
                TokenKind::Case => {
                    if default.is_some() {
                        return self.err("'default' dalindan sonra 'case' gelemez");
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
                        return self.err("switch icinde yalnizca bir 'default' olabilir");
                    }
                    self.advance();
                    let body = self.parse_block()?;
                    default = Some(body);
                }
                _ => {
                    let found = self.found();
                    return self.err(format!(
                        "switch govdesinde yalnizca 'case' veya 'default' olabilir, bulunan: {}",
                        found
                    ));
                }
            }
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok((cases, default))
    }

    /// `case` sonrası testler. Koşul modunda tek tam ifade; değer modunda
    /// virgülle ayrılmış `Eq` / `Rel` testleri.
    fn parse_case_tests(&mut self, value_mode: bool) -> Result<Vec<CaseTest>, LullError> {
        if !value_mode {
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
                let e = self.parse_expr()?;
                tests.push(CaseTest::Eq(e));
            }
            if !self.eat(&TokenKind::Comma) {
                break;
            }
            if self.is(&TokenKind::LBrace) {
                return self.err("'case' sonrasi virgulden sonra test ifadesi bekleniyordu");
            }
        }
        Ok(tests)
    }

    fn parse_try(&mut self) -> Result<Stmt, LullError> {
        let kw = self.advance(); // try
        let (line, col) = (kw.line, kw.col);
        let body = self.parse_block()?;
        self.expect(&TokenKind::Catch, "'catch'")?;
        let (catch_name, _catch_tok) = self.expect_ident("catch hata degiskeni adi")?;
        let catch_body = self.parse_block()?;
        Ok(Stmt::new(
            StmtKind::Try {
                body,
                catch_name,
                catch_body,
            },
            line,
            col,
        ))
    }

    // ------------------------------------------------------------------
    // İfadeler (öncelik sırası SPEC §7)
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

    /// Tekli `-` ve `not`: `^`'den daha düşük öncelikli (`-2^2 == -(2^2)`).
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

    /// `^` sağa ilişkili: `2^3^2 == 2^(3^2)`; sağ operand unary kabul eder (`2^-3`).
    fn parse_power(&mut self) -> Result<Expr, LullError> {
        let left = self.parse_postfix()?;
        if self.is(&TokenKind::Caret) {
            self.advance();
            let right = self.parse_unary()?;
            return Ok(self.bin(BinOp::Pow, left, right));
        }
        Ok(left)
    }

    /// Postfix zinciri: `.ident`, `.(expr)`, aynı satırdaki `(args)`.
    fn parse_postfix(&mut self) -> Result<Expr, LullError> {
        let mut expr = self.parse_primary()?;
        loop {
            if self.is(&TokenKind::Dot) {
                // `.` satır sonundan sonra da devam edebilir.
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
                            format!("Sayi key icin parantez kullan: .({})", n),
                        );
                    }
                    _ => {
                        return self.err_at(
                            &next,
                            format!(
                                "'.' sonrasinda ad veya (ifade) bekleniyordu, bulunan: {}",
                                next.kind.mnemonic()
                            ),
                        );
                    }
                }
                continue;
            }

            if self.is(&TokenKind::LParen) {
                // Aynı satır çağrı kuralı: `f\n(1)` çağrı değildir.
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
                return self.err("lull'da erisim [] degil .() ile yapilir");
            }
            break;
        }
        Ok(expr)
    }

    /// Çağrı argümanları (açılış `(` tüketilmiş, kapanış `)` beklenir).
    fn parse_call_args(&mut self) -> Result<Vec<Expr>, LullError> {
        let mut args = Vec::new();
        while !self.is(&TokenKind::RParen) {
            if self.is(&TokenKind::Eof) {
                return self.err("Cagri kapatilmadi: ')' bekleniyordu");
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
                // İfade konumundaki `{ ... }` => 0 parametreli anonim fonksiyon.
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
                format!("Ifade bekleniyordu, bulunan: {}", tok.kind.mnemonic()),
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
                return self.err("Table literali kapatilmadi: ']' bekleniyordu");
            }
            if self.is(&TokenKind::Colon) {
                return self.err("Table icinde ':' kullanilamaz; key atamasi icin '=' kullanin");
            }

            // `ad = expr` / `"ad" = expr` => Named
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
                self.expect(&TokenKind::Eq, "'=' (dinamik key degeri)")?;
                let value = self.parse_expr()?;
                entries.push(TableEntry::Dynamic { key, value });
            } else {
                let e = self.parse_expr()?;
                if self.is(&TokenKind::Eq) {
                    return self.err(
                        "Table icinde gecersiz atama; dinamik key icin (ifade) = deger kullanin",
                    );
                }
                if self.is(&TokenKind::Colon) {
                    return self.err(
                        "Table icinde ':' kullanilamaz; key atamasi icin '=' kullanin",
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

    /// Geçerli konumdaki `(` grubunun hemen ardından `=` geliyor mu?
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
    // temp.* özel formları (SPEC §5)
    // ------------------------------------------------------------------

    fn parse_temp_op(&mut self) -> Result<Expr, LullError> {
        let temp_tok = self.advance(); // temp
        if !self.is(&TokenKind::Dot) {
            return self.err_at(
                &temp_tok,
                "'temp' yalnizca temp(r,w) bildirimi veya temp.left/set/add/lock olarak kullanilabilir",
            );
        }
        self.advance(); // .
        let (name, name_tok) = self.expect_ident("temp yardimcisi adi (left/set/add/lock)")?;
        let op = match name.as_str() {
            "left" => TempOpKind::Left,
            "set" => TempOpKind::Set,
            "add" => TempOpKind::Add,
            "lock" => TempOpKind::Lock,
            other => {
                return self.err_at(
                    &name_tok,
                    format!(
                        "Bilinmeyen temp yardimcisi: '{}' (left/set/add/lock)",
                        other
                    ),
                );
            }
        };

        if !self.is(&TokenKind::LParen) {
            return self.err("temp yardimcisi hemen '(' ile cagrilmalidir");
        }
        self.advance(); // (
        let mut args = Vec::new();
        while !self.is(&TokenKind::RParen) {
            if self.is(&TokenKind::Eof) {
                return self.err("temp cagrisi kapatilmadi: ')' bekleniyordu");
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
            TempOpKind::Set | TempOpKind::Add => 3,
        };
        if args.len() != expected {
            return Err(LullError::at(
                ErrorKind::TempError,
                format!(
                    "temp.{} tam olarak {} arguman alir, verilen: {}",
                    name,
                    expected,
                    args.len()
                ),
                temp_tok.line,
                temp_tok.col,
            ));
        }

        // İlk argüman: temp degiskeni identifier'i ( `_` olamaz ).
        let target = match &args[0].kind {
            ExprKind::Ident(s) if s != "_" => Box::new(args[0].clone()),
            _ => {
                return Err(LullError::at(
                    ErrorKind::TempError,
                    format!(
                        "temp.{} ilk argumani temp bir degisken adi olmalidir",
                        name
                    ),
                    args[0].line,
                    args[0].col,
                ));
            }
        };

        let mut quota_args = Vec::new();
        if matches!(op, TempOpKind::Set | TempOpKind::Add) {
            for (idx, arg) in args[1..].iter().enumerate() {
                if is_temp_integer_literal(arg) {
                    quota_args.push(arg.clone());
                    continue;
                }
                let which = if idx == 0 { "okuma" } else { "yazma" };
                return Err(LullError::at(
                    ErrorKind::TempError,
                    format!(
                        "temp.{} {} kotasi '_' veya tam sayi literal olmalidir (negatif olabilir)",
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
            return self.err("Kalitim (class(Parent)) v0.1'de desteklenmiyor");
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
                return self.err("class blogu kapatilmadi: '}' bekleniyordu");
            }

            if self.is(&TokenKind::Temp) {
                return self.err(
                    "class govdesinde alan duzeyinde temp(...) v0.1'de desteklenmiyor (S-2)",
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
                        "class govdesinde '{}' kullanilamaz; 'public' veya 'private' kullanin",
                        which
                    ),
                );
            }

            let visibility = match self.peek_kind() {
                TokenKind::Public => {
                    self.advance();
                    Visibility::Public
                }
                TokenKind::Private => {
                    self.advance();
                    Visibility::Private
                }
                _ => {
                    let found = self.found();
                    return self.err(format!(
                        "class uyeleri 'public' veya 'private' ile baslamalidir, bulunan: {}",
                        found
                    ));
                }
            };

            match self.peek_kind() {
                TokenKind::Var | TokenKind::Val => {
                    let kw = self.advance();
                    let mutability = if matches!(kw.kind, TokenKind::Val) {
                        Mutability::Val
                    } else {
                        Mutability::Var
                    };
                    let (name, _name_tok) = self.expect_ident("Alan adi")?;
                    if self.is(&TokenKind::Comma) {
                        return self.err("Tek bildirimde yalnizca bir alan adi olabilir");
                    }
                    let ty = self.parse_optional_type()?;
                    self.expect(&TokenKind::Eq, "'=' (alan baslaticisi zorunlu)")?;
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
                    let (name, _name_tok) = self.expect_ident("Metot adi")?;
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
                        "class uyesi 'var', 'val' veya 'function' ile devam etmelidir, bulunan: {}",
                        found
                    ));
                }
            }
            while self.eat(&TokenKind::Semicolon) {}
        }
        Ok(members)
    }
}

/// `Number` degerini negatif olmayan tam sayi `u32`'ye cevirir.
fn number_to_u32(n: f64) -> Option<u32> {
    if !n.is_finite() || n < 0.0 || n.fract() != 0.0 || n > u32::MAX as f64 {
        return None;
    }
    Some(n as u32)
}

/// `temp.set/add` kota argumani: `_` veya (negatif olabilen) tam sayi literali.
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
