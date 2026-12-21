//! `lull` programlama dili çekirdek motoru (Bytecode VM, gömülebilir).
//!
//! Bu crate doğrudan stdio, dosya sistemi veya OS sleep çağrıları yapmaz;
//! tüm dış etkileşim `Host` trait'i üzerinden sağlanır.
//!
//! Faz 1: `token`, `lexer`, `ast`, `parser`, `engine` (lex+parse+`temp_check`).
//! Faz 2: `host`, `value`, `table`, `bytecode`, `compiler`, `vm`, `stdlib`,
//! `disasm`, `Engine` API'si.

#![forbid(unsafe_code)]

pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod disasm;
pub mod engine;
pub mod error;
pub mod host;
pub mod lexer;
pub mod parser;
pub mod stdlib;
pub mod table;
pub mod task;
pub mod token;
pub mod value;
pub mod vm;

pub use ast::*;
pub use bytecode::{
    Chunk, ClassDef, ClassFieldDef, ClassMethodDef, Constant, FunctionProto, LocalFlag, OpCode,
    TempInfo, TempRef, UpvalueDesc, UpvalueSource,
};
pub use engine::{
    check, compile, disasm, parse_program, temp_check, Engine, FromValue, IntoValue, ReplSession,
};
pub use error::{ErrorKind, LullError};
pub use host::Host;
pub use lexer::lex;
pub use parser::parse;
pub use table::{Table, TableKey};
pub use token::{Token, TokenKind};
pub use value::{
    format_number, Closure, GlobalEnv, GlobalSlot, GlobalTemp, NativeCtx, NativeFunction, Value,
};
pub use vm::Vm;
