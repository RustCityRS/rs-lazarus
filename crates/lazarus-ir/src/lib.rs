pub mod deobf;
pub mod jsr;
pub mod lift;
mod scissor_bounds;
pub mod temps;
pub mod types;
pub mod webs;
pub mod zkm_strings;

pub use deobf::{
    DroppedParamsMap, MethodKey, NonNullSigs, ParamRangeMap, StaticFieldKey, accept_any_host,
    catch_type_covers_opt, clean_sync_self_exception_edges, decode_jagstring_literals,
    deobfuscate_method, find_constant_int_fields, find_non_null_signatures,
    find_non_null_signatures_with_ctor_fields, find_param_int_ranges, find_readonly_params,
    find_static_free_ctors, find_unused_dummy_params, find_zkm_flow_flags,
    fold_constant_int_arrays, fold_post_deobf_opaque_predicates, hoist_field_initializers,
    hoist_late_static_initializers, inline_bitwise_op_wrappers, is_known_non_null_jdk_method,
    simplify_int_obfuscations, strip_dead_class_literal_caches, strip_dead_write_only_fields,
    strip_monitors,
};
pub use lift::{LocalNames, lift_method, lift_method_named};
pub use scissor_bounds::clamp_scissor_bounds;
pub use types::{
    ArrayElemType, BinOp, BlockExceptionEdge, ClassHierarchy, CmpOp, InvokeKind, IrBlock,
    IrCondition, IrError, IrExpr, IrMethod, IrParam, IrStmt, IrTerminator, IrType, LocalVar,
    Result, StackReg, TypeBucket, UnOp,
};
pub use zkm_strings::{ZkmStringStats, decode_zkm_strings};
