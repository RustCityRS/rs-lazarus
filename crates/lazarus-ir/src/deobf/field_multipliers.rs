//! Recover integer fields stored as `logical * encoder` and read as `stored * decoder`.
//! Match read and write factors at the field's JVM width, or cancel a common factor on a write-only field.

use std::collections::{HashMap, HashSet};

use lazarus_classfile::{ClassFile, MemberRef};

use super::{rewrite_child_exprs, rewrite_cond_children, simplify_int_obfuscations};
use crate::temps::{
    stmt_exprs, stmt_exprs_mut, term_visit, term_visit_mut, visit_exprs_mut, visit_exprs_pub,
};
use crate::{BinOp, ClassHierarchy, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, UnOp};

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

    /// The multiplicative inverse of an odd factor (Newton's iteration: each step doubles the
    /// correct low bits, from the 3 that `n * n == 1 (mod 8)` gives).
    fn inverse(self, n: i64) -> i64 {
        let mut x = n;
        for _ in 0..5 {
            x = self.multiply(x, 2i64.wrapping_sub(self.multiply(n, x)));
        }
        x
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

    fn negation(self, e: &IrExpr) -> bool {
        matches!(
            (self, e),
            (Self::Int, IrExpr::UnOp { op: UnOp::INeg, .. })
                | (Self::Long, IrExpr::UnOp { op: UnOp::LNeg, .. })
        )
    }

    /// The operands of a sum or difference, through negations.
    fn additive_terms<'e>(self, e: &'e IrExpr, out: &mut Vec<&'e IrExpr>) {
        match e {
            IrExpr::BinOp { op, lhs, rhs, .. }
                if matches!(
                    (self, op),
                    (Self::Int, BinOp::IAdd | BinOp::ISub)
                        | (Self::Long, BinOp::LAdd | BinOp::LSub)
                ) =>
            {
                self.additive_terms(lhs, out);
                self.additive_terms(rhs, out);
            }
            IrExpr::UnOp { operand, .. } if self.negation(e) => self.additive_terms(operand, out),
            _ => out.push(e),
        }
    }

    fn absorbs(self, e: &IrExpr) -> bool {
        match e {
            IrExpr::UnOp { operand, .. } if self.negation(e) => self.absorbs(operand),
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
        // -(x) * f is -(x * f): a negated encoded value such as -(stored * decoder) * encoder.
        if self.negation(e)
            && let IrExpr::UnOp { operand, .. } = e
            && self.absorbs(operand)
        {
            self.scale(operand, factor);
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
    /// Factors of stores that convert another field (`dst = k * src`, `dst = dst + k * src`).
    /// When both fields are encoded, k is the source decoder times the destination encoder, and
    /// a copy each way gives a second inverse pair that belongs to neither field.
    copy_reads: HashSet<i64>,
    copy_writes: HashSet<i64>,
    /// Constants stored or added, odd or even: `logical * encoder` for some plain `logical`.
    literals: HashSet<i64>,
    post_increment: bool,
    /// Some store writes anything but a literal 0.
    nonzero_store: bool,
    /// Includes reads without a multiplier, which do not appear in `reads`.
    has_load: bool,
    /// A nonzero store without an explicit outer encoder, or a conversion from another field.
    has_unfactored_store: bool,
}

/// Factors for translating between a decompiled field and its original bits at a JVM boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldEncoding {
    width: Width,
    pub encoder: i64,
    pub decoder: i64,
}

/// The largest scale a read can fold into its decoder (see [`scaled_factor`]).
const MAX_SCALE_BITS: u32 = 16;

/// An even read factor that can be a decoder times the read's own scale: `stored * (decoder *
/// 512)` reads the field times 512, as `field * 512` folds once the obfuscator has put the
/// decoder in. The scale's factors of two push the top bits out of the decoder, so only an
/// encoder can prove it: their product is the scale.
fn scaled_factor(n: i64) -> bool {
    n != 0 && n & 1 == 0 && n.trailing_zeros() <= MAX_SCALE_BITS && !plain(n)
}

/// The only encoding the witnesses agree on, `Err` when they give more than one. A read
/// witnesses an encoder when their product is 1. Only when none is, a [`scaled_factor`]
/// witnesses a random encoder under which it reads a positive scale of at most 2^16 (`768`
/// for 742's `sunlight`): a random even read lands that close to zero once in 2^16 tries, and
/// a plain field's `x * 3` is no encoder. An exact pair goes first because a constant step
/// witnesses its own negation too (see [`Fields::observe_write`]), which reads a doubled field
/// as `-2`: 742's `flashTicks`.
fn unique_pair(
    width: Width,
    writes: &HashSet<i64>,
    reads: &HashSet<i64>,
) -> Result<Option<FieldEncoding>, ()> {
    let unique = |witness: &dyn Fn(i64, i64) -> bool| {
        let mut found = None;
        for &encoder in writes.iter().filter(|&&n| n & 1 != 0) {
            for _ in reads.iter().filter(|&&read| witness(encoder, read)) {
                let codec = FieldEncoding {
                    width,
                    encoder,
                    decoder: width.inverse(encoder),
                };
                if found.replace(codec).is_some_and(|f| f != codec) {
                    return Err(());
                }
            }
        }
        Ok(found)
    };
    if let Some(codec) = unique(&|encoder, read| width.multiply(encoder, read) == 1)? {
        return Ok(Some(codec));
    }
    if let Some(codec) = unique(&|encoder, read| {
        let scale = width.multiply(encoder, read);
        read & 1 == 0 && scale > 0 && scale <= 1 << MAX_SCALE_BITS && random_factor(width, encoder)
    })? {
        return Ok(Some(codec));
    }
    scaled_write_pair(width, writes, reads)
}

/// The mirror of a scaled read: a store folds the stored value's scale into its encoder, so no
/// write factor is the encoder itself. OSRS 1 writes `mapBuildBaseX = (zoneX - 6) * (encoder *
/// 8)` and a config decoder `contrast = g1() * (encoder * 25)`. A write then witnesses a random
/// read decoder when their product is a scale from 2 to 2^16: a random factor lands there once
/// in 2^16 tries.
fn scaled_write_pair(
    width: Width,
    writes: &HashSet<i64>,
    reads: &HashSet<i64>,
) -> Result<Option<FieldEncoding>, ()> {
    let mut found = None;
    for &decoder in reads.iter().filter(|&&n| random_factor(width, n)) {
        for &write in writes {
            let scale = width.multiply(write, decoder);
            if scale > 1 && scale <= 1 << MAX_SCALE_BITS {
                let codec = FieldEncoding {
                    width,
                    encoder: width.inverse(decoder),
                    decoder,
                };
                if found.replace(codec).is_some_and(|f| f != codec) {
                    return Err(());
                }
            }
        }
    }
    Ok(found)
}

impl Evidence {
    /// With no JVM loads, a factor common to every nonzero store can be taken out of storage.
    /// Reflection and JNI still expose the original bits through the recorded inverse pair.
    fn write_only_codec(&self, width: Width) -> Option<FieldEncoding> {
        if self.has_load
            || self.post_increment
            || !self.nonzero_store
            || self.has_unfactored_store
            || self.writes.len() != 1
        {
            return None;
        }
        let encoder = *self.writes.iter().next()?;
        random_factor(width, encoder).then(|| FieldEncoding {
            width,
            encoder,
            decoder: width.inverse(encoder),
        })
    }

    /// A pair from the field's own accesses wins. Copy factors count only when those give none.
    fn codec(&self, width: Width, with_copies: bool) -> Option<FieldEncoding> {
        if self.post_increment {
            return None;
        }
        match unique_pair(width, &self.writes, &self.reads) {
            Ok(Some(codec)) => Some(codec),
            Err(()) => None,
            Ok(None) if !with_copies => None,
            Ok(None) => {
                let writes = self.writes.union(&self.copy_writes).copied().collect();
                let reads = self.reads.union(&self.copy_reads).copied().collect();
                unique_pair(width, &writes, &reads).ok().flatten()
            }
        }
    }

    /// The one read decoder under which every stored constant and every write factor decodes
    /// to a plain value: `-1844687476` read times `-2014621233` is 52. An unencoded field read
    /// times a large odd constant fails this, since its small constants decode to noise.
    fn literal_codec(&self, width: Width) -> Option<FieldEncoding> {
        if self.post_increment || self.literals.is_empty() {
            return None;
        }
        let passing: Vec<i64> = self
            .reads
            .iter()
            .filter(|&&n| random_factor(width, n))
            .filter(|&&decoder| {
                let decodes = |n: &i64| plain(width.multiply(*n, decoder));
                self.literals.iter().all(decodes) && self.writes.iter().all(decodes)
            })
            .copied()
            .collect();
        // A read at a small scale passes too: OSRS 1 stores the loading percentage (5, 10, ...
        // 100) and also reads it times 3 for the bar's width, a decoder that reads 15 ... 300.
        // The decoder is the one every other passing read is a small multiple of.
        let base = |&decoder: &i64| {
            let encoder = width.inverse(decoder);
            passing.iter().all(|&other| {
                let scale = width.multiply(other, encoder);
                other == decoder || (scale > 1 && scale <= 1 << MAX_SCALE_BITS)
            })
        };
        let [decoder] = passing.iter().copied().filter(base).collect::<Vec<_>>()[..] else {
            return None;
        };
        Some(FieldEncoding {
            width,
            encoder: width.inverse(decoder),
            decoder,
        })
    }
}

impl Evidence {
    /// A field that only ever holds 0 (every store writes a literal 0, or there is none) reads
    /// as 0 under any decoding, so its read factor can go whatever it is. OSRS 1's CollisionMap
    /// `originX` is set to 0 and read `originX * -1742571293` everywhere. Every read must agree
    /// on one random decoder (scaled reads at a small positive scale of it), so a field read
    /// times something unrelated stays as it is.
    fn zero_codec(&self, width: Width) -> Option<FieldEncoding> {
        if self.post_increment || self.nonzero_store {
            return None;
        }
        let mut odd = self.reads.iter().filter(|&&n| n & 1 != 0);
        let decoder = *odd.next()?;
        if odd.next().is_some() || !random_factor(width, decoder) {
            return None;
        }
        let encoder = width.inverse(decoder);
        let consistent = self.reads.iter().all(|&read| {
            let scale = width.multiply(read, encoder);
            read == decoder || (read & 1 == 0 && scale > 0 && scale <= 1 << MAX_SCALE_BITS)
        });
        consistent.then_some(FieldEncoding {
            width,
            encoder,
            decoder,
        })
    }
}

/// Whether a decoded constant is a plausible plain value rather than noise: a random 32-bit
/// product lands this close to zero once in 128 tries, a 64-bit one once in 2^39.
fn plain(v: i64) -> bool {
    v != 0 && v.unsigned_abs() <= 1 << 24
}

/// An obfuscator's factors are random: anything plain (`x * 3`, `x * 15`) is ordinary arithmetic.
fn random_factor(width: Width, n: i64) -> bool {
    obfuscating_factor(n) && !plain(n) && !plain(width.inverse(n))
}

fn obfuscating_factor(n: i64) -> bool {
    n & 1 != 0 && n != 1 && n != -1
}

/// A copy between encoded fields can fold the source decoder and destination encoder into
/// one factor. A proven field reveals the other factor; its inverse still needs a witness.
/// Fields are first proven from their own accesses, so that a pair made of two copy factors
/// (the other field's representation, not a decoding) is the last resort.
fn recover_encodings(
    evidence: &mut [Evidence],
    widths: &[Width],
    copies: &HashSet<(usize, usize, i64)>,
) -> Vec<Option<FieldEncoding>> {
    let mut codecs: Vec<_> = evidence
        .iter()
        .zip(widths)
        .map(|(e, &w)| e.codec(w, false))
        .collect();
    propagate_encodings(&mut codecs, evidence, widths, copies, false);
    let mut found = false;
    for (id, codec) in codecs.iter_mut().enumerate() {
        if codec.is_none() {
            *codec = evidence[id].codec(widths[id], true);
            found |= codec.is_some();
        }
    }
    if found {
        propagate_encodings(&mut codecs, evidence, widths, copies, true);
    }
    // Last resorts for fields still undecided: a copy whose two ends prove each other (the
    // source encoder times the copy factor inverts the destination decoder, up to the copy's
    // scale), then constants, then fields that only ever hold 0.
    loop {
        let mut found = false;
        for &(src, dst, factor) in copies {
            if codecs[src].is_some() || codecs[dst].is_some() {
                continue;
            }
            let width = widths[src];
            let joint: Vec<_> = evidence[src]
                .writes
                .iter()
                .flat_map(|&w| evidence[dst].reads.iter().map(move |&r| (w, r)))
                .filter(|&(w, r)| random_factor(width, w) && random_factor(width, r))
                .filter(|&(w, r)| {
                    // 1 for a plain copy, a small positive scale for a scaled one (OSRS 1's
                    // `radius = soundRadius * 128`: the encoder, the factor and the decoder
                    // multiply to 128)
                    let scale = width.multiply(width.multiply(w, factor), r);
                    scale > 0 && scale <= 1 << MAX_SCALE_BITS
                })
                .take(2)
                .collect();
            let [(encoder, _)] = joint[..] else {
                continue;
            };
            evidence[src].reads.insert(width.inverse(encoder));
            evidence[dst].writes.insert(width.multiply(encoder, factor));
            for id in [src, dst] {
                codecs[id] = evidence[id].codec(width, true);
                found |= codecs[id].is_some();
            }
        }
        for (id, codec) in codecs.iter_mut().enumerate() {
            if codec.is_none() {
                // a copy's destination holds what the source does, not only 0
                let copied_into = copies.iter().any(|&(_, dst, _)| dst == id);
                *codec = evidence[id].literal_codec(widths[id]).or_else(|| {
                    (!copied_into)
                        .then(|| evidence[id].zero_codec(widths[id]))
                        .flatten()
                });
                found |= codec.is_some();
            }
        }
        if !found {
            return codecs;
        }
        propagate_encodings(&mut codecs, evidence, widths, copies, true);
    }
}

fn propagate_encodings(
    codecs: &mut [Option<FieldEncoding>],
    evidence: &mut [Evidence],
    widths: &[Width],
    copies: &HashSet<(usize, usize, i64)>,
    with_copies: bool,
) {
    loop {
        let mut candidates = HashSet::new();
        for &(src, dst, factor) in copies {
            let (id, factors, outer) = match (codecs[src], codecs[dst]) {
                (Some(src_codec), None) => (dst, &mut evidence[dst].writes, src_codec.encoder),
                (None, Some(dst_codec)) => (src, &mut evidence[src].reads, dst_codec.decoder),
                _ => continue,
            };
            let combined = widths[id].multiply(factor, outer);
            if (obfuscating_factor(combined) || scaled_factor(combined)) && factors.insert(combined)
            {
                candidates.insert(id);
            }
        }
        let mut found = false;
        for id in candidates {
            codecs[id] = evidence[id].codec(widths[id], with_copies);
            found |= codecs[id].is_some();
        }
        if !found {
            return;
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

    /// What a store to field `id` writes: the step of a counter update, else the whole value.
    fn written_term<'e>(&self, id: usize, value: &'e IrExpr) -> &'e IrExpr {
        // A counter can have no setter: stored += step * encoder is also a write witness.
        let same_field = |v: &IrExpr| loaded_field(v).and_then(|f| self.id(f)) == Some(id);
        match value {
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
        }
    }

    /// The terms of a written sum that are another field of the same width times a constant:
    /// `dst = k * src`, `dst = dst + k * src`, `dst = x - k * src`. Each `k` is the source
    /// decoder times the destination encoder, as for a copy.
    fn conversions<'e>(&self, id: usize, term: &'e IrExpr) -> Vec<(i64, usize, &'e IrExpr)> {
        let width = self.widths[id];
        let mut terms = Vec::new();
        width.additive_terms(term, &mut terms);
        terms
            .into_iter()
            .filter_map(|term| {
                let (factor, value) = width.product(term)?;
                let src = loaded_field(value).and_then(|f| self.id(f))?;
                (src != id && self.widths[src] == width).then_some((factor, src, term))
            })
            .collect()
    }

    fn observe_write(&self, id: usize, term: &IrExpr, evidence: &mut Evidence) {
        let width = self.widths[id];
        // A sum stores each term times the encoder: `x = tileX * (encoder * 128) + encoder *
        // 64` (a tile centre). Every product's factor witnesses the encoder at its scale.
        let mut terms = Vec::new();
        width.additive_terms(term, &mut terms);
        if terms.len() > 1 {
            for term in terms {
                if let Some((factor, _)) = width.product(term) {
                    if obfuscating_factor(factor) || scaled_factor(factor) {
                        evidence.writes.insert(factor);
                    }
                } else if let Some(constant) = width.literal(term)
                    && constant != 0
                {
                    evidence.literals.insert(constant);
                }
            }
            return;
        }
        if let Some((factor, _)) = width.product(term) {
            if obfuscating_factor(factor) || scaled_factor(factor) {
                evidence.writes.insert(factor);
            }
        } else if let Some(constant) = width.literal(term) {
            if constant != 0 {
                evidence.literals.insert(constant);
            }
            if obfuscating_factor(constant) {
                // javac can fold an encoded +1 or -1 into the literal itself.
                evidence.writes.insert(constant);
                evidence.writes.insert(width.multiply(-1, constant));
            }
        }
    }
}

/// Remove recoverable multipliers from integer field storage. A raw read
/// or write still gets its original JVM bits. Normal getter/setter pairs cancel entirely.
pub fn decode_field_multipliers(
    classes: &[ClassFile],
    methods: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> usize {
    decode_field_multipliers_with_encodings(classes, methods, hierarchy).len()
}

/// Also return the encodings keyed by declaring class, JVM name and descriptor.
/// Reflection and JNI apply them, so code outside the client still sees the original bits.
pub fn decode_field_multipliers_with_encodings(
    classes: &[ClassFile],
    methods: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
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
            if f.constant_value.is_some() {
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
        // Temps assigned once, for a counter update a JVM dup saved before its store.
        let mut temp_defs: HashMap<u32, Option<&IrExpr>> = HashMap::new();
        for stmt in method.blocks.iter().flat_map(|b| &b.stmts) {
            if let IrStmt::AssignTemp { id, value, .. } = stmt {
                temp_defs
                    .entry(*id)
                    .and_modify(|def| *def = None)
                    .or_insert(Some(value));
            }
        }
        for block in &method.blocks {
            // `converted` are a store's `k * src` terms, whose factors go to the copy witnesses.
            let observe = |e: &IrExpr, converted: &[&IrExpr], evidence: &mut [Evidence]| {
                if let Some(id) = loaded_field(e).and_then(|field| fields.id(field)) {
                    evidence[id].has_load = true;
                }
                if let IrExpr::PostIncField { field, .. } | IrExpr::PostIncStatic { field, .. } = e
                    && let Some(id) = fields.id(field)
                {
                    evidence[id].post_increment = true;
                }
                let Some(width) = Width::of_product(e) else {
                    return;
                };
                if let Some((factor, value)) = width.product(e)
                    && (obfuscating_factor(factor) || scaled_factor(factor))
                    && let Some(id) = loaded_field(value).and_then(|f| fields.id(f))
                    && fields.widths[id] == width
                {
                    if !converted.iter().any(|&c| std::ptr::eq(c, e)) {
                        evidence[id].reads.insert(factor);
                    } else if obfuscating_factor(factor) {
                        evidence[id].copy_reads.insert(factor);
                    }
                }
            };
            for stmt in &block.stmts {
                let mut converted = Vec::new();
                if let Some((field, value)) = stored_field(stmt)
                    && let Some(id) = fields.id(field)
                {
                    let width = fields.widths[id];
                    if width.literal(value) != Some(0) {
                        evidence[id].nonzero_store = true;
                        evidence[id].has_unfactored_store |=
                            !width.product(value).is_some_and(|(k, operand)| {
                                obfuscating_factor(k)
                                    && width.literal(operand).is_none()
                                    && loaded_field(operand).is_none()
                            });
                    }
                    let term = fields.written_term(id, value);
                    let conversions = fields.conversions(id, term);
                    if conversions.is_empty() {
                        fields.observe_write(id, term, &mut evidence[id]);
                    }
                    for (factor, src, term) in conversions {
                        converted.push(term);
                        // `radius = soundRadius * k`, k folding a scale (128) in: once one field
                        // is proven, the other's factor is that scale times its own codec.
                        if factor & 1 != 0 || scaled_factor(factor) {
                            copies.insert((src, id, factor));
                        }
                        if obfuscating_factor(factor) {
                            evidence[id].copy_writes.insert(factor);
                        }
                    }
                    // t = f + step; f = t: the step is a write witness as well.
                    if let IrExpr::Temp(temp, _) = value
                        && let Some(&Some(def)) = temp_defs.get(temp)
                    {
                        let step = fields.written_term(id, def);
                        if !std::ptr::eq(step, def) && fields.conversions(id, step).is_empty() {
                            fields.observe_write(id, step, &mut evidence[id]);
                        }
                    }
                    // A plain copy: both fields share one encoding.
                    if let Some(src) = loaded_field(value).and_then(|f| fields.id(f))
                        && src != id
                        && fields.widths[src] == width
                    {
                        copies.insert((src, id, 1));
                    }
                }
                for root in stmt_exprs(stmt) {
                    visit_exprs_pub(root, &mut |e| observe(e, &converted, &mut evidence));
                }
            }
            term_visit(&block.terminator, &mut |e| observe(e, &[], &mut evidence));
        }
    }
    let mut codecs = recover_encodings(&mut evidence, &fields.widths, &copies);
    // A write-only representation needs no decoder witness. It supplies no evidence about other fields.
    for (id, codec) in codecs.iter_mut().enumerate() {
        if codec.is_none() {
            *codec = evidence[id].write_only_codec(fields.widths[id]);
        }
    }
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
            let encodings =
                decode_field_multipliers_with_encodings(&classes, &mut methods, &hierarchy);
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
                decode_field_multipliers(&classes, &mut without_setter, &hierarchy),
                1
            );
            assert_eq!(
                without_setter[1][0].blocks[0].terminator,
                IrTerminator::Return(Some(read.clone()))
            );
        }
        assert_eq!(
            decode_field_multipliers(&classes, &mut methods, &hierarchy),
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
    fn write_only_field_removes_one_consistent_outer_factor() {
        for (width, desc, add, mul, encoder, decoder) in [
            (
                Width::Int,
                "I",
                BinOp::IAdd,
                BinOp::IMul,
                -541870261,
                1285003875,
            ),
            (
                Width::Long,
                "J",
                BinOp::LAdd,
                BinOp::LMul,
                -1712425603,
                5186484758980422613,
            ),
        ] {
            let field = |name: &str| MemberRef {
                owner: "Child".into(),
                name: name.into(),
                descriptor: desc.into(),
                is_interface: false,
            };
            let classes = [class(
                "Child",
                "java/lang/Object",
                ["sink", "source"]
                    .map(|name| FieldInfo {
                        access_flags: AccessFlags(AccessFlags::STATIC),
                        name: name.into(),
                        descriptor: desc.into(),
                        constant_value: None,
                        signature: None,
                    })
                    .into(),
            )];
            let hierarchy = ClassHierarchy::from_classes(&classes);
            let number = |n: i64| match width {
                Width::Int => IrExpr::IntConst(n as i32),
                Width::Long => IrExpr::LongConst(n),
            };
            let put = |value| IrStmt::PutStatic {
                field: field("sink"),
                value,
            };
            let get = |name| IrExpr::GetStatic {
                field: field(name),
                ty: number(0).ty(),
            };
            let input = IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            );
            let input = match width {
                Width::Int => input,
                Width::Long => IrExpr::UnOp {
                    op: UnOp::I2L,
                    operand: Box::new(input),
                    ty: IrType::Long,
                },
            };
            let maximum = if width == Width::Int {
                i64::from(i32::MAX)
            } else {
                i64::MAX
            };
            let sum = binary(add, input.clone(), number(maximum));
            let store = put(binary(mul, sum.clone(), number(encoder)));
            let mut methods = [vec![method(
                vec![
                    put(number(0)),
                    store.clone(),
                    put(binary(mul, number(encoder), input.clone())),
                ],
                IrExpr::IntConst(0),
            )]];
            let codecs =
                decode_field_multipliers_with_encodings(&classes, &mut methods, &hierarchy);
            assert_eq!(
                codecs.get(&("Child".into(), "sink".into(), desc.into())),
                Some(&FieldEncoding {
                    width,
                    encoder,
                    decoder
                })
            );
            assert_eq!(
                methods[0][0].blocks[0].stmts,
                [put(number(0)), put(sum), put(input.clone())]
            );

            let scaled = |factor| put(binary(mul, number(factor), input.clone()));
            for stores in [
                vec![store.clone(), IrStmt::Expr(get("sink"))],
                vec![store.clone(), put(input.clone())],
                vec![store.clone(), scaled(encoder + 2)],
                vec![scaled(3)],
                vec![scaled(encoder + 1)],
                vec![put(binary(mul, number(encoder), get("source")))],
            ] {
                let original = [vec![method(stores, IrExpr::IntConst(0))]];
                let mut methods = original.clone();
                assert_eq!(
                    decode_field_multipliers(&classes, &mut methods, &hierarchy),
                    0
                );
                assert_eq!(methods, original);
            }
            if width == Width::Int {
                let mut methods = [vec![method(
                    vec![store],
                    IrExpr::PostIncStatic {
                        field: field("sink"),
                        delta: 1,
                    },
                )]];
                assert_eq!(
                    decode_field_multipliers(&classes, &mut methods, &hierarchy),
                    0
                );
            }
        }
    }

    #[test]
    fn inverse_must_be_unique_and_proven_at_the_declared_width() {
        let mut evidence = Evidence::default();
        evidence.writes.insert(3);
        evidence.reads.insert(31);
        assert!(evidence.codec(Width::Int, true).is_none());
        evidence.reads.insert(-1431655765); // inverse of 3 at 32 bits
        assert!(evidence.codec(Width::Int, true).is_some());
        assert!(evidence.codec(Width::Long, true).is_none());
        evidence.reads.insert(-6148914691236517205); // inverse of 3 at 64 bits
        assert!(evidence.codec(Width::Long, true).is_some());
        evidence.writes.insert(-483578759);
        evidence.reads.insert(1394179529);
        assert!(evidence.codec(Width::Int, true).is_none());
        evidence.post_increment = true;
        assert!(evidence.codec(Width::Long, true).is_none());
    }

    /// 742's `exactStartX`: written `x * -978482103`, only ever read as `exactStartX *
    /// 407630336`, the decoder times 512 folded into one factor.
    #[test]
    fn a_read_with_a_folded_scale_proves_the_encoder() {
        let field = MemberRef {
            owner: "Child".into(),
            name: "exactStartX".into(),
            descriptor: "I".into(),
            is_interface: false,
        };
        let classes = [class(
            "Child",
            "java/lang/Object",
            vec![FieldInfo {
                access_flags: AccessFlags(0),
                name: "exactStartX".into(),
                descriptor: "I".into(),
                constant_value: None,
                signature: None,
            }],
        )];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let input = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let this = IrExpr::This("Child".into());
        let read = IrExpr::GetField {
            field: field.clone(),
            receiver: Box::new(this.clone()),
            ty: IrType::Int,
        };
        let put = |value| IrStmt::PutField {
            field: field.clone(),
            receiver: this.clone(),
            value,
        };
        let decode = |read_factor| {
            let mut methods = [vec![method(
                vec![put(binary(
                    BinOp::IMul,
                    input.clone(),
                    IrExpr::IntConst(-978482103),
                ))],
                binary(BinOp::IMul, read.clone(), IrExpr::IntConst(read_factor)),
            )]];
            let encodings =
                decode_field_multipliers_with_encodings(&classes, &mut methods, &hierarchy);
            let [method] = &methods[0][..] else {
                unreachable!()
            };
            (encodings, method.blocks[0].clone())
        };

        let (encodings, block) = decode(407630336);
        assert_eq!(
            encodings.get(&("Child".into(), "exactStartX".into(), "I".into())),
            Some(&FieldEncoding {
                width: Width::Int,
                encoder: -978482103,
                decoder: -2054412807,
            })
        );
        assert_eq!(block.stmts, vec![put(input.clone())]);
        assert_eq!(
            block.terminator,
            IrTerminator::Return(Some(binary(
                BinOp::IMul,
                read.clone(),
                IrExpr::IntConst(512)
            )))
        );

        // Any small scale: 742's `sunlight` is read times 768, its encoder times the factor.
        let (_, block) = decode((-2054412807_i32).wrapping_mul(768));
        assert_eq!(
            block.terminator,
            IrTerminator::Return(Some(binary(
                BinOp::IMul,
                read.clone(),
                IrExpr::IntConst(768)
            )))
        );

        // An even factor whose product with the encoder is no small scale proves nothing.
        assert!(decode(407630336 + 1024).0.is_empty());
    }

    #[test]
    fn a_scaled_read_needs_a_random_encoder() {
        let mut evidence = Evidence::default();
        // A plain field: `f = x * 3`, read `f * 1431655766`, which is 2 times 3's inverse.
        evidence.writes.insert(3);
        evidence.reads.insert(1431655766);
        assert!(evidence.codec(Width::Int, false).is_none());
        // The same read beside its exact inverse is one encoding, not two.
        evidence.reads.insert(-1431655765);
        assert_eq!(
            evidence.codec(Width::Int, false).map(|c| c.decoder),
            Some(-1431655765)
        );

        // 742's `flashTicks`: `flashTicks -= 1` witnesses the encoder and its negation, and the
        // field is read times 1, 2 and 5. The exact pair settles it.
        let (encoder, decoder) = (-254772903, 34488041);
        assert_eq!(Width::Int.multiply(encoder, decoder), 1);
        let mut evidence = Evidence::default();
        evidence.writes.extend([encoder, -encoder]);
        evidence.reads.extend([decoder, 2 * decoder, 5 * decoder]);
        assert_eq!(
            evidence.codec(Width::Int, false).map(|c| c.encoder),
            Some(encoder)
        );
        // Without it, the scaled read alone still decodes it, under the positive scale.
        evidence.reads = HashSet::from([2 * decoder]);
        assert_eq!(
            evidence.codec(Width::Int, false).map(|c| c.encoder),
            Some(encoder)
        );
    }

    #[test]
    fn copy_factors_count_only_when_the_fields_own_accesses_give_no_pair() {
        let (encoder, decoder) = (1481912413, -553311243);
        let (copy_in, copy_out) = (1481683301, -96003987); // mutually inverse
        let mut evidence = Evidence::default();
        evidence.copy_writes.insert(copy_in);
        evidence.copy_reads.insert(copy_out);
        assert!(evidence.codec(Width::Int, false).is_none());
        let composite = evidence
            .codec(Width::Int, true)
            .map(|c| (c.encoder, c.decoder));
        assert_eq!(composite, Some((copy_in, copy_out)));
        evidence.writes.insert(encoder);
        evidence.reads.insert(decoder);
        for with_copies in [false, true] {
            let own = evidence
                .codec(Width::Int, with_copies)
                .map(|c| (c.encoder, c.decoder));
            assert_eq!(own, Some((encoder, decoder)));
        }
        evidence.writes.insert(copy_in);
        evidence.reads.insert(copy_out);
        assert!(evidence.codec(Width::Int, true).is_none());
    }

    /// 742's script state `pc` and its gosub frame copy: copies each way between two encoded
    /// fields, plus a constant step in the other field's encoding.
    #[test]
    fn copies_between_encoded_fields_decode_both_fields() {
        let field = |owner: &str, name: &str| MemberRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "I".into(),
            is_interface: false,
        };
        let declare = |name: &str| FieldInfo {
            access_flags: AccessFlags(AccessFlags::STATIC),
            name: name.into(),
            descriptor: "I".into(),
            constant_value: None,
            signature: None,
        };
        let classes = [
            class("State", "java/lang/Object", vec![declare("pc")]),
            class("Frame", "java/lang/Object", vec![declare("pc")]),
            class("Op", "java/lang/Object", vec![declare("jump")]),
        ];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let int = IrExpr::IntConst;
        let get = |owner: &str, name: &str| IrExpr::GetStatic {
            field: field(owner, name),
            ty: IrType::Int,
        };
        let put = |owner: &str, name: &str, value| IrStmt::PutStatic {
            field: field(owner, name),
            value,
        };
        let input = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let (pc_enc, pc_dec) = (1481912413, -553311243);
        let (frame_enc, frame_dec) = (-1137946727, -9202519);
        let (jump_enc, jump_dec) = (573955873, 700343521);
        let mul = |a: i32, b: i32| a.wrapping_mul(b);
        let stmts = vec![
            put(
                "State",
                "pc",
                binary(
                    BinOp::IAdd,
                    get("State", "pc"),
                    binary(BinOp::IMul, input.clone(), int(pc_enc)),
                ),
            ),
            put("Frame", "pc", int(-frame_enc)), // encoded -1
            put(
                "Frame",
                "pc",
                binary(BinOp::IMul, int(mul(pc_dec, frame_enc)), get("State", "pc")),
            ),
            put(
                "State",
                "pc",
                binary(BinOp::IMul, int(mul(frame_dec, pc_enc)), get("Frame", "pc")),
            ),
            put(
                "Op",
                "jump",
                binary(BinOp::IMul, input.clone(), int(jump_enc)),
            ),
            put(
                "State",
                "pc",
                binary(
                    BinOp::IAdd,
                    get("State", "pc"),
                    binary(BinOp::IMul, int(mul(pc_enc, jump_dec)), get("Op", "jump")),
                ),
            ),
        ];
        let result = binary(
            BinOp::IAdd,
            binary(BinOp::IMul, get("State", "pc"), int(pc_dec)),
            binary(BinOp::IMul, int(jump_dec), get("Op", "jump")),
        );
        let mut methods = [vec![], vec![], vec![method(stmts, result)]];
        let encodings = decode_field_multipliers_with_encodings(&classes, &mut methods, &hierarchy);
        let codec = |owner: &str, name: &str| {
            let c = encodings.get(&(owner.into(), name.into(), "I".into()))?;
            Some((c.encoder, c.decoder))
        };
        assert_eq!(
            codec("State", "pc"),
            Some((i64::from(pc_enc), i64::from(pc_dec)))
        );
        assert_eq!(
            codec("Frame", "pc"),
            Some((i64::from(frame_enc), i64::from(frame_dec)))
        );
        let block = &methods[2][0].blocks[0];
        assert_eq!(
            block.stmts,
            vec![
                put(
                    "State",
                    "pc",
                    binary(BinOp::IAdd, get("State", "pc"), input.clone())
                ),
                put("Frame", "pc", int(-1)),
                put("Frame", "pc", get("State", "pc")),
                put("State", "pc", get("Frame", "pc")),
                put("Op", "jump", input),
                put(
                    "State",
                    "pc",
                    binary(BinOp::IAdd, get("State", "pc"), get("Op", "jump"))
                ),
            ]
        );
        assert_eq!(
            block.terminator,
            IrTerminator::Return(Some(binary(
                BinOp::IAdd,
                get("State", "pc"),
                get("Op", "jump")
            )))
        );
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
        let factors = |evidence: &mut [Evidence; 4]| -> Vec<_> {
            recover_encodings(evidence, &[width; 4], &copies)
                .into_iter()
                .map(|c| c.map(|c| (c.encoder, c.decoder)))
                .collect()
        };
        let mut unproven: [Evidence; 4] = Default::default();
        unproven[0].writes.insert(enc_a);
        unproven[2].writes.insert(enc_c);
        unproven[3].reads.insert(dec_c); // not field 3's decoder: the copy from 0 disagrees
        assert_eq!(factors(&mut unproven), [None; 4]);

        let decided = [
            Some((enc_a, dec_a)),
            Some((enc_b, dec_b)),
            Some((enc_c, dec_c)),
            None,
        ];
        // Field 0 proven on its own, or the copy 0 -> 1 proving both its ends.
        for source_read in [true, false] {
            let mut evidence: [Evidence; 4] = Default::default();
            evidence[0].writes.insert(enc_a);
            evidence[1].reads.insert(dec_b);
            evidence[2].writes.insert(enc_c);
            evidence[3].reads.insert(dec_c);
            if source_read {
                evidence[0].reads.insert(dec_a);
            }
            assert_eq!(factors(&mut evidence), decided);
        }
    }

    #[test]
    fn constants_decode_a_field_only_under_one_plain_making_decoder() {
        let width = Width::Int;
        let (encoder, decoder) = (-277668544_i64, 1357474757_i64); // 1000000, as 742 stores it
        assert_eq!(width.multiply(width.inverse(decoder), decoder), 1);
        assert_eq!(Width::Long.multiply(Width::Long.inverse(3), 3), 1);
        let mut evidence = Evidence::default();
        evidence.reads.insert(decoder);
        evidence.literals.insert(encoder);
        let found = evidence
            .literal_codec(width)
            .map(|c| (c.encoder, c.decoder));
        assert_eq!(found, Some((width.inverse(decoder), decoder)));
        assert_eq!(width.multiply(encoder, decoder), 1000000);
        // A small constant decodes to noise under a large odd factor: no encoding.
        evidence.literals.insert(5);
        assert!(evidence.literal_codec(width).is_none());
        evidence.literals.remove(&5);
        // Ordinary arithmetic such as x * 3 is no decoder, though 3 keeps constants plain.
        let mut small = Evidence::default();
        small.reads.insert(3);
        small.literals.insert(-91);
        assert!(small.literal_codec(width).is_none());
        // A second decoder that also makes every constant plain is ambiguous.
        evidence.reads.insert(width.multiply(decoder, -1));
        assert!(evidence.literal_codec(width).is_none());
    }

    #[test]
    fn a_negated_encoded_value_decodes_inside_the_negation() {
        // 742's WaveStream: step = -(step * 1), stored encoded, reads as -(step * enc) * dec.
        let (encoder, decoder) = (1151273631, -274099873);
        let step = IrExpr::Temp(0, IrType::Int);
        let neg = |operand| IrExpr::UnOp {
            op: UnOp::INeg,
            operand: Box::new(operand),
            ty: IrType::Int,
        };
        let mut value = neg(binary(BinOp::IMul, step.clone(), IrExpr::IntConst(encoder)));
        Width::Int.scale(&mut value, decoder);
        assert_eq!(value, neg(step));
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

    /// OSRS 1's `mapBuildBaseX = (zoneX - 6) * 8` stores `x * (encoder * 8)`, and a config
    /// decoder's `contrast = g1() * 25` stores `x * (encoder * 25)`: no write is the encoder
    /// itself, but each times the read decoder is the store's scale.
    #[test]
    fn a_write_with_a_folded_scale_proves_the_decoder() {
        let (encoder, decoder) = (-978482103, -2054412807);
        assert_eq!(Width::Int.multiply(encoder, decoder), 1);
        for scale in [8, 25, 128] {
            let mut evidence = Evidence::default();
            evidence.writes.insert(Width::Int.multiply(encoder, scale));
            evidence.reads.insert(decoder);
            assert_eq!(
                evidence.codec(Width::Int, false),
                Some(FieldEncoding {
                    width: Width::Int,
                    encoder,
                    decoder
                }),
                "scale {scale}"
            );
        }
        // A plain field: `f = x * 6`, read times a random constant whose product with 6 is no
        // small scale, proves nothing.
        let mut evidence = Evidence::default();
        evidence.writes.insert(6);
        evidence.reads.insert(decoder);
        assert!(evidence.codec(Width::Int, false).is_none());
        // Two decoders a scaled write could witness are no encoding.
        let mut evidence = Evidence::default();
        evidence.writes.insert(Width::Int.multiply(encoder, 8));
        evidence
            .reads
            .extend([decoder, Width::Int.multiply(decoder, -1)]);
        evidence.writes.insert(Width::Int.multiply(encoder, -16));
        assert!(evidence.codec(Width::Int, false).is_none());
    }

    /// OSRS 1's CollisionMap `originX` is only ever set to 0 and read `originX * -1742571293`.
    #[test]
    fn a_field_that_only_holds_zero_drops_its_read_factor() {
        let decoder = -1742571293;
        let mut evidence = Evidence::default();
        evidence
            .reads
            .extend([decoder, Width::Int.multiply(decoder, 128)]);
        let codec = evidence.zero_codec(Width::Int).unwrap();
        assert_eq!(codec.decoder, decoder);
        assert_eq!(Width::Int.multiply(codec.encoder, decoder), 1);
        // A store of anything else, or a read that agrees with no single decoder, keeps it.
        evidence.nonzero_store = true;
        assert!(evidence.zero_codec(Width::Int).is_none());
        evidence.nonzero_store = false;
        evidence.reads.insert(3);
        assert!(evidence.zero_codec(Width::Int).is_none());
        let mut evidence = Evidence::default();
        evidence.reads.insert(decoder);
        evidence.post_increment = true;
        assert!(evidence.zero_codec(Width::Int).is_none());
    }

    /// OSRS 1 stores the loading percentage (5 ... 100) as literals and reads it both as itself
    /// and times 3 (the bar's width): both decoders turn every literal plain, and the one the
    /// other is a small multiple of is the field's.
    #[test]
    fn constants_pick_the_decoder_a_scaled_read_is_a_multiple_of() {
        let (encoder, decoder) = (-978482103, -2054412807);
        let mut evidence = Evidence::default();
        for percent in [5, 10, 20, 30, 100] {
            evidence
                .literals
                .insert(Width::Int.multiply(encoder, percent));
        }
        evidence
            .reads
            .extend([decoder, Width::Int.multiply(decoder, 3)]);
        assert_eq!(
            evidence.literal_codec(Width::Int).map(|c| c.decoder),
            Some(decoder)
        );
    }

    /// A tile centre stores `tileX * (encoder * 128) + encoder * 64`: the product in the sum is
    /// the write witness, and the store decodes to `tileX * 128 + 64`.
    #[test]
    fn a_summed_store_witnesses_its_scaled_terms() {
        let field = MemberRef {
            owner: "Child".into(),
            name: "x".into(),
            descriptor: "I".into(),
            is_interface: false,
        };
        let classes = [class(
            "Child",
            "java/lang/Object",
            vec![FieldInfo {
                access_flags: AccessFlags(0),
                name: "x".into(),
                descriptor: "I".into(),
                constant_value: None,
                signature: None,
            }],
        )];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let (encoder, decoder) = (-978482103, -2054412807);
        let input = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let this = IrExpr::This("Child".into());
        let read = IrExpr::GetField {
            field: field.clone(),
            receiver: Box::new(this.clone()),
            ty: IrType::Int,
        };
        let put = |value| IrStmt::PutField {
            field: field.clone(),
            receiver: this.clone(),
            value,
        };
        let mut methods = [vec![method(
            vec![put(binary(
                BinOp::IAdd,
                binary(
                    BinOp::IMul,
                    input.clone(),
                    IrExpr::IntConst(Width::Int.multiply(encoder, 128) as i32),
                ),
                IrExpr::IntConst(Width::Int.multiply(encoder, 64) as i32),
            ))],
            binary(BinOp::IMul, read.clone(), IrExpr::IntConst(decoder as i32)),
        )]];
        let encodings = decode_field_multipliers_with_encodings(&classes, &mut methods, &hierarchy);
        assert_eq!(
            encodings
                .get(&("Child".into(), "x".into(), "I".into()))
                .map(|c| c.decoder),
            Some(decoder)
        );
        let block = &methods[0][0].blocks[0];
        assert_eq!(
            block.stmts,
            vec![put(binary(
                BinOp::IAdd,
                binary(BinOp::IMul, input.clone(), IrExpr::IntConst(128)),
                IrExpr::IntConst(64),
            ))]
        );
        assert_eq!(block.terminator, IrTerminator::Return(Some(read)));
    }
}
