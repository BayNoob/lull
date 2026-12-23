//! `lull disasm`: human-readable dump of compiled bytecode.

use crate::ast::BinOp;
use crate::bytecode::*;

/// Renders a prototype as a textual dump (including nested function/method prototypes).
///
/// Format:
/// ```text
/// == source :: name (arity=0, locals=3) ==
/// 0000  CONST         0 (42)  ; 1:5
/// 0001  POP                   ; 1:5
/// 0002  JUMP          -> 0007 ; 2:1
/// ```
pub fn disasm_proto(proto: &FunctionProto) -> String {
    let mut out = String::new();
    dump_proto(proto, &mut out);
    out
}

fn dump_proto(proto: &FunctionProto, out: &mut String) {
    out.push_str(&format!(
        "== {} :: {} (arity={}, locals={}) ==\n",
        proto.source_name, proto.name, proto.arity, proto.local_count
    ));
    let chunk = &proto.chunk;
    for (ip, op) in chunk.code.iter().enumerate() {
        let (line, col) = chunk.line_at(ip);
        let mn = op.mnemonic();
        let operand = format_operand(proto, chunk, op);
        let line_text = if line == 0 {
            format!("{:04}  {}", ip, mn)
        } else if operand.is_empty() {
            format!("{:04}  {:<18} ; {}:{}", ip, mn, line, col)
        } else {
            format!("{:04}  {:<18} {}  ; {}:{}", ip, mn, operand, line, col)
        };
        out.push_str(&line_text);
        out.push('\n');
    }
    // Dump nested prototypes (functions, methods, field initializers).
    for c in &chunk.constants {
        if let Constant::Function(nested) = c {
            out.push('\n');
            dump_proto(nested, out);
        }
    }
}

fn const_label(chunk: &Chunk, idx: u32) -> String {
    match chunk.constants.get(idx as usize) {
        Some(c) => format!("{} ({})", idx, c.preview()),
        None => format!("{} (?)", idx),
    }
}

fn opt_quota(q: Option<u32>) -> String {
    match q {
        Some(n) => n.to_string(),
        None => "_".to_string(),
    }
}

fn temp_info_label(proto: &FunctionProto, info_idx: u32) -> String {
    match proto.temp_infos.get(info_idx as usize) {
        Some(ti) => format!(
            "{} ({}, slot {}, read={}, write={}, is_val={})",
            info_idx,
            ti.name,
            ti.slot,
            opt_quota(ti.init_read),
            opt_quota(ti.init_write),
            ti.is_val
        ),
        None => format!("{} (?)", info_idx),
    }
}

fn temp_label(proto: &FunctionProto, tid: u32) -> String {
    match proto.temp_ref(tid) {
        Some(TempRef::FrameTemp(info_idx)) => {
            let slot = proto
                .temp_infos
                .get(info_idx as usize)
                .map(|ti| ti.slot)
                .map(|s| s.to_string())
                .unwrap_or_else(|| "?".to_string());
            format!("{} (slot {})", tid, slot)
        }
        Some(TempRef::GlobalTemp(cidx)) => {
            let name = proto
                .chunk
                .string_const(cidx)
                .map(|s| s.to_string())
                .unwrap_or_else(|| "?".to_string());
            format!("{} (global {})", tid, name)
        }
        None => format!("{} (?)", tid),
    }
}

fn binop_symbol(op: BinOp) -> &'static str {
    match op {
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
    }
}

fn cmp_operand_label(op: &CmpOperand) -> String {
    match op {
        CmpOperand::Local(slot) => format!("slot {}", slot),
        CmpOperand::Number(n) => crate::value::format_number(*n),
    }
}

fn format_operand(proto: &FunctionProto, chunk: &Chunk, op: &OpCode) -> String {
    match op {
        OpCode::Const(i) => const_label(chunk, *i),
        OpCode::GetLocal(s) | OpCode::SetLocal(s) => format!("slot {}", s),
        OpCode::IncLocal(s) | OpCode::DecLocal(s) | OpCode::GetIndexLocal(s) => {
            format!("slot {}", s)
        }
        OpCode::GetMemberLocal { slot, name } | OpCode::SetMemberLocal { slot, name } => {
            let n = chunk.string_const(*name).unwrap_or("?");
            format!("{} (#{}) on slot {}", n, name, slot)
        }
        OpCode::GetIndexLocals { obj, key } | OpCode::SetIndexLocals { obj, key } => {
            format!("slots {} {}", obj, key)
        }
        OpCode::IncLocalJump { slot, target } | OpCode::DecLocalJump { slot, target } => {
            format!("slot {} -> {:04}", slot, target)
        }
        OpCode::LocalReturnTyped { slot, tag } => {
            format!("slot {} : {}", slot, tag.as_str())
        }
        OpCode::BinReturnTyped { op, tag } => {
            format!("{} : {}", binop_symbol(*op), tag.as_str())
        }
        OpCode::CallGlobalArg(idx) => match chunk.call_args.get(*idx as usize) {
            Some(info) => {
                let callee = chunk.string_const(info.name).unwrap_or("?");
                let arg = match info.kind {
                    CallArgKind::Local(slot) => format!("slot {}", slot),
                    CallArgKind::LocalConst { slot, op, cidx } => {
                        format!("slot {} {} {}", slot, binop_symbol(op), const_label(chunk, cidx))
                    }
                    CallArgKind::Const(cidx) => const_label(chunk, cidx),
                };
                format!("{} ({})", callee, arg)
            }
            None => format!("{} (?)", idx),
        },
        OpCode::AddConst(i) | OpCode::SubConst(i) | OpCode::MulConst(i)
        | OpCode::DivConst(i) | OpCode::ModConst(i) | OpCode::LtConst(i)
        | OpCode::LeConst(i) | OpCode::GtConst(i) | OpCode::GeConst(i) => {
            format!("right = {}", const_label(chunk, *i))
        }
        OpCode::EqConst(i) | OpCode::NeConst(i) => {
            format!("right = {}", const_label(chunk, *i))
        }
        OpCode::LocalConstChain(idx) => match chunk.const_chains.get(*idx as usize) {
            Some(info) => {
                let mut s = format!("slot {}", info.slot);
                let n = (info.count as usize).min(info.steps.len());
                for step in &info.steps[..n] {
                    s.push_str(&format!(
                        " {} {}",
                        binop_symbol(step.op),
                        crate::value::format_number(step.value)
                    ));
                }
                s
            }
            None => format!("{} (?)", idx),
        },
        OpCode::AddLocal(a, b)
        | OpCode::SubLocal(a, b)
        | OpCode::MulLocal(a, b)
        | OpCode::DivLocal(a, b)
        | OpCode::ModLocal(a, b)
        | OpCode::LtLocal(a, b)
        | OpCode::LeLocal(a, b)
        | OpCode::GtLocal(a, b)
        | OpCode::GeLocal(a, b)
        | OpCode::EqLocal(a, b)
        | OpCode::NeLocal(a, b) => format!("slots {} {}", a, b),
        OpCode::CmpJump(idx) | OpCode::CmpJumpRet(idx) => {
            match chunk.cmp_jumps.get(*idx as usize) {
                Some(c) => {
                    let base = format!(
                        "{} {} {} -> {:04}",
                        cmp_operand_label(&c.lhs),
                        binop_symbol(c.op),
                        cmp_operand_label(&c.rhs),
                        c.target
                    );
                    match c.ret {
                        Some((slot, tag)) => {
                            format!("{} | ret slot {} : {}", base, slot, tag.as_str())
                        }
                        None => base,
                    }
                }
                None => format!("{} (?)", idx),
            }
        }
        OpCode::LoopDelay(s) => format!("slot {}", s),
        OpCode::MakeClosure(i) | OpCode::MakeClass(i) => const_label(chunk, *i),
        OpCode::GetUpvalue(i) | OpCode::SetUpvalue(i) => match proto.upvalues.get(*i as usize) {
            Some(desc) => format!("{} ({})", i, desc.name),
            None => format!("{} (?)", i),
        },
        OpCode::GetGlobal(i) | OpCode::SetGlobal(i) => {
            let name = chunk.string_const(*i).unwrap_or("?");
            format!("{} (#{})", name, i)
        }
        OpCode::DeclGlobal(info_idx) => match chunk.decl_infos.get(*info_idx as usize) {
            Some(d) => {
                let n = chunk.string_const(d.name).unwrap_or("?");
                format!(
                    "{} (#{}) is_val={} is_temp={} read={} write={}",
                    n,
                    d.name,
                    d.is_val,
                    d.is_temp,
                    opt_quota(d.read),
                    opt_quota(d.write)
                )
            }
            None => format!("{} (?)", info_idx),
        },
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
        | OpCode::NeJumpIfFalse(t) => format!("-> {:04}", t),
        OpCode::TableSetConst(i) | OpCode::GetMember(i) | OpCode::SetMember(i) => {
            let name = chunk.string_const(*i).unwrap_or("?");
            format!("{} (#{})", name, i)
        }
        OpCode::InitTemp(info_idx) => temp_info_label(proto, *info_idx),
        OpCode::GetTemp(t)
        | OpCode::SetTemp(t)
        | OpCode::TempLeft(t)
        | OpCode::TempSet(t)
        | OpCode::TempAdd(t)
        | OpCode::TempLock(t)
        | OpCode::CheckTempMutable(t) => temp_label(proto, *t),
        OpCode::Call(argc) => format!("argc={}", argc),
        OpCode::CallMethod { name, argc } => {
            let n = chunk.string_const(*name).unwrap_or("?");
            format!("{} (#{}) argc={}", n, name, argc)
        }
        OpCode::CheckType(tag) | OpCode::ReturnTyped(tag) => tag.as_str().to_string(),
        OpCode::CheckTypeNamed(i) => {
            let name = chunk.string_const(*i).unwrap_or("?");
            format!("{} (#{})", name, i)
        }
        OpCode::CheckLocalType { slot, tag } | OpCode::SetLocalChecked { slot, tag } => {
            format!("slot {} : {}", slot, tag.as_str())
        }
        OpCode::ReturnNil => String::new(),
        _ => String::new(),
    }
}
