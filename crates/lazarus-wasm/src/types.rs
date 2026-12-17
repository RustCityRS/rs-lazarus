//! WasmGC types: one rec group holding the array types, an exception struct for JDK exceptions,
//! a struct and a vtable struct per class, and every function type.
//!
//! A class struct is `(sub $super (struct (field $vtable (ref $vt_C)) instance-fields...))`. Its
//! vtable is `(sub $vt_super (struct (field i32 class-id) slots...))`, with a slot only for calls
//! that really dispatch to more than one method. One rec group keeps two classes with the same
//! fields distinct for `ref.test`.

use std::collections::{BTreeMap, HashMap};

use lazarus_classfile::{
    BaseType, FieldType as JType, ReturnType, parse_field_descriptor, parse_method_descriptor,
};
use lazarus_ir::{ArrayElemType, IrType};
use wasm_encoder::{
    AbstractHeapType, ArrayType, CompositeInnerType, CompositeType, FieldType, FuncType, HeapType,
    RefType, StorageType, StructType, SubType, TypeSection, ValType,
};

use crate::prog::{MKey, Prog, Reach};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Struct,
    Array,
    Func,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum ArrKind {
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    Any,
    U8,
    U16,
}

/// One-based kind codes shared with the JS glue's array tables.
pub const ARR_KINDS: [ArrKind; 9] = [
    ArrKind::I8,
    ArrKind::I16,
    ArrKind::I32,
    ArrKind::I64,
    ArrKind::F32,
    ArrKind::F64,
    ArrKind::Any,
    ArrKind::U8,
    ArrKind::U16,
];

pub fn abs_heap(ty: AbstractHeapType) -> HeapType {
    HeapType::Abstract { shared: false, ty }
}

pub fn anyref() -> ValType {
    ValType::Ref(RefType::ANYREF)
}

pub fn nullref() -> RefType {
    RefType {
        nullable: true,
        heap_type: abs_heap(AbstractHeapType::None),
    }
}

pub fn ref_null(idx: u32) -> ValType {
    ValType::Ref(RefType {
        nullable: true,
        heap_type: HeapType::Concrete(idx),
    })
}

pub fn ref_nn(idx: u32) -> ValType {
    ValType::Ref(RefType {
        nullable: false,
        heap_type: HeapType::Concrete(idx),
    })
}

pub fn arr_kind(elem: &ArrayElemType) -> ArrKind {
    match elem {
        ArrayElemType::Boolean => ArrKind::U8,
        ArrayElemType::Byte => ArrKind::I8,
        ArrayElemType::Short => ArrKind::I16,
        ArrayElemType::Char => ArrKind::U16,
        ArrayElemType::Int => ArrKind::I32,
        ArrayElemType::Long => ArrKind::I64,
        ArrayElemType::Float => ArrKind::F32,
        ArrayElemType::Double => ArrKind::F64,
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => ArrKind::Any,
    }
}

fn jtype_elem(t: &JType) -> ArrayElemType {
    ArrayElemType::from_field_type(t)
}

pub struct Types {
    defs: Vec<Option<SubType>>,
    pub sup: Vec<Option<u32>>,
    pub kind: Vec<Kind>,
    funcs: HashMap<(Vec<ValType>, Vec<ValType>), u32>,
    pub arrays: BTreeMap<ArrKind, u32>,
    pub java_exc: u32,
    /// Every class struct and vtable descends from these: `$Object` holds the vtable, whose
    /// first field is the class id.
    pub object: u32,
    pub vt_object: u32,
    pub structs: BTreeMap<String, u32>,
    pub vtables: BTreeMap<String, u32>,
    pub class_ids: BTreeMap<String, i32>,
    /// Instance fields, inherited first: `(name, descriptor, type)`; struct field = 1 + position.
    pub fields: BTreeMap<String, Vec<(String, String, ValType)>>,
    /// Vtable slots, inherited first: `(slot root key, function type)`; vtable field = 1 + position.
    pub slots: BTreeMap<String, Vec<(MKey, u32)>>,
}

impl Types {
    fn reserve(&mut self, kind: Kind, sup: Option<u32>) -> u32 {
        self.defs.push(None);
        self.sup.push(sup);
        self.kind.push(kind);
        (self.defs.len() - 1) as u32
    }

    fn set(&mut self, idx: u32, is_final: bool, inner: CompositeInnerType) {
        let sup = self.sup[idx as usize];
        self.defs[idx as usize] = Some(SubType {
            is_final,
            supertype_idxs: sup.into_iter().collect(),
            composite_type: CompositeType {
                inner,
                shared: false,
                descriptor: None,
                describes: None,
            },
        });
    }

    pub fn func(&mut self, params: &[ValType], results: &[ValType]) -> u32 {
        let k = (params.to_vec(), results.to_vec());
        if let Some(&i) = self.funcs.get(&k) {
            return i;
        }
        let i = self.reserve(Kind::Func, None);
        self.set(
            i,
            true,
            CompositeInnerType::Func(FuncType::new(
                params.iter().copied(),
                results.iter().copied(),
            )),
        );
        self.funcs.insert(k, i);
        i
    }

    pub fn arr(&self, k: ArrKind) -> u32 {
        self.arrays[&k]
    }

    pub fn class_ref(&self, c: &str) -> ValType {
        match self.structs.get(c) {
            Some(&i) => ref_null(i),
            None => anyref(),
        }
    }

    pub fn val_of_jtype(&self, t: &JType) -> ValType {
        match t {
            JType::Base(BaseType::Long) => ValType::I64,
            JType::Base(BaseType::Float) => ValType::F32,
            JType::Base(BaseType::Double) => ValType::F64,
            JType::Base(_) => ValType::I32,
            JType::Object(c) => self.class_ref(c),
            JType::Array(inner) => ref_null(self.arr(arr_kind(&jtype_elem(inner)))),
        }
    }

    pub fn val_of_desc(&self, desc: &str) -> ValType {
        self.val_of_jtype(&parse_field_descriptor(desc).expect("field descriptor"))
    }

    pub fn val_of_ir(&self, t: &IrType) -> ValType {
        match t {
            IrType::Int => ValType::I32,
            IrType::Long => ValType::I64,
            IrType::Float => ValType::F32,
            IrType::Double => ValType::F64,
            IrType::Ref(c) => self.class_ref(c),
            IrType::Uninitialized { class, .. } => self.class_ref(class),
            IrType::Array(elem) => ref_null(self.arr(arr_kind(elem))),
            IrType::Null | IrType::Void => anyref(),
        }
    }

    /// The type of a value loaded from an array of `elem`.
    pub fn elem_val(&self, elem: &ArrayElemType) -> ValType {
        match elem {
            ArrayElemType::Long => ValType::I64,
            ArrayElemType::Float => ValType::F32,
            ArrayElemType::Double => ValType::F64,
            ArrayElemType::Ref(c) => self.class_ref(c),
            ArrayElemType::Array(inner) => ref_null(self.arr(arr_kind(inner))),
            _ => ValType::I32,
        }
    }

    /// The type an array of this kind stores (sub-int kinds take an i32).
    pub fn storage_val(&self, k: ArrKind) -> ValType {
        match k {
            ArrKind::I8 | ArrKind::U8 | ArrKind::I16 | ArrKind::U16 | ArrKind::I32 => ValType::I32,
            ArrKind::I64 => ValType::I64,
            ArrKind::F32 => ValType::F32,
            ArrKind::F64 => ValType::F64,
            ArrKind::Any => anyref(),
        }
    }

    /// Parameters (with `this` of `this_class` for an instance method) and result of a method.
    pub fn method_sig(
        &self,
        this_class: Option<&str>,
        desc: &str,
    ) -> (Vec<ValType>, Option<ValType>) {
        let md = parse_method_descriptor(desc).expect("method descriptor");
        let mut params: Vec<ValType> = this_class.map(|c| self.class_ref(c)).into_iter().collect();
        params.extend(md.params.iter().map(|p| self.val_of_jtype(p)));
        let ret = match &md.ret {
            ReturnType::Void => None,
            ReturnType::Type(t) => Some(self.val_of_jtype(t)),
        };
        (params, ret)
    }

    pub fn is_sub_heap(&self, a: HeapType, b: HeapType) -> bool {
        use AbstractHeapType as A;
        if a == b {
            return true;
        }
        let any_side = |h: HeapType| match h {
            HeapType::Abstract { ty, .. } => {
                matches!(ty, A::Any | A::Eq | A::Struct | A::Array | A::I31 | A::None)
            }
            HeapType::Concrete(i) | HeapType::Exact(i) => self.kind[i as usize] != Kind::Func,
        };
        match (a, b) {
            (_, HeapType::Abstract { ty: A::Any, .. }) => any_side(a),
            (HeapType::Abstract { ty: A::None, .. }, _) => any_side(b),
            (
                HeapType::Abstract {
                    ty: A::NoExtern, ..
                },
                HeapType::Abstract { ty: A::Extern, .. },
            ) => true,
            (
                HeapType::Abstract {
                    ty: A::Struct | A::Array | A::I31,
                    ..
                },
                HeapType::Abstract { ty: A::Eq, .. },
            ) => true,
            (HeapType::Concrete(i), HeapType::Abstract { ty, .. }) => matches!(
                (self.kind[i as usize], ty),
                (Kind::Struct, A::Eq | A::Struct)
                    | (Kind::Array, A::Eq | A::Array)
                    | (Kind::Func, A::Func)
            ),
            (HeapType::Concrete(i), HeapType::Concrete(j)) => {
                let mut cur = Some(i);
                while let Some(c) = cur {
                    if c == j {
                        return true;
                    }
                    cur = self.sup[c as usize];
                }
                false
            }
            _ => false,
        }
    }

    pub fn is_sub(&self, a: RefType, b: RefType) -> bool {
        (!a.nullable || b.nullable) && self.is_sub_heap(a.heap_type, b.heap_type)
    }

    pub fn build(prog: &Prog, reach: &Reach) -> Types {
        let mut t = Types {
            defs: Vec::new(),
            sup: Vec::new(),
            kind: Vec::new(),
            funcs: HashMap::new(),
            arrays: BTreeMap::new(),
            java_exc: 0,
            object: 0,
            vt_object: 0,
            structs: BTreeMap::new(),
            vtables: BTreeMap::new(),
            class_ids: BTreeMap::new(),
            fields: BTreeMap::new(),
            slots: BTreeMap::new(),
        };
        for k in ARR_KINDS {
            let i = t.reserve(Kind::Array, None);
            t.arrays.insert(k, i);
        }
        t.java_exc = t.reserve(Kind::Struct, None);
        t.object = t.reserve(Kind::Struct, None);
        t.vt_object = t.reserve(Kind::Struct, None);

        // superclasses before subclasses
        let mut classes: Vec<&str> = prog
            .classes
            .keys()
            .copied()
            .filter(|c| prog.is_object_class(c))
            .collect();
        classes.sort_by_key(|c| (prog.ancestors(c).len(), c.to_string()));
        for (id, c) in classes.iter().enumerate() {
            let sup = prog
                .super_of(c)
                .and_then(|s| t.structs.get(s).copied())
                .or(Some(t.object));
            let s = t.reserve(Kind::Struct, sup);
            t.structs.insert(c.to_string(), s);
            t.class_ids.insert(c.to_string(), id as i32);
        }
        for c in &classes {
            let sup = prog
                .super_of(c)
                .and_then(|s| t.vtables.get(s).copied())
                .or(Some(t.vt_object));
            let v = t.reserve(Kind::Struct, sup);
            t.vtables.insert(c.to_string(), v);
        }

        // Separate indices in the same rec group keep byte[] and boolean[] (likewise
        // short[] and char[]) distinct for ref.test and ref.cast despite identical storage.
        for k in ARR_KINDS {
            let st = match k {
                ArrKind::I8 | ArrKind::U8 => StorageType::I8,
                ArrKind::I16 | ArrKind::U16 => StorageType::I16,
                _ => StorageType::Val(t.storage_val(k)),
            };
            let idx = t.arrays[&k];
            t.set(
                idx,
                true,
                CompositeInnerType::Array(ArrayType(FieldType {
                    element_type: st,
                    mutable: true,
                })),
            );
        }
        let je = t.java_exc;
        t.set(
            je,
            true,
            CompositeInnerType::Struct(StructType {
                fields: Box::new([FieldType {
                    element_type: StorageType::Val(ValType::I32),
                    mutable: false,
                }]),
            }),
        );

        let (o, vo) = (t.object, t.vt_object);
        t.set(
            o,
            false,
            CompositeInnerType::Struct(StructType {
                fields: Box::new([FieldType {
                    element_type: StorageType::Val(ref_nn(vo)),
                    mutable: false,
                }]),
            }),
        );
        t.set(
            vo,
            false,
            CompositeInnerType::Struct(StructType {
                fields: Box::new([FieldType {
                    element_type: StorageType::Val(ValType::I32),
                    mutable: false,
                }]),
            }),
        );

        // fields and slots, inherited first
        for c in &classes {
            let cls = prog.class(c).unwrap();
            let mut fields = prog
                .super_of(c)
                .and_then(|s| t.fields.get(s).cloned())
                .unwrap_or_default();
            for f in cls.fields.iter().filter(|f| !f.is_static()) {
                let vt = t.val_of_desc(&f.descriptor);
                fields.push((f.name.clone(), f.descriptor.clone(), vt));
            }
            t.fields.insert(c.to_string(), fields);

            let mut slots = prog
                .super_of(c)
                .and_then(|s| t.slots.get(s).cloned())
                .unwrap_or_default();
            for vs in reach.vslots.iter().filter(|k| k.0 == *c) {
                let (params, ret) = t.method_sig(Some(c), &vs.2);
                let fty = t.func(&params, &ret.into_iter().collect::<Vec<_>>());
                slots.push((vs.clone(), fty));
            }
            t.slots.insert(c.to_string(), slots);
        }
        for c in &classes {
            let is_final = !prog.has_subclasses(c);
            let s = t.structs[*c];
            let v = t.vtables[*c];
            let mut fs = vec![FieldType {
                element_type: StorageType::Val(ref_nn(v)),
                mutable: false,
            }];
            fs.extend(t.fields[*c].iter().map(|(_, _, vt)| FieldType {
                element_type: StorageType::Val(*vt),
                mutable: true,
            }));
            t.set(
                s,
                is_final,
                CompositeInnerType::Struct(StructType { fields: fs.into() }),
            );
            let mut vf = vec![FieldType {
                element_type: StorageType::Val(ValType::I32),
                mutable: false,
            }];
            vf.extend(t.slots[*c].iter().map(|(_, fty)| FieldType {
                element_type: StorageType::Val(ref_nn(*fty)),
                mutable: false,
            }));
            t.set(
                v,
                is_final,
                CompositeInnerType::Struct(StructType { fields: vf.into() }),
            );
        }
        t
    }

    /// How many types the rec group holds: the index of the first type after it.
    pub fn len(&self) -> u32 {
        self.defs.len() as u32
    }

    /// Whether the rec group holds no types yet.
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// The rec group, then `extra` function types each on its own: those match types defined
    /// outside the module (WebAssembly.JSTag's `(func (param externref))`).
    pub fn encode_with(&self, section: &mut TypeSection, extra: &[FuncType]) {
        self.encode(section);
        for f in extra {
            section.ty().func_type(f);
        }
    }

    pub fn encode(&self, section: &mut TypeSection) {
        let defs: Vec<SubType> = self
            .defs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                d.clone()
                    .unwrap_or_else(|| panic!("type {i} was reserved but never defined"))
            })
            .collect();
        section.ty().rec(defs);
    }
}
