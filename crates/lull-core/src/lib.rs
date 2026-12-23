//! Core engine for the `lull` programming language (Bytecode VM, embeddable).
//!
//! This crate never calls stdio, the file system, or OS sleep directly;
//! all external interaction goes through the `Host` trait.
//!
//! Phase 1: `token`, `lexer`, `ast`, `parser`, `engine` (lex+parse+`temp_check`).
//! Phase 2: `host`, `value`, `table`, `bytecode`, `compiler`, `vm`, `stdlib`,
//! `disasm`, `Engine` API.

//! `unsafe` is denied crate-wide except for the NaN-boxing in `value.rs`
//! (which carries its own scoped `#[allow(unsafe_code)]`).
#![deny(unsafe_code)]

pub mod ast;
pub mod bytecode;
pub mod compiler;
pub mod disasm;
pub mod engine;
pub mod error;
pub mod fxhash;
pub mod host;
pub mod json;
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
pub use host::{FsError, Host};
pub use lexer::lex;
pub use parser::parse;
pub use table::{Table, TableKey};
pub use token::{Token, TokenKind};
pub use value::{
    format_number, Closure, GlobalEnv, GlobalSlot, GlobalTemp, LStr, NativeCtx, NativeFunction,
    Value, View,
};
pub use vm::Vm;
