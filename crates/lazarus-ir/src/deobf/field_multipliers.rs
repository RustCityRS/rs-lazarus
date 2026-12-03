//! Recover integer fields stored as `logical * encoder` and read as `stored * decoder`.
//! Read and write evidence must agree on a unique inverse pair at the field's JVM width.

use std::collections::{HashMap, HashSet};

use lazarus_classfile::{ClassFile, MemberRef};

use super::{rewrite_child_exprs, rewrite_cond_children, simplify_int_obfuscations};
use crate::temps::{
    stmt_exprs, stmt_exprs_mut, term_visit, term_visit_mut, visit_exprs_mut, visit_exprs_pub,
};
use crate::{BinOp, ClassHierarchy, IrExpr, IrMethod, IrStmt, IrTerminator, IrType};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Width {
    Int,
    Long,
}

impl Width {
    fn of_product(e: &IrExpr) -> Option<Self> {
        match e {
            IrExpr::BinOp {
                op: BinOp::IMul, ..
            } => Some(Self::Int),
            IrExpr::BinOp {
                op: BinOp::LMul, ..
            } => Some(Self::Long),
            _ => None,
        }
    }

    fn literal(self, e: &IrExpr) -> Option<i64> {
        match (self, e) {
            (Self::Int, IrExpr::IntConst(v)) => Some(i64::from(*v)),
            (Self::Long, IrExpr::LongConst(v)) => Some(*v),
            _ => None,
        }
    }

    fn multiply(self, a: i64, b: i64) -> i64 {
        match self {
            Self::Int => i64::from((a as i32).wrapping_mul(b as i32)),
            Self::Long => a.wrapping_mul(b),
        }
    }

    fn product(self, e: &IrExpr) -> Option<(i64, &IrExpr)> {
        let IrExpr::BinOp { op, lhs, rhs, .. } = e else {
            return None;
        };
        if !matches!(
            (self, op),
            (Self::Int, BinOp::IMul) | (Self::Long, BinOp::LMul)
        ) {
            return None;
        }
        self.literal(lhs)
            .map(|n| (n, rhs.as_ref()))
            .or_else(|| self.literal(rhs).map(|n| (n, lhs.as_ref())))
    }

    fn take_factor(self, e: &mut IrExpr) -> Option<i64> {
        let (factor, _) = self.product(e)?;
        let IrExpr::BinOp { lhs, rhs, .. } = e else {
            unreachable!()
        };
        let other = if self.literal(lhs).is_some() {
            rhs
        } else {
            lhs
        };
        *e = std::mem::replace(other.as_mut(), IrExpr::Null);
        Some(factor)
    }

    fn absorbs(self, e: &IrExpr) -> bool {
        match e {
            IrExpr::BinOp { op, lhs, rhs, .. }
                if matches!(
                    (self, op),
                    (Self::Int, BinOp::IAdd | BinOp::ISub)
                        | (Self::Long, BinOp::LAdd | BinOp::LSub)
                ) =>
            {
                self.absorbs(lhs) && self.absorbs(rhs)
            }
            _ => self.literal(e).is_some() || self.product(e).is_some(),
        }
    }

    /// Apply a change of representation without moving, dropping or repeating any operand.
    fn scale(self, e: &mut IrExpr, factor: i64) {
        if factor == 1 {
            return;
        }
        if let Some(n) = self.literal(e) {
            let value = self.multiply(n, factor);
            *e = match self {
                Self::Int => IrExpr::IntConst(value as i32),
                Self::Long => IrExpr::LongConst(value),
            };
            return;
        }
        if let Some(n) = self.take_factor(e) {
            self.scale(e, self.multiply(n, factor));
            return;
        }
        // An encoded counter update such as (stored + encoder * step) * decoder
        // becomes an ordinary addition. The same rule works for subtraction and wraparound.
        if let IrExpr::BinOp { op, lhs, rhs, .. } = e
            && matches!(
                (self, op),
                (Self::Int, BinOp::IAdd | BinOp::ISub) | (Self::Long, BinOp::LAdd | BinOp::LSub)
            )
        {
            if self.absorbs(lhs) && self.absorbs(rhs) {
                self.scale(lhs, factor);
                self.scale(rhs, factor);
                return;
            }
        }
        let (op, ty, constant) = match self {
            Self::Int => (BinOp::IMul, IrType::Int, IrExpr::IntConst(factor as i32)),
            Self::Long => (BinOp::LMul, IrType::Long, IrExpr::LongConst(factor)),
        };
        *e = IrExpr::BinOp {
            op,
            ty,
            lhs: Box::new(std::mem::replace(e, IrExpr::Null)),
            rhs: Box::new(constant),
        };
    }
}

fn loaded_field(e: &IrExpr) -> Option<&MemberRef> {
    match e {
        IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } => Some(field),
        _ => None,
    }
}

fn stored_field(stmt: &IrStmt) -> Option<(&MemberRef, &IrExpr)> {
    match stmt {
        IrStmt::PutField { field, value, .. } | IrStmt::PutStatic { field, value } => {
            Some((field, value))
        }
        _ => None,
    }
}

#[derive(Default)]
struct Evidence {
    reads: HashSet<i64>,
    writes: HashSet<i64>,
    post_increment: bool,
}

/// Factors for translating between a decompiled field and its original bits at a JVM boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldEncoding {
    width: Width,
    pub encoder: i64,
    pub decoder: i64,
}

impl Evidence {
    fn codec(&self, width: Width) -> Option<FieldEncoding> {
        if self.post_increment {
            return None;
        }
        let mut pairs = self.writes.iter().flat_map(|&encoder| {
            self.reads.iter().filter_map(move |&decoder| {
                (width.multiply(encoder, decoder) == 1).then_some(FieldEncoding {
                    width,
                    encoder,
                    decoder,
                })
            })
        });
        let first = pairs.next()?;
        pairs.next().is_none().then_some(first)
    }
}

fn obfuscating_factor(n: i64) -> bool {
    n & 1 != 0 && n != 1 && n != -1
}

/// A copy between encoded fields can fold the source decoder and destination encoder into
/// one factor. A proven field reveals the other factor; its inverse still needs a witness.
fn recover_encodings(
    evidence: &mut [Evidence],
    widths: &[Width],
    copies: &HashSet<(usize, usize, i64)>,
) -> Vec<Option<FieldEncoding>> {
    let mut codecs: Vec<_> = evidence
        .iter()
        .zip(widths)
        .map(|(e, &w)| e.codec(w))
        .collect();
    loop {
        let mut candidates = HashSet::new();
        for &(src, dst, factor) in copies {
            let (id, factors, outer) = match (codecs[src], codecs[dst]) {
                (Some(src_codec), None) => (dst, &mut evidence[dst].writes, src_codec.encoder),
                (None, Some(dst_codec)) => (src, &mut evidence[src].reads, dst_codec.decoder),
                _ => continue,
            };
            let combined = widths[id].multiply(factor, outer);
            if obfuscating_factor(combined) && factors.insert(combined) {
                candidates.insert(id);
            }
        }
        let mut found = false;
        for id in candidates {
            codecs[id] = evidence[id].codec(widths[id]);
            found |= codecs[id].is_some();
        }
        if !found {
            return codecs;
        }
    }
}

/// The declaring field is shared by all constant-pool owners that inherit it. A subclass
/// declaring its own field of the same name gets a distinct entry.
struct Fields<'a> {
    hierarchy: &'a ClassHierarchy,
    ids: HashMap<(&'a str, &'a str, &'a str), usize>,
    widths: Vec<Width>,
}

impl Fields<'_> {
    fn id(&self, field: &MemberRef) -> Option<usize> {
        if !matches!(field.descriptor.as_str(), "I" | "J") {
            return None;
        }
        let owner = self.hierarchy.field_owner(field);
        self.ids
            .get(&(owner, field.name.as_str(), field.descriptor.as_str()))
            .copied()
    }

    fn observe_write(&self, id: usize, value: &IrExpr, evidence: &mut Evidence) {
        let width = self.widths[id];
        // A counter can have no setter: stored += step * encoder is also a write witness.
        let same_field = |v: &IrExpr| loaded_field(v).and_then(|f| self.id(f)) == Some(id);
        let term = match value {
            IrExpr::BinOp {
                op: BinOp::IAdd | BinOp::LAdd | BinOp::ISub | BinOp::LSub,
                lhs,
                rhs,
                ..
            } if same_field(lhs) => rhs.as_ref(),
            IrExpr::BinOp {
                op: BinOp::IAdd | BinOp::LAdd,
                lhs,
                rhs,
                ..
            } if same_field(rhs) => lhs.as_ref(),
            _ => value,
        };
        if let Some((factor, _)) = width.product(term) {
            if obfuscating_factor(factor) {
                evidence.writes.insert(factor);
            }
        } else if let Some(unit) = width.literal(term)
            && obfuscating_factor(unit)
        {
            // javac can fold an encoded +1 or -1 into the literal itself.
            evidence.writes.insert(unit);
            evidence.writes.insert(width.multiply(-1, unit));
        }
    }
}

/// Change the storage representation for fields with one witnessed inverse pair. A raw read
/// or write still gets its original JVM bits. Normal getter/setter pairs cancel entirely.
pub fn decode_field_multipliers(
    classes: &[ClassFile],
    methods: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    externally_accessible: impl Fn(&str, bool) -> bool,
) -> usize {
    decode_field_multipliers_with_encodings(classes, methods, hierarchy, externally_accessible)
        .len()
}

/// Also return the witnessed encodings keyed by declaring class, JVM name and descriptor.
pub fn decode_field_multipliers_with_encodings(
    classes: &[ClassFile],
    methods: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    externally_accessible: impl Fn(&str, bool) -> bool,
) -> HashMap<(String, String, String), FieldEncoding> {
    let mut fields = Fields {
        hierarchy,
        ids: HashMap::new(),
        widths: Vec::new(),
    };
    for cf in classes {
        for f in &cf.fields {
            let width = match f.descriptor.as_str() {
                "I" => Width::Int,
                "J" => Width::Long,
                _ => continue,
            };
            // Scaling changes only the bits of an access. A volatile field still has
            // exactly the same reads and writes, in the same order.
            if f.constant_value.is_some()
                || externally_accessible(&cf.this_class, f.access_flags.is_static())
            {
                continue;
            }
            fields.ids.insert(
                (&cf.this_class, &f.name, &f.descriptor),
                fields.widths.len(),
            );
            fields.widths.push(width);
        }
    }
    let mut evidence: Vec<_> = fields.widths.iter().map(|_| Evidence::default()).collect();
    let mut copies = HashSet::new();
    for method in methods.iter().flatten() {
        for block in &method.blocks {
            let observe = |e: &IrExpr, evidence: &mut [Evidence]| {
                if let IrExpr::PostIncField { field, .. } | IrExpr::PostIncStatic { field, .. } = e
                    && let Some(id) = fields.id(field)
                {
                    evidence[id].post_increment = true;
                }
                let Some(width) = Width::of_product(e) else {
                    return;
                };
                if let Some((factor, value)) = width.product(e)
                    && obfuscating_factor(factor)
                    && let Some(id) = loaded_field(value).and_then(|f| fields.id(f))
                    && fields.widths[id] == width
                {
                    evidence[id].reads.insert(factor);
                }
            };
            for stmt in &block.stmts {
                if let Some((field, value)) = stored_field(stmt)
                    && let Some(id) = fields.id(field)
                {
                    fields.observe_write(id, value, &mut evidence[id]);
                    let width = fields.widths[id];
                    let (factor, value) = width.product(value).unwrap_or((1, value));
                    if let Some(src) = loaded_field(value).and_then(|f| fields.id(f))
                        && src != id
                        && fields.widths[src] == width
                        && factor & 1 != 0
                    {
                        copies.insert((src, id, factor));
                    }
                }
                for root in stmt_exprs(stmt) {
                    visit_exprs_pub(root, &mut |e| observe(e, &mut evidence));
                }
            }
            term_visit(&block.terminator, &mut |e| observe(e, &mut evidence));
        }
    }
    let codecs = recover_encodings(&mut evidence, &fields.widths, &copies);
    if codecs.iter().all(Option::is_none) {
        return HashMap::new();
    }
    let decoders: HashSet<_> = codecs
        .iter()
        .flatten()
        .map(|c| (c.width, c.decoder))
        .collect();
    let codec = |f: &MemberRef| fields.id(f).and_then(|id| codecs[id]);
    for method in methods.iter_mut().flatten() {
        let mut changed = false;
        for block in &mut method.blocks {
            for stmt in &mut block.stmts {
                for root in stmt_exprs_mut(stmt) {
                    changed |= rewrite_reads(root, &codec);
                }
                if let IrStmt::PutField { field, value, .. } | IrStmt::PutStatic { field, value } =
                    stmt
                    && let Some(c) = codec(field)
                {
                    c.width.scale(value, c.decoder);
                    changed = true;
                }
            }
            let mut rewrite = |e: &mut IrExpr| {
                changed |= rewrite_reads(e, &codec);
            };
            match &mut block.terminator {
                IrTerminator::CondBranch { cond, .. } => rewrite_cond_children(cond, &mut rewrite),
                IrTerminator::Switch { expr, .. }
                | IrTerminator::Return(Some(expr))
                | IrTerminator::Throw(expr) => rewrite(expr),
                _ => {}
            }
        }
        if changed {
            decode_shared_temps(method, &decoders);
            simplify_int_obfuscations(method);
        }
    }
    fields
        .ids
        .iter()
        .filter_map(|(&(owner, name, descriptor), &id)| {
            Some((
                (owner.to_owned(), name.to_owned(), descriptor.to_owned()),
                codecs[id]?,
            ))
        })
        .collect()
}

fn rewrite_reads(e: &mut IrExpr, codec: &impl Fn(&MemberRef) -> Option<FieldEncoding>) -> bool {
    let mut changed = false;
    rewrite_child_exprs(e, &mut |child| changed |= rewrite_reads(child, codec));
    if let Some(c) = loaded_field(e).and_then(codec) {
        c.width.scale(e, c.encoder);
        return true;
    }
    if changed {
        if let Some(width) = Width::of_product(e)
            && let Some(factor) = width.take_factor(e)
        {
            width.scale(e, factor);
        }
    }
    changed
}

/// A JVM dup can save the encoded result before both the field store and an array subscript.
/// Decode its single definition when every use consumes that same decoder.
fn decode_shared_temps(method: &mut IrMethod, decoders: &HashSet<(Width, i64)>) {
    #[derive(Default)]
    struct Uses {
        writes: usize,
        reads: usize,
        decoded: usize,
        factor: Option<(Width, i64)>,
    }
    let mut uses: HashMap<u32, Uses> = HashMap::new();
    let observe = |e: &IrExpr, uses: &mut HashMap<u32, Uses>| {
        if let IrExpr::Temp(id, _) = e {
            uses.entry(*id).or_default().reads += 1;
        } else if let Some(width) = Width::of_product(e)
            && let Some((factor, IrExpr::Temp(id, _))) = width.product(e)
            && decoders.contains(&(width, factor))
        {
            let entry = uses.entry(*id).or_default();
            if *entry.factor.get_or_insert((width, factor)) == (width, factor) {
                entry.decoded += 1;
            }
        }
    };
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignTemp { id, .. } = s {
                uses.entry(*id).or_default().writes += 1;
            }
            for e in stmt_exprs(s) {
                visit_exprs_pub(e, &mut |e| observe(e, &mut uses));
            }
        }
        term_visit(&b.terminator, &mut |e| observe(e, &mut uses));
    }
    let mut normalized = HashMap::new();
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignTemp { id, value, .. } = s {
                let u = &uses[id];
                if u.writes == 1
                    && u.reads == u.decoded
                    && let Some((width, factor)) = u.factor
                    && width.absorbs(value)
                {
                    normalized.insert(*id, (width, factor));
                }
            }
        }
    }
    if normalized.is_empty() {
        return;
    }
    let mut remove_decoder = |e: &mut IrExpr| {
        if let Some(width) = Width::of_product(e)
            && let Some((factor, IrExpr::Temp(id, _))) = width.product(e)
            && normalized.get(id) == Some(&(width, factor))
        {
            width.take_factor(e);
        }
    };
    for b in &mut method.blocks {
        for s in &mut b.stmts {
            // Visit the original parent before its child, so (temp * decoder) * decoder
            // loses exactly the inner factor.
            for e in stmt_exprs_mut(s) {
                visit_exprs_mut(e, &mut remove_decoder);
            }
            if let IrStmt::AssignTemp { id, value, .. } = s
                && let Some((width, factor)) = normalized.get(id)
            {
                width.scale(value, *factor);
            }
        }
        term_visit_mut(&mut b.terminator, &mut remove_decoder);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{IrBlock, IrParam, LocalVar, TypeBucket};
    use lazarus_classfile::{
        AccessFlags, BaseType, ConstantPool, FieldInfo, FieldType, ReturnType,
    };

    fn class(name: &str, parent: &str, fields: Vec<FieldInfo>) -> ClassFile {
        ClassFile {
            minor_version: 0,
            major_version: 50,
            constant_pool: ConstantPool { entries: vec![] },
            access_flags: AccessFlags(0),
            this_class: name.into(),
            super_class: Some(parent.into()),
            interfaces: vec![],
            fields,
            methods: vec![],
            source_file: None,
            signature: None,
            inner_classes: vec![],
        }
    }

    fn binary(op: BinOp, lhs: IrExpr, rhs: IrExpr) -> IrExpr {
        IrExpr::BinOp {
            op,
            ty: lhs.ty(),
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }
    }

    fn method(stmts: Vec<IrStmt>, result: IrExpr) -> IrMethod {
        IrMethod {
            class_name: "Child".into(),
            method_name: "test".into(),
            descriptor: "(I)I".into(),
            is_static: false,
            params: vec![IrParam {
                slot: 1,
                field_type: FieldType::Base(BaseType::Int),
                ir_type: IrType::Int,
            }],
            return_type: ReturnType::Type(FieldType::Base(BaseType::Int)),
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts,
                terminator: IrTerminator::Return(Some(result)),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: Default::default(),
            stack_regs: Default::default(),
            slot_names: Default::default(),
            slot_origins: Default::default(),
        }
    }

    #[test]
    fn inherited_volatile_field_decodes_reads_writes_defaults_and_counter_updates() {
        let field = |owner: &str| MemberRef {
            owner: owner.into(),
            name: "score".into(),
            descriptor: "I".into(),
            is_interface: false,
        };
        let classes = [
            class(
                "Parent",
                "java/lang/Object",
                vec![FieldInfo {
                    access_flags: AccessFlags(AccessFlags::VOLATILE_OR_BRIDGE),
                    name: "score".into(),
                    descriptor: "I".into(),
                    constant_value: None,
                    signature: None,
                }],
            ),
            class("Child", "Parent", vec![]),
        ];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let encode = IrExpr::IntConst(-483578759);
        let decode = IrExpr::IntConst(1394179529);
        let input = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let this = IrExpr::This("Child".into());
        let read = IrExpr::GetField {
            field: field("Child"),
            receiver: Box::new(this.clone()),
            ty: IrType::Int,
        };
        let put = |owner: &str, value: IrExpr| IrStmt::PutField {
            field: field(owner),
            receiver: this.clone(),
            value,
        };
        // Each variable-step update must be enough to recover the field without a setter.
        for (op, field_first) in [
            (BinOp::IAdd, true),
            (BinOp::IAdd, false),
            (BinOp::ISub, true),
        ] {
            let update = |step| {
                if field_first {
                    binary(op, read.clone(), step)
                } else {
                    binary(op, step, read.clone())
                }
            };
            let encoded_step = binary(BinOp::IMul, encode.clone(), input.clone());
            let mut methods = [
                vec![],
                vec![method(
                    vec![put("Child", update(encoded_step))],
                    binary(BinOp::IMul, read.clone(), decode.clone()),
                )],
            ];
            let encodings = decode_field_multipliers_with_encodings(
                &classes,
                &mut methods,
                &hierarchy,
                |_, _| false,
            );
            let declared = ("Parent".into(), "score".into(), "I".into());
            assert_eq!(
                encodings.get(&declared),
                Some(&FieldEncoding {
                    width: Width::Int,
                    encoder: -483578759,
                    decoder: 1394179529,
                })
            );
            let block = &methods[1][0].blocks[0];
            assert_eq!(block.stmts, vec![put("Child", update(input.clone()))]);
            assert_eq!(block.terminator, IrTerminator::Return(Some(read.clone())));
        }
        let stmts = vec![
            put("Parent", IrExpr::IntConst(483578759)), // encoded -1
            put("Child", binary(BinOp::IMul, input.clone(), encode.clone())),
            put("Child", binary(BinOp::IAdd, read.clone(), encode.clone())),
            IrStmt::AssignTemp {
                id: 1,
                ty: IrType::Int,
                value: read.clone(),
            }, // demands original raw bits
        ];
        let mut methods = vec![
            vec![],
            vec![method(stmts, binary(BinOp::IMul, decode, read.clone()))],
        ];
        let original = methods.clone();
        for witness in [0, 2] {
            let mut without_setter = original.clone();
            let block = &mut without_setter[1][0].blocks[0];
            block.stmts = vec![block.stmts[witness].clone()];
            assert_eq!(
                decode_field_multipliers(&classes, &mut without_setter, &hierarchy, |_, _| false),
                1
            );
            assert_eq!(
                without_setter[1][0].blocks[0].terminator,
                IrTerminator::Return(Some(read.clone()))
            );
        }
        assert_eq!(
            decode_field_multipliers(&classes, &mut methods, &hierarchy, |owner, _| owner
                == "Parent"),
            0
        );
        assert_eq!(methods, original);
        assert_eq!(
            decode_field_multipliers(&classes, &mut methods, &hierarchy, |_, _| false),
            1
        );
        let result = &methods[1][0].blocks[0];
        assert_eq!(
            result.stmts,
            vec![
                put("Parent", IrExpr::IntConst(-1)),
                put("Child", input),
                put(
                    "Child",
                    binary(BinOp::IAdd, read.clone(), IrExpr::IntConst(1))
                ),
                IrStmt::AssignTemp {
                    id: 1,
                    ty: IrType::Int,
                    value: binary(BinOp::IMul, read.clone(), encode)
                },
            ]
        );
        assert_eq!(result.terminator, IrTerminator::Return(Some(read)));
    }

    #[test]
    fn inverse_must_be_unique_and_proven_at_the_declared_width() {
        let mut evidence = Evidence::default();
        evidence.writes.insert(3);
        evidence.reads.insert(31);
        assert!(evidence.codec(Width::Int).is_none());
        evidence.reads.insert(-1431655765); // inverse of 3 at 32 bits
        assert!(evidence.codec(Width::Int).is_some());
        assert!(evidence.codec(Width::Long).is_none());
        evidence.reads.insert(-6148914691236517205); // inverse of 3 at 64 bits
        assert!(evidence.codec(Width::Long).is_some());
        evidence.writes.insert(-483578759);
        evidence.reads.insert(1394179529);
        assert!(evidence.codec(Width::Int).is_none());
        evidence.post_increment = true;
        assert!(evidence.codec(Width::Long).is_none());
    }

    #[test]
    fn copies_propagate_a_proven_encoding_only_with_a_matching_inverse() {
        let width = Width::Int;
        let (enc_a, dec_a) = (1478606133, 635858205);
        let (enc_b, dec_b) = (573955873, 700343521);
        let (enc_c, dec_c) = (-1528516159, -1087742399);
        let copies = HashSet::from([
            (0, 1, width.multiply(dec_a, enc_b)),
            (2, 1, width.multiply(dec_c, enc_b)),
            (0, 3, width.multiply(dec_a, enc_b)),
        ]);
        let mut evidence: [Evidence; 4] = Default::default();
        evidence[0].writes.insert(enc_a);
        evidence[1].reads.insert(dec_b);
        evidence[2].writes.insert(enc_c);
        evidence[3].reads.insert(dec_c);
        assert!(
            recover_encodings(&mut evidence, &[width; 4], &copies)
                .iter()
                .all(Option::is_none)
        );

        evidence[0].reads.insert(dec_a);
        let result = recover_encodings(&mut evidence, &[width; 4], &copies);
        let factors: Vec<_> = result
            .into_iter()
            .map(|c| c.map(|c| (c.encoder, c.decoder)))
            .collect();
        assert_eq!(
            factors,
            [
                Some((enc_a, dec_a)),
                Some((enc_b, dec_b)),
                Some((enc_c, dec_c)),
                None
            ]
        );
    }

    #[test]
    fn long_changes_of_representation_wrap_at_64_bits() {
        let decoder = -6148914691236517205;
        let long = IrExpr::Temp(0, IrType::Long);
        let mut scaled = binary(BinOp::LMul, IrExpr::LongConst(3), long.clone());
        Width::Long.scale(&mut scaled, decoder);
        assert_eq!(scaled, long);
        for logical in [i64::MIN, i64::MAX, -1, 0, 1] {
            let mut stored = IrExpr::LongConst(logical.wrapping_mul(3));
            Width::Long.scale(&mut stored, decoder);
            assert_eq!(stored, IrExpr::LongConst(logical));
        }
    }

    #[test]
    fn shared_encoded_temp_changes_only_when_all_uses_decode_it() {
        let factors = HashSet::from([(Width::Int, -1431655765)]);
        let decode = |e| binary(BinOp::IMul, e, IrExpr::IntConst(-1431655765));
        let temp = |id| IrExpr::Temp(id, IrType::Int);
        let save = |id, value| IrStmt::AssignTemp {
            id,
            ty: IrType::Int,
            value,
        };
        let first = save(0, IrExpr::IntConst(9));
        let mut chain = method(
            vec![first.clone(), save(1, decode(temp(0)))],
            decode(decode(temp(1))),
        );
        decode_shared_temps(&mut chain, &factors);
        assert_eq!(
            chain.blocks[0].stmts,
            vec![save(0, IrExpr::IntConst(3)), save(1, decode(temp(0)))]
        );
        assert_eq!(
            chain.blocks[0].terminator,
            IrTerminator::Return(Some(decode(temp(1))))
        );
        let mixed = method(vec![first], binary(BinOp::IAdd, decode(temp(0)), temp(0)));
        let mut actual = mixed.clone();
        decode_shared_temps(&mut actual, &factors);
        assert_eq!(actual, mixed);
    }
}
