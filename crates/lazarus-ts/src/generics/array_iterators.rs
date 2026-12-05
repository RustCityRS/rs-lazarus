//! Infer the type parameter of a cursor that reads elements of its constructor's Object[].

use super::{Arg, Generics, MethodKey, OBJECT, iterators::ITERATOR};
use lazarus_classfile::ClassFile;
use lazarus_ir::{
    ArrayElemType, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, find_readonly_params,
};
use std::collections::{HashMap, HashSet};

const OBJECT_ARRAY: &str = "[Ljava/lang/Object;";

pub(super) struct ArrayIterator {
    field: String,
    /// Constructor descriptor to the argument which supplies the array.
    constructors: HashMap<String, usize>,
}

/// The JVM guarantees a final array field keeps its original array. Its component type
/// at each allocation is therefore also the type of every element this cursor can return.
fn array_element_field<'a>(expr: &'a IrExpr, owner: &str) -> Option<&'a str> {
    let IrExpr::ArrayLoad { array, .. } = expr else {
        return None;
    };
    let IrExpr::GetField {
        field, receiver, ..
    } = array.as_ref()
    else {
        return None;
    };
    (field.owner == owner
        && field.descriptor == OBJECT_ARRAY
        && matches!(receiver.as_ref(), IrExpr::This(_)))
    .then_some(field.name.as_str())
}

fn returned_field(method: &IrMethod) -> Option<&str> {
    let mut field = None;
    for block in &method.blocks {
        if let IrTerminator::Return(Some(expr)) = &block.terminator
            && !matches!(expr, IrExpr::Null)
        {
            let name = array_element_field(expr, &method.class_name)?;
            if field.replace(name).is_some_and(|prev| prev != name) {
                return None;
            }
        }
    }
    field
}

fn constructor_parameter(method: &IrMethod, name: &str) -> Option<usize> {
    let params = find_readonly_params(method);
    let mut param = None;
    for stmt in method.blocks.iter().flat_map(|b| &b.stmts) {
        if let IrStmt::PutField {
            field,
            receiver,
            value,
        } = stmt
            && field.owner == method.class_name
            && field.name == name
            && field.descriptor == OBJECT_ARRAY
        {
            let IrExpr::Local(lv, _) = value else {
                return None;
            };
            let index = *params.get(lv)?;
            let ty = &method.params[index].field_type;
            if !matches!(receiver, IrExpr::This(_))
                || ty.array_dims() != 1
                || ty.referenced_class() != Some(OBJECT)
                || param.replace(index).is_some_and(|prev| prev != index)
            {
                return None;
            }
        }
    }
    param
}

/// The cursor may keep the constructor parameter and read the array's length or elements.
/// A store or an escape through an erased API could write values independent of T.
fn array_is_read_only(
    method: &IrMethod,
    field_name: &str,
    constructor_param: Option<usize>,
) -> bool {
    let slot = constructor_param.map(|i| method.params[i].slot);
    let is_backing_array = |expr: &IrExpr| match expr {
        IrExpr::Local(var, IrType::Array(_)) => Some(var.slot) == slot,
        IrExpr::GetField { field, .. } => {
            field.owner == method.class_name
                && field.name == field_name
                && field.descriptor == OBJECT_ARRAY
        }
        _ => false,
    };
    let read_only = |root: &IrExpr| {
        let mut uses = 0;
        let mut reads = 0;
        lazarus_ir::temps::visit_exprs_pub(root, &mut |expr| {
            if is_backing_array(expr) {
                uses += 1;
            }
            if let IrExpr::ArrayLength(array) | IrExpr::ArrayLoad { array, .. } = expr
                && is_backing_array(array)
            {
                reads += 1;
            }
        });
        uses == reads
    };
    method.blocks.iter().all(|block| {
        block.stmts.iter().all(|stmt| {
            if constructor_param.is_some()
                && let IrStmt::PutField { field, .. } = stmt
                && field.owner == method.class_name
                && field.name == field_name
                && field.descriptor == OBJECT_ARRAY
            {
                // constructor_parameter has already checked both receiver and source.
                return true;
            }
            crate::fields::stmt_exprs(stmt).into_iter().all(read_only)
        }) && crate::fields::term_exprs(&block.terminator)
            .into_iter()
            .all(read_only)
    })
}

pub(super) fn infer(g: &mut Generics, classes: &[ClassFile], methods: &[Vec<IrMethod>]) {
    let supers: HashSet<_> = classes
        .iter()
        .filter_map(|c| c.super_class.as_deref())
        .collect();
    for (cf, methods) in classes.iter().zip(methods) {
        if !cf.interfaces.iter().any(|i| i == ITERATOR)
            || cf.super_class.as_deref() != Some(OBJECT)
            || supers.contains(cf.this_class.as_str())
            || g.bound.contains_key(&cf.this_class)
        {
            continue;
        }
        let Some(field) = methods
            .iter()
            .find(|m| m.method_name == "next" && m.descriptor == "()Ljava/lang/Object;")
            .and_then(returned_field)
        else {
            continue;
        };
        if !cf.fields.iter().any(|f| {
            f.name == field
                && f.descriptor == OBJECT_ARRAY
                && !f.access_flags.is_static()
                && f.access_flags.is_final()
        }) {
            continue;
        }
        let constructors: Option<HashMap<_, _>> = methods
            .iter()
            .filter(|m| m.method_name == "<init>")
            .map(|m| Some((m.descriptor.clone(), constructor_parameter(m, field)?)))
            .collect();
        let Some(constructors) = constructors.filter(|ctors| !ctors.is_empty()) else {
            continue;
        };
        if !methods.iter().all(|m| {
            let param = (m.method_name == "<init>").then(|| constructors[&m.descriptor]);
            array_is_read_only(m, field, param)
        }) {
            continue;
        }
        g.bound.insert(cf.this_class.clone(), OBJECT.to_owned());
        g.iterator_views.insert(cf.this_class.clone());
        g.array_iterators.insert(
            cf.this_class.clone(),
            ArrayIterator {
                field: field.to_owned(),
                constructors,
            },
        );
        for m in methods
            .iter()
            .filter(|m| !m.is_static && m.descriptor.ends_with(")Ljava/lang/Object;"))
        {
            if returned_field(m) == Some(field) {
                g.elem_returns.insert((
                    cf.this_class.clone(),
                    m.method_name.clone(),
                    m.descriptor.clone(),
                ));
            }
        }
    }
}

impl Generics {
    pub fn is_iterator_array_field(&self, owner: &str, name: &str, desc: &str) -> bool {
        desc == OBJECT_ARRAY
            && self
                .array_iterators
                .get(owner)
                .is_some_and(|i| i.field == name)
    }

    pub fn is_iterator_array_param(&self, method: &MethodKey, param: usize) -> bool {
        method.1 == "<init>"
            && self
                .array_iterators
                .get(&method.0)
                .and_then(|i| i.constructors.get(&method.2))
                == Some(&param)
    }

    pub(super) fn iterator_array_read(&self, owner: &str, expr: &IrExpr) -> bool {
        self.array_iterators
            .get(owner)
            .is_some_and(|i| array_element_field(expr, owner) == Some(i.field.as_str()))
    }

    pub(super) fn array_iterator_constructor_arg(&self, expr: &IrExpr) -> Option<Arg> {
        let IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } = expr
        else {
            return None;
        };
        let index = self
            .array_iterators
            .get(class)?
            .constructors
            .get(ctor_desc)?;
        let IrType::Array(elem) = args.get(*index)?.ty() else {
            return None;
        };
        match *elem {
            ArrayElemType::Ref(class) if class != OBJECT => Some(Arg::Class(class)),
            ArrayElemType::Array(inner) => Some(Arg::Array(inner)),
            _ => None,
        }
    }
}
