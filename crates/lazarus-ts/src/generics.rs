//! Generic containers.
//!
//! The clients predate Java generics: a linked list, hash table or cache stores values of one
//! base class and hands them back as that class, and its users cast what they get back to the
//! class they put in (`(Model) cache.find(id)`). Written by hand, such a container is a generic
//! class, `LruCache<T extends Linkable2 = Linkable2>`, its holders say what they hold
//! (`LruCache<Model>`) and the casts go. This pass finds both:
//!
//! - A *container* is a class with no subclasses (and no superclass but `Object`) whose instance
//!   methods take and return one *node* class (a class with subclasses), or `Object` (a cache of
//!   anything): those parameters and returns are its type parameter `T`. So is a *view*, a class
//!   that holds a container and hands out what is in it (an iterator).
//! - A container's own fields, parameters and returns that hold containers of what it holds are
//!   `T` containers too (`history: LinkList2<T>`, `spliceFrom(other: SharedPtrList<T>)`, an
//!   iterator's `deque: SharedPtrList<T>`). Through an instance they hold what that instance's
//!   argument says: `new Iterator(list)` iterates over what `list` holds.
//! - Every place that holds containers (a field, local, parameter, return value, or array of
//!   them) is grouped with every place its value moves to or comes from, and each group has a type
//!   variable, shared with the groups an instance ties it to. A type variable whose containers
//!   never go where they are not typed as containers gets a type argument when everything put
//!   into them is of one narrower class (or the `T` of the container class it lives in). What is
//!   put in counts by the type the emitted code gives it: a value taken out of a typed container
//!   is of its type argument.
//!
//! The emitter then declares the holders with their argument, a cast of what a typed container
//! hands out to a class its argument already is disappears, and a container's own code says `T`.
//! A container whose own code puts something that is not its `T` into one of its `T` containers
//! keeps those as plain containers.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lazarus_classfile::{
    ClassFile, FieldType, MemberRef, ReturnType, parse_field_descriptor, parse_method_descriptor,
};
use lazarus_ir::{
    ArrayElemType, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, LocalVar, StackReg,
    find_readonly_params,
};

mod array_iterators;
mod collections;
pub(crate) mod comparable;
mod iterators;
mod pairs;
pub(crate) mod signatures;
pub use collections::{ENTRY, jdk_collection, jdk_collection_subtype, map_or_entry};
use iterators::ITERATOR;
pub use pairs::pair_param_ts;

type MethodKey = (String, String, String);

pub const OBJECT: &str = "java/lang/Object";

/// A place that holds a value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Loc {
    /// declaring class, name, descriptor
    Field(String, String, String),
    Local(MethodKey, LocalVar),
    Temp(MethodKey, u32),
    Stack(MethodKey, StackReg),
    Return(MethodKey),
}

/// The type argument of the containers a place holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    Class(String),
    /// A JDK collection used as another collection's element or as a map key/value.
    Parameterized {
        class: String,
        arg: Box<Arg>,
    },
    Array(Box<ArrayElemType>),
    /// Arguments of a JDK map, its entries, or a collection view of those entries.
    Map {
        key: Option<Box<Arg>>,
        value: Option<Box<Arg>>,
    },
    /// The two arguments of a pair, in the order of the constructor parameters.
    Pair {
        class: String,
        parts: [Option<String>; 2],
    },
    /// the type parameter of the container class the place is in
    Var,
}

impl Arg {
    pub(super) fn ir_type(&self) -> Option<IrType> {
        match self {
            Arg::Class(c) => Some(IrType::Ref(c.clone())),
            Arg::Array(elem) => Some(IrType::Array(elem.clone())),
            _ => None,
        }
    }
}

#[derive(Default)]
pub struct Generics {
    /// container class -> what it holds (the bound of its `T`; `java/lang/Object` for anything)
    pub bound: HashMap<String, String>,
    /// Classes with two erased component fields, in constructor argument order.
    pub pairs: HashMap<String, [String; 2]>,
    /// Classes and interfaces that directly declare a known Comparable operand type.
    pub comparable_args: HashMap<String, FieldType>,
    /// Classes and interfaces that directly declare a known Comparator operand type.
    pub comparator_args: HashMap<String, FieldType>,
    comparator_delegates: HashMap<String, MemberRef>,
    pub(crate) signature_members: signatures::Members,
    declared_supertypes: HashMap<String, HashMap<String, Arg>>,
    elem_params: HashMap<MethodKey, BTreeSet<usize>>,
    elem_returns: HashSet<MethodKey>,
    args: HashMap<Loc, Arg>,
    /// Type arguments established by tracking known JDK allocations and their views.
    jdk_collections: HashMap<Loc, Arg>,
    nested_arguments: HashMap<Loc, Arg>,
    opaque: BTreeSet<String>,
    /// locals of a container's methods that only ever hold its `T` (and parameters that are `T`
    /// and never assigned)
    var_locals: HashSet<Loc>,
    /// instance fields and method returns that are their class's `T` containers
    parametric_fields: HashSet<(String, String, String)>,
    parametric_returns: HashSet<MethodKey>,
    /// Implementations whose erased Iterator.next was traced back to their collection.
    iterator_views: HashSet<String>,
    array_iterators: HashMap<String, array_iterators::ArrayIterator>,
    /// Concrete element types proven from next() across all dispatch targets.
    iterator_elements: HashMap<String, Arg>,
    list_iterator_elements: HashMap<String, Arg>,
    /// Internal interfaces which only redeclare the erased Java iteration protocol.
    iteration_aliases: HashMap<String, &'static str>,
    /// Static contracts reconstructed from checked setter/add bridges on a JDK list subclass.
    list_declarations: HashMap<String, Arg>,
    /// Queue subclasses whose element methods and array snapshots have the same T.
    queue_contracts: HashSet<String>,
    /// Object-bound generic cursors whose emitted next() already has return type T.
    iterator_parameter_contracts: HashSet<String>,
    suspending_cursors: HashSet<String>,
    suspending_factory_cursors: HashSet<String>,
    /// Element argument proven across all returns of an iterator() factory.
    iterator_factories: HashMap<String, Arg>,
    /// Factories which can return the same cursor to two independently held iterators.
    shared_iterator_factories: HashSet<String>,
    /// Shared factories which restore their cursor to the start of a guarded traversal.
    reset_iterator_factories: HashSet<String>,
    /// Writes to these fields can invalidate a guarded traversal of a shared cursor.
    iterator_protocol_fields: HashSet<MemberRef>,
    /// Fields assigned only an iterator constructed over the containing collection itself.
    owned_iterator_fields: HashSet<MemberRef>,
    /// Concrete Iterator classes holding one candidate intrusive collection.
    iterator_candidates: HashSet<String>,
    /// Iterators for which all next() calls are proven to follow successful hasNext checks.
    guarded_iterators: HashSet<Loc>,
    /// Concrete element types of different cursors assigned to one reused JVM local.
    /// This union is for declarations only. It cannot eliminate a check on an individual read.
    pub(super) iterator_local_unions: HashMap<Loc, Vec<IrType>>,
    supers: HashMap<String, String>,
    fields: HashSet<(String, String, String)>,
    methods: HashSet<MethodKey>,
}

/// What a value put into a container is, in terms the fixpoint resolves.
#[derive(Clone, Debug)]
enum Put {
    Class(String),
    Array(Box<ArrayElemType>),
    Var(String),
    /// what a container of this node's type variable hands out
    Elem(usize),
    /// a cast: what the value is when that is the class, else the class
    Cast(Box<Put>, String),
    /// a local: `T` when it only ever holds `T`, else its declared class (if a class)
    Local(Loc, Option<String>),
    Join(Box<Put>, Box<Put>),
    Top,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ty {
    Class(String),
    Array(Box<ArrayElemType>),
    Var(String),
    Top,
}

impl Ty {
    fn concrete_arg(&self) -> Option<Arg> {
        match self {
            Ty::Class(c) => Some(Arg::Class(c.clone())),
            Ty::Array(elem) => Some(Arg::Array(elem.clone())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    Any,
    In(String),
    Out,
}

impl Scope {
    fn meet(&self, o: &Scope) -> Scope {
        match (self, o) {
            (Scope::Any, x) | (x, Scope::Any) => x.clone(),
            (Scope::In(a), Scope::In(b)) if a == b => Scope::In(a.clone()),
            _ => Scope::Out,
        }
    }
}

struct Node {
    class: String,
    tv: usize,
}

/// A type variable: the type argument some groups of containers share.
#[derive(Default)]
struct TVar {
    escaped: bool,
    constructed: bool,
    scope: Option<Scope>,
    /// the `T` of this container class, inside it
    theta: Option<String>,
    /// two classes' `T`s met
    conflict: bool,
    classes: BTreeSet<String>,
    puts: Vec<Put>,
}

/// Method names whose `Object` parameters or returns are not what a container holds.
const OBJECT_METHODS: &[&str] = &[
    "equals",
    "hashCode",
    "toString",
    "clone",
    "finalize",
    "compareTo",
];

pub fn find_generics(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    internal: &BTreeSet<String>,
    opaque: &BTreeSet<String>,
    hoisted: &HashMap<MethodKey, IrExpr>,
    async_methods: &BTreeSet<MethodKey>,
) -> Generics {
    let supers: HashMap<String, String> = classes
        .iter()
        .filter_map(|c| c.super_class.clone().map(|s| (c.this_class.clone(), s)))
        .collect();
    let with_subclasses: HashSet<&str> = classes
        .iter()
        .filter_map(|c| c.super_class.as_deref())
        .filter(|s| internal.contains(*s))
        .collect();
    let comparison_args = |interface| {
        classes
            .iter()
            .zip(lifted_by_class)
            .filter_map(|(cf, methods)| {
                comparable::argument(cf, methods, interface).map(|arg| (cf.this_class.clone(), arg))
            })
            .collect()
    };
    let mut comparator_args = comparison_args(comparable::COMPARATOR);
    comparable::inherit_comparator_arguments(classes, lifted_by_class, &mut comparator_args);
    let mut g = Generics {
        supers,
        opaque: opaque.clone(),
        signature_members: signatures::Members::collect(classes, lifted_by_class),
        comparable_args: comparison_args(comparable::COMPARABLE),
        comparator_args,
        comparator_delegates: classes
            .iter()
            .zip(lifted_by_class)
            .filter_map(|(cf, methods)| {
                comparable::sort_delegate(cf, methods, async_methods)
                    .map(|target| (cf.this_class.clone(), target.clone()))
            })
            .collect(),
        fields: classes
            .iter()
            .flat_map(|c| {
                c.fields
                    .iter()
                    .map(|f| (c.this_class.clone(), f.name.clone(), f.descriptor.clone()))
            })
            .collect(),
        methods: lifted_by_class
            .iter()
            .flatten()
            .map(|m| {
                (
                    m.class_name.clone(),
                    m.method_name.clone(),
                    m.descriptor.clone(),
                )
            })
            .collect(),
        ..Generics::default()
    };
    let eligible = |cf: &ClassFile| {
        !(cf.access_flags.is_interface()
            || cf.access_flags.is_abstract()
            || with_subclasses.contains(cf.this_class.as_str())
            || cf
                .super_class
                .as_deref()
                .is_some_and(|s| internal.contains(s)))
    };
    let instance_methods = |cf: &ClassFile| -> Vec<lazarus_classfile::MethodDescriptor> {
        cf.methods
            .iter()
            .filter(|m| {
                !m.access_flags.is_static()
                    && !m.name.starts_with('<')
                    && !OBJECT_METHODS.contains(&m.name.as_str())
            })
            .filter_map(|m| parse_method_descriptor(&m.descriptor).ok())
            .collect()
    };

    // containers: instance methods taking and returning one node class (or `Object`)
    let mut containers: HashMap<String, String> = HashMap::new();
    for cf in classes.iter().filter(|c| eligible(c)) {
        let c = cf.this_class.as_str();
        let mut takes: HashSet<String> = HashSet::new();
        let mut gives: HashSet<String> = HashSet::new();
        for md in instance_methods(cf) {
            for p in &md.params {
                if let FieldType::Object(n) = p {
                    takes.insert(n.clone());
                }
            }
            if let ReturnType::Type(FieldType::Object(n)) = &md.ret {
                gives.insert(n.clone());
            }
        }
        let nodes: Vec<&String> = takes
            .intersection(&gives)
            .filter(|b| {
                internal.contains(*b)
                    && with_subclasses.contains(b.as_str())
                    && b.as_str() != c
                    && !g.is_sub(c, b)
                    && !g.is_sub(b, c)
            })
            .collect();
        match nodes.as_slice() {
            [b] => {
                containers.insert(c.to_string(), (*b).clone());
            }
            [] if takes.contains(OBJECT) && gives.contains(OBJECT) => {
                containers.insert(c.to_string(), OBJECT.to_string());
            }
            _ => {}
        }
    }
    // views: hand out nodes and hold a container of them
    let mut views: HashMap<String, String> = HashMap::new();
    for cf in classes
        .iter()
        .filter(|c| eligible(c) && !containers.contains_key(&c.this_class))
    {
        let gives: HashSet<String> = instance_methods(cf)
            .into_iter()
            .filter_map(|md| match md.ret {
                ReturnType::Type(FieldType::Object(n)) => Some(n),
                _ => None,
            })
            .filter(|b| internal.contains(b) && with_subclasses.contains(b.as_str()))
            .collect();
        let held: Vec<&String> = cf
            .fields
            .iter()
            .filter(|f| !f.access_flags.is_static())
            .filter_map(|f| match parse_field_descriptor(&f.descriptor) {
                Ok(FieldType::Object(c)) => containers.get(&c),
                _ => None,
            })
            .collect();
        let nodes: Vec<&String> = gives
            .iter()
            .filter(|b| held.iter().any(|h| *h == *b || g.is_sub(b, h)))
            .collect();
        if let [b] = nodes.as_slice() {
            views.insert(cf.this_class.clone(), (*b).clone());
        } else if nodes.is_empty()
            && let [bound] = held.as_slice()
            && cf.interfaces.iter().any(|i| i == ITERATOR)
            && cf.methods.iter().any(|m| {
                !m.access_flags.is_static()
                    && m.name == "next"
                    && m.descriptor == "()Ljava/lang/Object;"
            })
        {
            // An iterator may expose only next():Object. Its one held container can
            // supply the view's bound; the cursor proof still checks what next returns.
            views.insert(cf.this_class.clone(), (*bound).clone());
        }
    }
    g.iterator_candidates = classes
        .iter()
        .filter(|c| views.contains_key(&c.this_class) && c.interfaces.iter().any(|i| i == ITERATOR))
        .map(|c| c.this_class.clone())
        .collect();
    g.owned_iterator_fields = iterators::owned_view_fields(&g.iterator_candidates, lifted_by_class);
    containers.extend(views.iter().map(|(c, b)| (c.clone(), b.clone())));

    let program = Program {
        classes,
        lifted_by_class,
        internal,
        hoisted,
    };
    let mut off: HashSet<String> = HashSet::new();
    let mut has_jdk_collections = false;
    for round in 0..10 {
        let r = analyse(&g, &containers, &off, &program, Analysis::Containers);
        has_jdk_collections = r.has_jdk_collections;
        let last = round == 9;
        if !r.broken.is_subset(&off) && !last {
            off.extend(r.broken);
            continue;
        }
        let kept: HashSet<String> = r
            .kept
            .into_iter()
            .filter(|c| !(views.contains_key(c) && off.contains(c)))
            .collect();
        if kept.len() == containers.len() || last {
            g.args = r.args;
            g.var_locals = r.var_locals;
            break;
        }
        containers.retain(|c, _| kept.contains(c));
    }
    let shape = Shape::of(&g, &containers, &off, classes);
    g.elem_params = shape.elem_params;
    g.elem_returns = shape.elem_returns;
    g.parametric_fields = shape.fields;
    g.parametric_returns = shape.returns;
    g.bound = containers;
    iterators::infer(&mut g, classes, lifted_by_class, &views, async_methods);
    pairs::infer(&mut g, &program, opaque);
    if has_jdk_collections || hoisted.values().any(collections::has_allocation) {
        collections::infer(&mut g, &program);
    }
    array_iterators::infer(&mut g, classes, lifted_by_class);
    iterators::infer_delegates(&mut g, classes, lifted_by_class, async_methods);
    signatures::register_iteration(&mut g, classes, internal);
    g
}

/// Where the containers' `T`s are, for a set of containers.
#[derive(Default)]
struct Shape {
    elem_params: HashMap<MethodKey, BTreeSet<usize>>,
    elem_returns: HashSet<MethodKey>,
    /// the `T` containers of each class: fields, method parameters (as locals) and returns
    fields: HashSet<(String, String, String)>,
    params: HashMap<Loc, String>,
    returns: HashSet<MethodKey>,
}

impl Shape {
    fn of(
        g: &Generics,
        containers: &HashMap<String, String>,
        off: &HashSet<String>,
        classes: &[ClassFile],
    ) -> Shape {
        let mut s = Shape {
            elem_params: HashMap::new(),
            elem_returns: HashSet::new(),
            fields: HashSet::new(),
            params: HashMap::new(),
            returns: HashSet::new(),
        };
        // a container of what `of` holds: `T` holds what those do
        let parametric = |of: &str, ft: &FieldType| -> bool {
            fn inner(ft: &FieldType) -> Option<&String> {
                match ft {
                    FieldType::Object(c) => Some(c),
                    FieldType::Array(x) => inner(x),
                    _ => None,
                }
            }
            let (Some(c), Some(b)) = (inner(ft), containers.get(of)) else {
                return false;
            };
            let Some(cb) = containers.get(c) else {
                return false;
            };
            if cb == OBJECT || b == OBJECT {
                return cb == b;
            }
            cb == b || g.is_sub(b, cb)
        };
        for cf in classes {
            let c = &cf.this_class;
            let Some(b) = containers.get(c) else { continue };
            let typed = !off.contains(c);
            for f in cf.fields.iter().filter(|f| !f.access_flags.is_static()) {
                if typed
                    && let Ok(ft) = parse_field_descriptor(&f.descriptor)
                    && parametric(c, &ft)
                {
                    s.fields
                        .insert((c.clone(), f.name.clone(), f.descriptor.clone()));
                }
            }
            for m in cf
                .methods
                .iter()
                .filter(|m| !m.access_flags.is_static() && m.name != "<clinit>")
            {
                let Ok(md) = parse_method_descriptor(&m.descriptor) else {
                    continue;
                };
                let key = (c.clone(), m.name.clone(), m.descriptor.clone());
                let plain = !m.name.starts_with('<') && !OBJECT_METHODS.contains(&m.name.as_str());
                if plain {
                    let elem: BTreeSet<usize> = md
                        .params
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| matches!(p, FieldType::Object(n) if n == b))
                        .map(|(i, _)| i)
                        .collect();
                    if !elem.is_empty() {
                        s.elem_params.insert(key.clone(), elem);
                    }
                    if matches!(&md.ret, ReturnType::Type(FieldType::Object(n)) if n == b) {
                        s.elem_returns.insert(key.clone());
                    }
                }
                if !typed {
                    continue;
                }
                // parameter slots: `this` first, then a long or double takes two
                let mut slot = 1u16;
                for p in &md.params {
                    if parametric(c, p) {
                        let ty = IrType::from_field_type(p);
                        s.params.insert(
                            Loc::Local(
                                key.clone(),
                                LocalVar {
                                    slot,
                                    bucket: ty.bucket(),
                                },
                            ),
                            c.clone(),
                        );
                    }
                    slot += if matches!(
                        p,
                        FieldType::Base(
                            lazarus_classfile::BaseType::Long | lazarus_classfile::BaseType::Double
                        )
                    ) {
                        2
                    } else {
                        1
                    };
                }
                if m.name != "<init>"
                    && let ReturnType::Type(ft) = &md.ret
                    && parametric(c, ft)
                {
                    s.returns.insert(key);
                }
            }
        }
        s
    }
}

struct Outcome {
    kept: HashSet<String>,
    has_jdk_collections: bool,
    broken: HashSet<String>,
    args: HashMap<Loc, Arg>,
    var_locals: HashSet<Loc>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Analysis {
    Containers,
    Pair(usize),
    JdkCollections,
    NestedCollections,
}

impl Analysis {
    fn jdk(self) -> bool {
        matches!(self, Self::JdkCollections | Self::NestedCollections)
    }
}

struct Program<'a> {
    classes: &'a [ClassFile],
    lifted_by_class: &'a [Vec<IrMethod>],
    internal: &'a BTreeSet<String>,
    hoisted: &'a HashMap<MethodKey, IrExpr>,
}

/// One round over the program with `containers` (with `off` keeping their `T` containers plain).
fn analyse(
    g: &Generics,
    containers: &HashMap<String, String>,
    off: &HashSet<String>,
    program: &Program<'_>,
    analysis: Analysis,
) -> Outcome {
    let Program {
        classes,
        lifted_by_class,
        internal,
        hoisted,
    } = *program;
    let shape = if analysis != Analysis::Containers {
        Shape::default()
    } else {
        Shape::of(g, containers, off, classes)
    };
    let statics: HashSet<MethodKey> = classes
        .iter()
        .flat_map(|c| {
            c.methods
                .iter()
                .filter(|m| m.access_flags.is_static())
                .map(|m| (c.this_class.clone(), m.name.clone(), m.descriptor.clone()))
        })
        .collect();
    let static_fields: HashSet<(String, String, String)> = classes
        .iter()
        .flat_map(|c| {
            c.fields
                .iter()
                .filter(|f| f.access_flags.is_static())
                .map(|f| (c.this_class.clone(), f.name.clone(), f.descriptor.clone()))
        })
        .collect();
    let methods: HashMap<MethodKey, &IrMethod> = lifted_by_class
        .iter()
        .flatten()
        .map(|m| {
            (
                (
                    m.class_name.clone(),
                    m.method_name.clone(),
                    m.descriptor.clone(),
                ),
                m,
            )
        })
        .collect();
    let mut a = Walk {
        g,
        analysis,
        containers,
        shape: &shape,
        statics: &statics,
        static_fields: &static_fields,
        methods: &methods,
        parent: Vec::new(),
        nodes: Vec::new(),
        tparent: Vec::new(),
        tvars: Vec::new(),
        thetas: HashMap::new(),
        at: HashMap::new(),
        supplied_params: HashSet::new(),
        bulk_sources: Vec::new(),
        list_cursor_sources: Vec::new(),
        list_cursor_writes: Vec::new(),
        jdk_slots: HashMap::new(),
        nested: collections::Nested::default(),
        plain_collections: HashSet::new(),
        constructed_iterators: Vec::new(),
        has_jdk_collections: false,
        assigns: Vec::new(),
        cur: None,
        readonly: BTreeMap::new(),
    };

    // an override shares what it takes and returns with what it overrides
    let interfaces: HashMap<&str, &Vec<String>> = classes
        .iter()
        .map(|c| (c.this_class.as_str(), &c.interfaces))
        .collect();
    for m in lifted_by_class.iter().flatten() {
        let key = (
            m.class_name.clone(),
            m.method_name.clone(),
            m.descriptor.clone(),
        );
        if m.method_name.starts_with('<') || statics.contains(&key) {
            continue;
        }
        let mut ancestors: Vec<String> = Vec::new();
        let mut todo: Vec<String> = vec![m.class_name.clone()];
        while let Some(c) = todo.pop() {
            if let Some(s) = g.supers.get(&c)
                && internal.contains(s)
            {
                ancestors.push(s.clone());
                todo.push(s.clone());
            }
            for i in interfaces
                .get(c.as_str())
                .into_iter()
                .flat_map(|v| v.iter())
            {
                if internal.contains(i) {
                    ancestors.push(i.clone());
                    todo.push(i.clone());
                }
            }
        }
        for anc in ancestors {
            let akey = (anc, m.method_name.clone(), m.descriptor.clone());
            if let Some(am) = methods.get(&akey)
                && !statics.contains(&akey)
            {
                a.link_methods(m, &key, am, &akey);
            }
        }
    }

    for m in lifted_by_class.iter().flatten() {
        a.method(m);
    }
    if analysis.jdk() {
        a.hoisted_collections(hoisted);
        a.finish_collection_escapes(classes);
    }

    // what each type variable and each local of a container's methods holds
    let tv_roots: Vec<usize> = (0..a.tvars.len())
        .filter(|&t| a.find_tv_ro(t) == t)
        .collect();
    let mut arg: HashMap<usize, Option<Ty>> = tv_roots.iter().map(|&t| (t, None)).collect();
    let mut ety: HashMap<Loc, Option<Ty>> =
        a.assigns.iter().map(|(l, _)| (l.clone(), None)).collect();
    let fx = Fix { g, a: &a };
    for pessimistic in [false, true] {
        for round in 0.. {
            let mut changed = false;
            for (loc, put) in &a.assigns {
                let t = fx.resolve(put, &arg, &ety, pessimistic);
                let cur = ety[loc].clone();
                let next = join_opt(g, cur.clone(), t);
                if next != cur {
                    ety.insert(loc.clone(), next);
                    changed = true;
                }
            }
            for &t in &tv_roots {
                if a.tvars[t].theta.is_some() {
                    continue;
                }
                let mut acc = arg[&t].clone();
                for p in &a.tvars[t].puts {
                    acc = join_opt(g, acc, fx.resolve(p, &arg, &ety, pessimistic));
                }
                if acc != arg[&t] {
                    arg.insert(t, acc);
                    changed = true;
                }
            }
            if !changed || (round == 49 && !analysis.jdk()) {
                break;
            }
        }
    }

    // a class's own code that puts something else into its `T` containers keeps them plain
    let mut broken: HashSet<String> = HashSet::new();
    for &t in &tv_roots {
        let tv = &a.tvars[t];
        let Some(c) = &tv.theta else { continue };
        let bad = tv.conflict
            || tv.escaped
            || tv
                .scope
                .as_ref()
                .is_some_and(|s| *s != Scope::In(c.clone()))
            || tv.puts.iter().any(|p| {
                fx.resolve(p, &arg, &ety, true)
                    .is_some_and(|r| r != Ty::Var(c.clone()))
            });
        if bad {
            broken.insert(c.clone());
            if tv.conflict {
                // which other `T` it met is not kept: give up on every class in it
                broken.extend(tv.classes.iter().cloned());
            }
        }
    }
    broken.retain(|c| containers.contains_key(c));

    if let Ok(filter) = std::env::var("LAZARUS_DEBUG_GENERIC_GROUPS") {
        for &t in &tv_roots {
            let locs: Vec<String> =
                a.at.iter()
                    .filter(|(_, i)| a.find_tv_ro(a.nodes[a.find_ro(**i)].tv) == t)
                    .map(|(l, _)| format!("{l:?}"))
                    .collect();
            if locs.iter().any(|l| l.contains(&filter)) {
                let tv = &a.tvars[t];
                eprintln!(
                    "TVAR {:?} escaped={} scope={:?} theta={:?} arg={:?}",
                    tv.classes, tv.escaped, tv.scope, tv.theta, arg[&t]
                );
                for p in &tv.puts {
                    eprintln!("  put {p:?} = {:?}", fx.resolve(p, &arg, &ety, true));
                }
                for l in locs.iter().take(16) {
                    eprintln!("  at {l}");
                }
            }
        }
    }

    let mut args: HashMap<Loc, Arg> = HashMap::new();
    // classes some typed type variable gives an argument (directly, or as a `T` container)
    let mut typed: HashSet<String> = HashSet::new();
    let mut theta_classes: HashMap<String, BTreeSet<String>> = HashMap::new();
    for (loc, &i) in &a.at {
        if analysis == Analysis::NestedCollections {
            if let Some(arg) = a.nested_loc_arg(i, &arg, &fx) {
                args.insert(loc.clone(), arg);
            }
            continue;
        }
        if analysis.jdk()
            && let Some(map) = a.map_argument(i, &arg, &fx)
        {
            args.insert(loc.clone(), map);
            continue;
        }
        let t = a.find_tv_ro(a.nodes[a.find_ro(i)].tv);
        let tv = &a.tvars[t];
        if let Some(c) = &tv.theta {
            if !broken.contains(c) {
                args.insert(loc.clone(), Arg::Var);
                theta_classes
                    .entry(c.clone())
                    .or_default()
                    .extend(tv.classes.iter().cloned());
            }
            continue;
        }
        match arg[&t].as_ref().filter(|ty| fx.valid(t, ty)) {
            Some(Ty::Class(x)) => {
                typed.extend(tv.classes.iter().cloned());
                if let Analysis::Pair(slot) = analysis {
                    let mut parts = [None, None];
                    parts[slot] = Some(x.clone());
                    args.insert(
                        loc.clone(),
                        Arg::Pair {
                            class: a.nodes[a.find_ro(i)].class.clone(),
                            parts,
                        },
                    );
                } else {
                    args.insert(loc.clone(), Arg::Class(x.clone()));
                }
            }
            Some(Ty::Var(_)) => {
                typed.extend(tv.classes.iter().cloned());
                args.insert(loc.clone(), Arg::Var);
            }
            Some(Ty::Array(elem)) => {
                args.insert(loc.clone(), Arg::Array(elem.clone()));
            }
            _ => {}
        }
    }
    // A fresh iterator can be used exclusively through java.util.Iterator. Its
    // constructor's argument still connects its T to the owning collection's T.
    for (owner, view, param) in &a.constructed_iterators {
        if !broken.contains(owner) && args.get(param) == Some(&Arg::Var) {
            theta_classes
                .entry(owner.clone())
                .or_default()
                .insert(view.clone());
        }
    }
    // a typed class's `T` containers need theirs
    loop {
        let before = typed.len();
        for (c, cs) in &theta_classes {
            if typed.contains(c) {
                typed.extend(cs.iter().cloned());
            }
        }
        if typed.len() == before {
            break;
        }
    }

    let mut var_locals: HashSet<Loc> = HashSet::new();
    for (loc, t) in &ety {
        if let Some(Ty::Var(c)) = t
            && fx.var_local(loc, c)
        {
            var_locals.insert(loc.clone());
        }
    }
    for (key, ro) in &a.readonly {
        if let Some(elem) = shape.elem_params.get(key)
            && let Some(m) = methods.get(key)
        {
            for &i in elem {
                if let Some(p) = m.params.get(i) {
                    let lv = LocalVar {
                        slot: p.slot,
                        bucket: p.ir_type.bucket(),
                    };
                    if ro.contains(&lv) {
                        var_locals.insert(Loc::Local(key.clone(), lv));
                    }
                }
            }
        }
    }
    Outcome {
        kept: typed,
        has_jdk_collections: a.has_jdk_collections,
        broken,
        args,
        var_locals,
    }
}

struct Fix<'a> {
    g: &'a Generics,
    a: &'a Walk<'a>,
}

impl Fix<'_> {
    /// Whether a type variable may be given `t`.
    fn valid(&self, t: usize, ty: &Ty) -> bool {
        let tv = &self.a.tvars[t];
        let bounds: Vec<&String> = tv
            .classes
            .iter()
            .filter_map(|c| self.a.containers.get(c))
            .collect();
        !tv.escaped
            && (self.a.analysis == Analysis::Containers || tv.constructed)
            && !tv.conflict
            && !bounds.is_empty()
            && match ty {
                Ty::Class(x) => {
                    (self.g.supers.contains_key(x)
                        || self.a.analysis.jdk() && x.starts_with("java/") && x != OBJECT
                        || self.a.analysis != Analysis::Containers && x == "java/lang/String")
                        && bounds
                            .iter()
                            .all(|b| *b == x || b.as_str() == OBJECT || self.g.is_sub(x, b))
                        && bounds.iter().any(|b| *b != x)
                }
                Ty::Var(c) => {
                    tv.scope.as_ref().is_none_or(|s| *s == Scope::In(c.clone()))
                        && self.a.containers.get(c).is_some_and(|cb| {
                            bounds.iter().all(|b| {
                                if cb == OBJECT || b.as_str() == OBJECT {
                                    *b == cb
                                } else {
                                    *b == cb || self.g.is_sub(cb, b)
                                }
                            })
                        })
                }
                Ty::Array(_) => self.a.analysis.jdk(),
                Ty::Top => false,
            }
    }

    fn var_local(&self, loc: &Loc, c: &str) -> bool {
        match loc {
            Loc::Local(k, _) | Loc::Temp(k, _) | Loc::Stack(k, _) => {
                k.0 == c && self.a.containers.contains_key(c)
            }
            _ => false,
        }
    }

    /// What a value put in is (`None`: not known yet, before the pessimistic round).
    fn resolve(
        &self,
        p: &Put,
        arg: &HashMap<usize, Option<Ty>>,
        ety: &HashMap<Loc, Option<Ty>>,
        pessimistic: bool,
    ) -> Option<Ty> {
        match p {
            Put::Class(x) => Some(Ty::Class(x.clone())),
            Put::Array(elem) => Some(Ty::Array(elem.clone())),
            Put::Var(c) => Some(Ty::Var(c.clone())),
            Put::Top => Some(Ty::Top),
            Put::Elem(n) => {
                let node = &self.a.nodes[self.a.find_ro(*n)];
                let t = self.a.find_tv_ro(node.tv);
                if let Some(c) = &self.a.tvars[t].theta {
                    return Some(Ty::Var(c.clone()));
                }
                let bound = Ty::Class(self.a.containers[&node.class].clone());
                match &arg[&t] {
                    None if !pessimistic => None,
                    Some(ty) if self.valid(t, ty) => Some(ty.clone()),
                    _ => Some(bound),
                }
            }
            Put::Cast(inner, x) => match self.resolve(inner, arg, ety, pessimistic) {
                None if !pessimistic => None,
                Some(t) if self.le(&t, x) => Some(t),
                _ => Some(Ty::Class(x.clone())),
            },
            Put::Local(loc, declared) => match ety.get(loc) {
                Some(Some(Ty::Var(c))) if self.var_local(loc, c) => Some(Ty::Var(c.clone())),
                Some(None) if !pessimistic => None,
                _ => Some(declared.clone().map_or(Ty::Top, Ty::Class)),
            },
            Put::Join(x, y) => {
                let a = self.resolve(x, arg, ety, pessimistic);
                let b = self.resolve(y, arg, ety, pessimistic);
                match (a, b) {
                    (Some(a), Some(b)) => Some(join(self.g, a, b)),
                    (a, None) | (None, a) => a,
                }
            }
        }
    }

    fn le(&self, t: &Ty, x: &str) -> bool {
        match t {
            Ty::Class(y) => y == x || x == OBJECT || self.g.is_sub(y, x),
            Ty::Array(_) => x == OBJECT,
            Ty::Var(c) => self
                .a
                .containers
                .get(c)
                .is_some_and(|b| b == x || x == OBJECT || self.g.is_sub(b, x)),
            Ty::Top => false,
        }
    }
}

fn join(g: &Generics, a: Ty, b: Ty) -> Ty {
    match (a, b) {
        (Ty::Array(a), Ty::Array(b)) if a == b => Ty::Array(a),
        (Ty::Class(x), Ty::Class(y)) => g.common_class(&x, &y).map_or(Ty::Top, Ty::Class),
        (Ty::Var(x), Ty::Var(y)) if x == y => Ty::Var(x),
        _ => Ty::Top,
    }
}

fn join_opt(g: &Generics, a: Option<Ty>, b: Option<Ty>) -> Option<Ty> {
    match (a, b) {
        (Some(a), Some(b)) => Some(join(g, a, b)),
        (a, None) | (None, a) => a,
    }
}

struct Walk<'a> {
    g: &'a Generics,
    analysis: Analysis,
    containers: &'a HashMap<String, String>,
    shape: &'a Shape,
    statics: &'a HashSet<MethodKey>,
    static_fields: &'a HashSet<(String, String, String)>,
    methods: &'a HashMap<MethodKey, &'a IrMethod>,
    parent: Vec<usize>,
    nodes: Vec<Node>,
    tparent: Vec<usize>,
    tvars: Vec<TVar>,
    /// each class's own `T`
    thetas: HashMap<String, usize>,
    at: HashMap<Loc, usize>,
    supplied_params: HashSet<Loc>,
    bulk_sources: Vec<(usize, usize)>,
    /// Separate iterator allocations may share a local without making their backing lists aliases.
    list_cursor_sources: Vec<(usize, usize)>,
    list_cursor_writes: Vec<usize>,
    jdk_slots: HashMap<(usize, collections::Slot), usize>,
    nested: collections::Nested,
    plain_collections: HashSet<usize>,
    constructed_iterators: Vec<(String, String, Loc)>,
    has_jdk_collections: bool,
    /// assignments to the locals of a container's instance methods
    assigns: Vec<(Loc, Put)>,
    cur: Option<MethodKey>,
    readonly: BTreeMap<MethodKey, BTreeSet<LocalVar>>,
}

impl Walk<'_> {
    /// The container class of a value of this type (or of the arrays of them).
    fn holder(&self, ty: &IrType) -> Option<String> {
        if self.analysis.jdk() {
            return match ty {
                IrType::Ref(c) if jdk_collection(c).is_some() => Some(
                    if map_or_entry(c) {
                        collections::MAP
                    } else {
                        collections::COLLECTION
                    }
                    .into(),
                ),
                _ => None,
            };
        }
        fn inner(e: &ArrayElemType) -> Option<&String> {
            match e {
                ArrayElemType::Ref(c) => Some(c),
                ArrayElemType::Array(x) => inner(x),
                _ => None,
            }
        }
        let c = match ty {
            IrType::Ref(c) => c,
            IrType::Array(e) => inner(e)?,
            _ => return None,
        };
        self.containers.contains_key(c).then(|| c.clone())
    }

    fn find_ro(&self, mut i: usize) -> usize {
        while self.parent[i] != i {
            i = self.parent[i];
        }
        i
    }

    fn find(&mut self, i: usize) -> usize {
        let r = self.find_ro(i);
        let mut j = i;
        while self.parent[j] != r {
            let next = self.parent[j];
            self.parent[j] = r;
            j = next;
        }
        r
    }

    fn find_tv_ro(&self, mut t: usize) -> usize {
        while self.tparent[t] != t {
            t = self.tparent[t];
        }
        t
    }

    fn tv_of(&self, n: usize) -> usize {
        self.find_tv_ro(self.nodes[self.find_ro(n)].tv)
    }

    fn new_tv(&mut self, class: &str, scope: Option<Scope>) -> usize {
        self.tparent.push(self.tvars.len());
        self.tvars.push(TVar {
            scope,
            classes: BTreeSet::from([class.to_string()]),
            ..TVar::default()
        });
        self.tvars.len() - 1
    }

    fn theta(&mut self, class: &str) -> usize {
        if let Some(&t) = self.thetas.get(class) {
            return self.find_tv_ro(t);
        }
        let t = self.new_tv(class, Some(Scope::In(class.to_string())));
        self.tvars[t].theta = Some(class.to_string());
        self.thetas.insert(class.to_string(), t);
        t
    }

    fn unify_tv(&mut self, x: usize, y: usize) {
        let (rx, ry) = (self.find_tv_ro(x), self.find_tv_ro(y));
        if rx == ry {
            return;
        }
        let moved = std::mem::take(&mut self.tvars[ry]);
        let into = &mut self.tvars[rx];
        into.escaped |= moved.escaped;
        into.constructed |= moved.constructed;
        into.conflict |= moved.conflict;
        into.scope = match (into.scope.take(), moved.scope) {
            (Some(a), Some(b)) => Some(a.meet(&b)),
            (a, b) => a.or(b),
        };
        into.theta = match (into.theta.take(), moved.theta) {
            (Some(a), Some(b)) if a != b => {
                into.conflict = true;
                Some(a)
            }
            (a, b) => a.or(b),
        };
        into.classes.extend(moved.classes);
        into.puts.extend(moved.puts);
        self.tparent[ry] = rx;
    }

    /// Two places hold the same containers.
    fn unify(&mut self, a: usize, b: usize) -> usize {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb {
            let (ta, tb) = (self.nodes[ra].tv, self.nodes[rb].tv);
            if self.nodes[ra].class != self.nodes[rb].class {
                // two kinds of container meet (through code this pass does not follow)
                self.escape(ra);
                self.escape(rb);
            }
            self.parent[rb] = ra;
            self.unify_tv(ta, tb);
        }
        ra
    }

    /// Two places' containers hold the same things (an instance and one of its `T` containers).
    fn tie(&mut self, a: usize, b: usize) {
        let (ta, tb) = (self.tv_of(a), self.tv_of(b));
        self.unify_tv(ta, tb);
    }

    fn fresh(&mut self, class: String, scope: Option<Scope>) -> usize {
        let tv = self.new_tv(&class, scope);
        self.parent.push(self.nodes.len());
        self.nodes.push(Node { class, tv });
        self.nodes.len() - 1
    }

    fn escape(&mut self, n: usize) {
        let t = self.tv_of(n);
        self.tvars[t].escaped = true;
    }

    fn method_scope(&self, key: &MethodKey) -> Scope {
        if self.statics.contains(key) {
            Scope::Out
        } else {
            Scope::In(key.0.clone())
        }
    }

    /// The `T` class a place is a `T` container of.
    fn parametric_of(&self, loc: &Loc) -> Option<String> {
        match loc {
            Loc::Field(o, n, d) => self
                .shape
                .fields
                .contains(&(o.clone(), n.clone(), d.clone()))
                .then(|| o.clone()),
            Loc::Local(..) => self.shape.params.get(loc).cloned(),
            Loc::Return(k) => self.shape.returns.contains(k).then(|| k.0.clone()),
            _ => None,
        }
    }

    fn loc(&mut self, loc: Loc, class: String) -> usize {
        if let Some(&n) = self.at.get(&loc) {
            return n;
        }
        let n = if let Some(owner) = self.parametric_of(&loc) {
            let t = self.theta(&owner);
            self.tvars[t].classes.insert(class.clone());
            self.parent.push(self.nodes.len());
            self.nodes.push(Node { class, tv: t });
            self.nodes.len() - 1
        } else {
            let scope = match &loc {
                Loc::Field(o, n, d) => {
                    if self
                        .static_fields
                        .contains(&(o.clone(), n.clone(), d.clone()))
                    {
                        Scope::Out
                    } else {
                        Scope::In(o.clone())
                    }
                }
                Loc::Local(k, _) | Loc::Temp(k, _) | Loc::Stack(k, _) | Loc::Return(k) => {
                    self.method_scope(k)
                }
            };
            self.fresh(class, Some(scope))
        };
        self.at.insert(loc, n);
        n
    }

    fn param_loc(m: &IrMethod, key: &MethodKey, i: usize) -> Option<(Loc, IrType)> {
        let p = m.params.get(i)?;
        Some((
            Loc::Local(
                key.clone(),
                LocalVar {
                    slot: p.slot,
                    bucket: p.ir_type.bucket(),
                },
            ),
            p.ir_type.clone(),
        ))
    }

    fn link_methods(&mut self, m: &IrMethod, key: &MethodKey, am: &IrMethod, akey: &MethodKey) {
        for i in 0..m.params.len() {
            if let (Some((l1, t)), Some((l2, _))) =
                (Self::param_loc(m, key, i), Self::param_loc(am, akey, i))
                && let Some(c) = self.holder(&t)
            {
                let (a, b) = (self.loc(l1, c.clone()), self.loc(l2, c));
                self.unify(a, b);
            }
        }
        if let Ok(md) = parse_method_descriptor(&key.2)
            && let ReturnType::Type(ft) = &md.ret
            && let Some(c) = self.holder(&IrType::from_field_type(ft))
        {
            let (a, b) = (
                self.loc(Loc::Return(key.clone()), c.clone()),
                self.loc(Loc::Return(akey.clone()), c),
            );
            self.unify(a, b);
        }
    }

    fn field_key(&self, owner: &str, name: &str, desc: &str) -> (String, String, String) {
        self.g.resolve_field(owner, name, desc)
    }

    fn method(&mut self, m: &IrMethod) {
        let key = (
            m.class_name.clone(),
            m.method_name.clone(),
            m.descriptor.clone(),
        );
        self.cur = Some(key.clone());
        let ro: BTreeSet<LocalVar> = find_readonly_params(m).keys().copied().collect();
        self.readonly.insert(key.clone(), ro);
        // a `T` container parameter holds the class's `T` containers
        for i in 0..m.params.len() {
            if let Some((loc, ty)) = Self::param_loc(m, &key, i)
                && let Some(c) = self.holder(&ty)
                && self.shape.params.contains_key(&loc)
            {
                self.loc(loc, c);
            }
        }
        for b in &m.blocks {
            for s in &b.stmts {
                self.stmt(s, m);
            }
            match &b.terminator {
                IrTerminator::CondBranch { cond, .. } => self.cond(cond, m),
                IrTerminator::Switch { expr, .. } | IrTerminator::Throw(expr) => {
                    if let Some(n) = self.eval(expr, m) {
                        self.escape(n);
                    }
                }
                IrTerminator::Return(Some(e)) => {
                    if self.analysis == Analysis::Containers
                        && m.method_name == "iterator"
                        && m.descriptor == iterators::FACTORY
                        && let Some((view, param)) = iterators::view_constructor(&m.class_name, e)
                        && self.g.iterator_candidates.contains(view)
                        && self.shape.params.contains_key(&param)
                    {
                        self.constructed_iterators.push((
                            m.class_name.clone(),
                            view.to_owned(),
                            param,
                        ));
                        continue;
                    }
                    let v = self.eval(e, m);
                    let ret = match parse_method_descriptor(&m.descriptor).map(|d| d.ret) {
                        Ok(ReturnType::Type(ft)) => self.holder(&IrType::from_field_type(&ft)),
                        _ => None,
                    };
                    match (ret, v) {
                        (Some(c), Some(v)) => {
                            let r = self.loc(Loc::Return(key.clone()), c);
                            self.unify(r, v);
                        }
                        (None, Some(_))
                            if self.analysis == Analysis::Containers
                                && m.method_name == "iterator"
                                && m.descriptor == iterators::FACTORY
                                && matches!(e, IrExpr::GetField { field, receiver, .. }
                                    if matches!(&**receiver, IrExpr::This(_)) && self.g.owned_iterator_fields.contains(field)) =>
                        {
                            // Java's Iterator can read and remove elements. Returning an
                            // owned cursor through that interface cannot write a foreign T.
                        }
                        (None, Some(v)) => self.escape(v),
                        (Some(c), None)
                            if self.analysis != Analysis::Containers
                                && !matches!(e, IrExpr::Null) =>
                        {
                            let r = self.loc(Loc::Return(key.clone()), c);
                            self.escape(r);
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        // a container's own methods: what their locals hold
        if self.containers.contains_key(&m.class_name) && !self.statics.contains(&key) {
            let params: HashSet<LocalVar> = m
                .params
                .iter()
                .map(|p| LocalVar {
                    slot: p.slot,
                    bucket: p.ir_type.bucket(),
                })
                .collect();
            for b in &m.blocks {
                for s in &b.stmts {
                    let (loc, value, declared) = match s {
                        IrStmt::AssignLocal { dst, value } if !params.contains(dst) => (
                            Loc::Local(key.clone(), *dst),
                            value,
                            m.locals.get(dst).cloned(),
                        ),
                        IrStmt::AssignTemp { id, value, ty } => {
                            (Loc::Temp(key.clone(), *id), value, Some(ty.clone()))
                        }
                        IrStmt::AssignStackReg { reg, value, .. } => (
                            Loc::Stack(key.clone(), *reg),
                            value,
                            m.stack_regs.get(reg).cloned(),
                        ),
                        _ => continue,
                    };
                    if matches!(declared, Some(IrType::Ref(_))) && !matches!(value, IrExpr::Null) {
                        let p = self.put(value, m);
                        self.assigns.push((loc, p));
                    }
                }
            }
        }
    }

    fn assign(&mut self, loc: Loc, ty: Option<&IrType>, value: &IrExpr, m: &IrMethod) {
        let v = self.eval(value, m);
        match (ty.and_then(|t| self.holder(t)), v) {
            (Some(c), Some(v)) => {
                let d = self.loc(loc, c);
                self.unify(d, v);
            }
            (Some(c), None) => {
                let n = self.loc(loc, c);
                if self.analysis != Analysis::Containers && !matches!(value, IrExpr::Null) {
                    self.escape(n);
                }
            }
            (None, Some(v)) => self.escape(v),
            (None, None) => {}
        }
    }

    fn is_parametric_field(&self, owner: &str, name: &str, desc: &str) -> bool {
        self.shape
            .fields
            .contains(&self.field_key(owner, name, desc))
    }

    fn stmt(&mut self, s: &IrStmt, m: &IrMethod) {
        let key = self.cur.clone().expect("in a method");
        match s {
            IrStmt::AssignLocal { dst, value } => {
                let ty = m.locals.get(dst).cloned().or_else(|| {
                    m.params
                        .iter()
                        .find(|p| p.slot == dst.slot && p.ir_type.bucket() == dst.bucket)
                        .map(|p| p.ir_type.clone())
                });
                self.assign(Loc::Local(key, *dst), ty.as_ref(), value, m);
            }
            IrStmt::AssignTemp { id, value, ty } => {
                self.assign(Loc::Temp(key, *id), Some(ty), value, m)
            }
            IrStmt::AssignStackReg { reg, value, .. } => {
                let ty = m.stack_regs.get(reg).cloned().unwrap_or_else(|| value.ty());
                self.assign(Loc::Stack(key, *reg), Some(&ty), value, m);
            }
            IrStmt::PutField {
                receiver,
                field,
                value,
            } => {
                if self.analysis == Analysis::Containers
                    && self.g.owned_iterator_fields.contains(field)
                    && self.shape.fields.contains(&(
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ))
                    && let IrExpr::NewObject { class, .. } = value
                {
                    // The cursor is permanently bound to this instance. Both share its T.
                    self.loc(
                        Loc::Field(
                            field.owner.clone(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        ),
                        class.clone(),
                    );
                    return;
                }
                let r = self.eval(receiver, m);
                if let (Analysis::Pair(slot), Some(n)) = (self.analysis, r)
                    && self
                        .g
                        .pair_component(&field.owner, &field.name, &field.descriptor)
                        == Some(slot)
                    && !matches!(value, IrExpr::Null)
                {
                    let put = self.put(value, m);
                    let t = self.tv_of(n);
                    self.tvars[t].puts.push(put);
                }
                let ty = parse_field_descriptor(&field.descriptor)
                    .ok()
                    .map(|ft| IrType::from_field_type(&ft));
                if self.is_parametric_field(&field.owner, &field.name, &field.descriptor)
                    && !matches!(receiver, IrExpr::This(_))
                {
                    // into an instance's `T` container: what that instance holds
                    if let Some(v) = self.eval(value, m) {
                        match r {
                            Some(r) => self.tie(v, r),
                            None => self.escape(v),
                        }
                    }
                    return;
                }
                let (o, n, d) = self.field_key(&field.owner, &field.name, &field.descriptor);
                self.assign(Loc::Field(o, n, d), ty.as_ref(), value, m);
            }
            IrStmt::PutStatic { field, value } => {
                let (o, n, d) = self.field_key(&field.owner, &field.name, &field.descriptor);
                let ty = parse_field_descriptor(&field.descriptor)
                    .ok()
                    .map(|ft| IrType::from_field_type(&ft));
                self.assign(Loc::Field(o, n, d), ty.as_ref(), value, m);
            }
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                let a = self.eval(array, m);
                self.eval(index, m);
                let v = self.eval(value, m);
                match (a, v) {
                    (Some(a), Some(v)) => {
                        self.unify(a, v);
                    }
                    (None, Some(v)) => self.escape(v),
                    (Some(a), None)
                        if self.analysis != Analysis::Containers
                            && !matches!(value, IrExpr::Null) =>
                    {
                        self.escape(a)
                    }
                    _ => {}
                }
            }
            IrStmt::Expr(e) | IrStmt::MonitorEnter(e) | IrStmt::MonitorExit(e) => {
                self.eval(e, m);
            }
        }
    }

    fn cond(&mut self, c: &IrCondition, m: &IrMethod) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                self.eval(lhs, m);
                self.eval(rhs, m);
            }
            IrCondition::IsNull { expr, .. } => {
                self.eval(expr, m);
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.cond(a, m);
                self.cond(b, m);
            }
        }
    }

    fn resolve_method(&self, owner: &str, name: &str, desc: &str) -> Option<MethodKey> {
        let mut c = owner.to_string();
        for _ in 0..64 {
            let key = (c.clone(), name.to_string(), desc.to_string());
            if self.methods.contains_key(&key) {
                return Some(key);
            }
            c = self.g.supers.get(&c)?.clone();
        }
        None
    }

    /// Passes values to a method's parameters (`None`: code this pass cannot see); `instance`:
    /// the group of the instance a call through it is on, for its `T` container parameters.
    fn pass_args(
        &mut self,
        callee: Option<&MethodKey>,
        args: &[IrExpr],
        instance: Option<Option<usize>>,
        m: &IrMethod,
    ) {
        for (i, arg) in args.iter().enumerate() {
            let v = self.eval(arg, m);
            if v.is_none() && !self.analysis.jdk() {
                continue;
            }
            let param = callee.and_then(|k| {
                let cm = self.methods.get(k)?;
                let c = self.holder(&cm.params.get(i)?.ir_type)?;
                let (loc, _) = Self::param_loc(cm, k, i)?;
                Some((loc, c))
            });
            if self.analysis.jdk()
                && let Some((loc, c)) = &param
            {
                self.supplied_params.insert(loc.clone());
                if v.is_none() && !matches!(arg, IrExpr::Null) {
                    let p = self.loc(loc.clone(), c.clone());
                    self.escape(p);
                }
            }
            let Some(v) = v else { continue };
            match param {
                Some((loc, _)) if instance.is_some() && self.shape.params.contains_key(&loc) => {
                    match instance.flatten() {
                        Some(r) => self.tie(v, r),
                        None => self.escape(v),
                    }
                }
                Some((loc, c)) => {
                    let p = self.loc(loc, c);
                    self.unify(p, v);
                }
                None => self.escape(v),
            }
        }
    }

    /// Processes an expression; returns its group when it is a container (or an array of them).
    fn eval(&mut self, e: &IrExpr, m: &IrMethod) -> Option<usize> {
        let key = self.cur.clone().expect("in a method");
        let holder = self.holder(&e.ty());
        match e {
            IrExpr::Local(lv, _) => holder.map(|c| self.loc(Loc::Local(key, *lv), c)),
            IrExpr::Temp(id, _) => holder.map(|c| self.loc(Loc::Temp(key, *id), c)),
            IrExpr::StackReg(r, _) => holder.map(|c| self.loc(Loc::Stack(key, *r), c)),
            IrExpr::GetStatic { field, .. } => {
                let (o, n, d) = self.field_key(&field.owner, &field.name, &field.descriptor);
                holder.map(|c| self.loc(Loc::Field(o, n, d), c))
            }
            IrExpr::GetField {
                field, receiver, ..
            } => {
                let r = self.eval(receiver, m);
                let c = holder?;
                if self.is_parametric_field(&field.owner, &field.name, &field.descriptor)
                    && !matches!(receiver.as_ref(), IrExpr::This(_))
                {
                    // an instance's `T` container: holds what that instance holds
                    let n = self.fresh(c, Some(Scope::Any));
                    match r {
                        Some(r) => self.tie(n, r),
                        None => self.escape(n),
                    }
                    return Some(n);
                }
                let (o, n, d) = self.field_key(&field.owner, &field.name, &field.descriptor);
                Some(self.loc(Loc::Field(o, n, d), c))
            }
            IrExpr::ArrayLoad { array, index, .. } => {
                let a = self.eval(array, m);
                self.eval(index, m);
                if holder.is_some() { a } else { None }
            }
            IrExpr::Invoke {
                method,
                receiver,
                args,
                ..
            } => {
                let through_this = receiver
                    .as_ref()
                    .is_some_and(|r| matches!(r.as_ref(), IrExpr::This(_)));
                let r = receiver.as_ref().and_then(|r| self.eval(r, m));
                if self.analysis.jdk() && receiver.is_some() {
                    if jdk_collection(&method.owner).is_some() {
                        let result = self.collection_call(r, method, args, m)?;
                        return Some(if collections::map_read_iterator(e) {
                            self.read_only_cursor(result)
                        } else {
                            result
                        });
                    }
                    if let Some(n) = r {
                        self.escape(n);
                    }
                }
                if let (Some(r), Some(class)) =
                    (r, receiver.as_ref().and_then(|x| self.holder(&x.ty())))
                {
                    let mk = (class, method.name.clone(), method.descriptor.clone());
                    if let Some(elem) = self.shape.elem_params.get(&mk) {
                        for &i in elem {
                            if let Some(a) = args.get(i)
                                && !matches!(a, IrExpr::Null)
                            {
                                let p = self.put(a, m);
                                let t = self.tv_of(r);
                                self.tvars[t].puts.push(p);
                            }
                        }
                    }
                }
                let callee = self.resolve_method(&method.owner, &method.name, &method.descriptor);
                let instance = (receiver.is_some() && !through_this).then_some(r);
                self.pass_args(callee.as_ref(), args, instance, m);
                let c = holder?;
                Some(match &callee {
                    Some(k)
                        if !through_this
                            && receiver.is_some()
                            && self.shape.returns.contains(k) =>
                    {
                        let n = self.fresh(c, Some(Scope::Any));
                        match r {
                            Some(r) => self.tie(n, r),
                            None => self.escape(n),
                        }
                        n
                    }
                    Some(k) => self.loc(Loc::Return(k.clone()), c),
                    None => {
                        let n = self.fresh(c, Some(Scope::Any));
                        self.escape(n);
                        n
                    }
                })
            }
            IrExpr::NewObject {
                class,
                ctor_desc,
                args,
            } => {
                let callee = self.resolve_method(class, "<init>", ctor_desc);
                let n = holder.map(|c| self.fresh(c, Some(Scope::Any)));
                if let (Analysis::Pair(slot), Some(n)) = (self.analysis, n) {
                    let t = self.tv_of(n);
                    self.tvars[t].constructed = true;
                    if let Some(value) = args.get(slot)
                        && !matches!(value, IrExpr::Null)
                    {
                        let put = self.put(value, m);
                        self.tvars[t].puts.push(put);
                    }
                }
                self.pass_args(callee.as_ref(), args, Some(n), m);
                n
            }
            IrExpr::NewExternal {
                class,
                ctor_desc,
                args,
            } => {
                if let Some(container) = collections::allocation(class, ctor_desc) {
                    self.has_jdk_collections = true;
                    if self.analysis.jdk() {
                        let n = self.fresh(container.into(), None);
                        if container == collections::COLLECTION {
                            self.plain_collections.insert(n);
                        }
                        let t = self.tv_of(n);
                        self.tvars[t].constructed = true;
                        for arg in args {
                            let source = self.eval(arg, m);
                            if ctor_desc == collections::COPY_COLLECTION {
                                self.copy_elements(n, source);
                            } else if let Some(v) = source {
                                self.escape(v);
                            }
                        }
                        return Some(n);
                    }
                }
                for a in args {
                    if let Some(v) = self.eval(a, m) {
                        self.escape(v);
                    }
                }
                None
            }
            IrExpr::NewArray { length, .. } => {
                self.eval(length, m);
                holder.map(|c| self.fresh(c, Some(Scope::Any)))
            }
            IrExpr::MultiANewArray { dims, .. } => {
                for d in dims {
                    self.eval(d, m);
                }
                holder.map(|c| self.fresh(c, Some(Scope::Any)))
            }
            IrExpr::ArrayInit { elements, .. } => {
                let n = holder.map(|c| self.fresh(c, Some(Scope::Any)));
                for el in elements {
                    match (n, self.eval(el, m)) {
                        (Some(n), Some(v)) => {
                            self.unify(n, v);
                        }
                        (None, Some(v)) => self.escape(v),
                        (Some(n), None)
                            if self.analysis != Analysis::Containers
                                && !matches!(el, IrExpr::Null) =>
                        {
                            self.escape(n)
                        }
                        _ => {}
                    }
                }
                n
            }
            IrExpr::CheckCast { expr, target } => {
                let inner = self.eval(expr, m);
                if self.analysis == Analysis::NestedCollections
                    && let Some(n) = inner
                    && let Some(nested) = self.nested_read_cast(n, target)
                {
                    return Some(nested);
                }
                if self.analysis.jdk()
                    && let Some(n) = inner
                    && !collections::upcast(&expr.ty(), target)
                    && !collections::entry_cast(expr, target)
                {
                    self.escape(n);
                }
                match (holder, inner) {
                    (Some(_), Some(i)) => Some(i),
                    (Some(c), None) => {
                        let n = self.fresh(c, Some(Scope::Any));
                        self.escape(n);
                        Some(n)
                    }
                    (None, Some(i)) => {
                        self.escape(i);
                        None
                    }
                    (None, None) => None,
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                self.cond(cond, m);
                let a = self.eval(then_expr, m);
                let b = self.eval(else_expr, m);
                match (a, b) {
                    (Some(a), Some(b)) => Some(self.unify(a, b)),
                    (Some(n), None)
                        if self.analysis != Analysis::Containers
                            && !matches!(else_expr.as_ref(), IrExpr::Null) =>
                    {
                        self.escape(n);
                        Some(n)
                    }
                    (None, Some(n))
                        if self.analysis != Analysis::Containers
                            && !matches!(then_expr.as_ref(), IrExpr::Null) =>
                    {
                        self.escape(n);
                        Some(n)
                    }
                    (x, None) | (None, x) => x,
                }
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                self.eval(lhs, m);
                self.eval(rhs, m);
                None
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => {
                self.eval(operand, m);
                None
            }
            IrExpr::StringConcat(parts) => {
                for p in parts {
                    self.eval(p, m);
                }
                None
            }
            _ => holder.map(|c| {
                let n = self.fresh(c, Some(Scope::Any));
                self.escape(n);
                n
            }),
        }
    }

    /// The group of a container expression already processed (no new groups); for an
    /// instance's `T` container, the instance's (which holds the same).
    fn group_of(&self, e: &IrExpr) -> Option<usize> {
        let key = self.cur.as_ref()?;
        let loc = match e {
            IrExpr::Local(lv, _) => Loc::Local(key.clone(), *lv),
            IrExpr::Temp(id, _) => Loc::Temp(key.clone(), *id),
            IrExpr::StackReg(r, _) => Loc::Stack(key.clone(), *r),
            IrExpr::GetField {
                field, receiver, ..
            } if !matches!(receiver.as_ref(), IrExpr::This(_))
                && self.is_parametric_field(&field.owner, &field.name, &field.descriptor) =>
            {
                return self.group_of(receiver);
            }
            IrExpr::GetStatic { field, .. } | IrExpr::GetField { field, .. } => {
                let (o, n, d) = self.field_key(&field.owner, &field.name, &field.descriptor);
                Loc::Field(o, n, d)
            }
            IrExpr::ArrayLoad { array, .. } | IrExpr::CheckCast { expr: array, .. } => {
                return self.group_of(array);
            }
            IrExpr::Invoke {
                method, receiver, ..
            } => {
                if self.analysis.jdk() && collections::is_view(method) {
                    return self.collection_group(self.group_of(receiver.as_deref()?)?, method);
                }
                let k = self.resolve_method(&method.owner, &method.name, &method.descriptor)?;
                if let Some(r) = receiver
                    && !matches!(r.as_ref(), IrExpr::This(_))
                    && self.shape.returns.contains(&k)
                {
                    return self.group_of(r);
                }
                Loc::Return(k)
            }
            _ => return None,
        };
        self.at.get(&loc).copied()
    }

    /// What a value put into a container is.
    fn put(&self, e: &IrExpr, m: &IrMethod) -> Put {
        let key = self.cur.clone().expect("in a method");
        if self.analysis.jdk()
            && let IrType::Array(elem) = e.ty()
        {
            return Put::Array(elem);
        }
        let declared = |t: &IrType| match t {
            IrType::Ref(c) => Some(c.clone()),
            _ => None,
        };
        match e {
            IrExpr::CheckCast {
                expr,
                target: IrType::Ref(x),
            } => Put::Cast(Box::new(self.put(expr, m)), x.clone()),
            IrExpr::NewObject { class, .. } => Put::Class(class.clone()),
            IrExpr::Invoke {
                method,
                receiver: Some(r),
                ret_ty,
                ..
            } => {
                if self.analysis.jdk()
                    && let Some(n) = self.group_of(r)
                    && let Some(n) = self.collection_element(n, method)
                {
                    return Put::Elem(n);
                }
                if let Some(class) = self.holder(&r.ty()) {
                    let mk = (class, method.name.clone(), method.descriptor.clone());
                    if self.shape.elem_returns.contains(&mk) {
                        if matches!(r.as_ref(), IrExpr::This(_)) {
                            return Put::Var(key.0.clone());
                        }
                        if let Some(n) = self.group_of(r) {
                            return Put::Elem(n);
                        }
                    }
                }
                declared(ret_ty).map_or(Put::Top, Put::Class)
            }
            IrExpr::Local(lv, ty) => {
                let idx = m
                    .params
                    .iter()
                    .position(|p| p.slot == lv.slot && p.ir_type.bucket() == lv.bucket);
                if let Some(i) = idx {
                    let elem = self
                        .shape
                        .elem_params
                        .get(&key)
                        .is_some_and(|s| s.contains(&i));
                    let ro = self.readonly.get(&key).is_some_and(|s| s.contains(lv));
                    if elem && ro {
                        return Put::Var(key.0.clone());
                    }
                    return declared(ty).map_or(Put::Top, Put::Class);
                }
                let d = m.locals.get(lv).and_then(declared).or_else(|| declared(ty));
                Put::Local(Loc::Local(key, *lv), d)
            }
            IrExpr::Temp(id, ty) => Put::Local(Loc::Temp(key, *id), declared(ty)),
            IrExpr::StackReg(r, ty) => {
                let d = m
                    .stack_regs
                    .get(r)
                    .and_then(declared)
                    .or_else(|| declared(ty));
                Put::Local(Loc::Stack(key, *r), d)
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                let a = self.put(then_expr, m);
                if matches!(else_expr.as_ref(), IrExpr::Null) {
                    return a;
                }
                if matches!(then_expr.as_ref(), IrExpr::Null) {
                    return self.put(else_expr, m);
                }
                Put::Join(Box::new(a), Box::new(self.put(else_expr, m)))
            }
            _ => declared(&e.ty()).map_or(Put::Top, Put::Class),
        }
    }
}

impl Generics {
    /// What was found, for debugging (`LAZARUS_DEBUG_GENERICS`).
    pub fn describe(&self) -> String {
        let mut out = String::new();
        let mut bound: Vec<_> = self.bound.iter().collect();
        bound.sort();
        for (c, b) in bound {
            out.push_str(&format!("container {c}<T extends {b}>\n"));
        }
        let mut args: Vec<String> = self
            .args
            .iter()
            .chain(&self.jdk_collections)
            .map(|(l, a)| format!("  {l:?} = {a:?}\n"))
            .collect();
        args.sort();
        out.extend(args);
        let mut vars: Vec<String> = self
            .var_locals
            .iter()
            .map(|l| format!("  var {l:?}\n"))
            .collect();
        vars.sort();
        out.extend(vars);
        out
    }

    fn is_sub(&self, a: &str, b: &str) -> bool {
        let mut c = a;
        for _ in 0..64 {
            match self.supers.get(c) {
                Some(s) if s == b => return true,
                Some(s) => c = s,
                None => return false,
            }
        }
        false
    }

    fn common_class(&self, a: &str, b: &str) -> Option<String> {
        let mut chain: Vec<&str> = vec![a];
        let mut c = a;
        while let Some(s) = self.supers.get(c) {
            chain.push(s);
            c = s;
        }
        let mut d = b;
        loop {
            if chain.contains(&d) {
                return (d != OBJECT).then(|| d.to_string());
            }
            d = self.supers.get(d)?;
        }
    }

    fn resolve_field(&self, owner: &str, name: &str, desc: &str) -> (String, String, String) {
        let mut c = owner.to_string();
        for _ in 0..64 {
            if self
                .fields
                .contains(&(c.clone(), name.to_string(), desc.to_string()))
            {
                return (c, name.to_string(), desc.to_string());
            }
            match self.supers.get(&c) {
                Some(s) => c = s.clone(),
                None => break,
            }
        }
        (owner.to_string(), name.to_string(), desc.to_string())
    }

    pub fn comparison_arg(&self, class: &str, interface: &str) -> Option<&FieldType> {
        match interface {
            comparable::COMPARABLE => self.comparable_args.get(class),
            comparable::COMPARATOR => self.comparator_args.get(class),
            _ => None,
        }
    }

    pub fn comparator_delegate(&self, class: &str) -> Option<&MemberRef> {
        self.comparator_delegates.get(class)
    }

    pub fn signature_field(&self, field: &MemberRef) -> Option<&FieldType> {
        if !field
            .descriptor
            .strip_prefix('L')
            .and_then(|d| d.strip_suffix(';'))
            .is_some_and(signatures::parameterized_interface)
        {
            return None;
        }
        let key = self.resolve_field(&field.owner, &field.name, &field.descriptor);
        self.signature_members.fields.get(&key)
    }

    pub fn signature_method(&self, member: &MemberRef) -> Option<&signatures::MethodArguments> {
        if self.signature_members.methods.is_empty()
            || !signatures::member_uses_interface(&member.descriptor)
        {
            return None;
        }
        let key = self.resolve_method(&member.owner, &member.name, &member.descriptor)?;
        self.signature_members.methods.get(&key)
    }

    fn resolve_method(&self, owner: &str, name: &str, desc: &str) -> Option<MethodKey> {
        let mut c = owner.to_string();
        for _ in 0..64 {
            let key = (c.clone(), name.to_string(), desc.to_string());
            if self.methods.contains(&key) {
                return Some(key);
            }
            c = self.supers.get(&c)?.clone();
        }
        None
    }

    pub fn is_elem_param(&self, key: &MethodKey, i: usize) -> bool {
        self.elem_params.get(key).is_some_and(|s| s.contains(&i))
    }

    pub fn is_elem_return(&self, key: &MethodKey) -> bool {
        self.elem_returns.contains(key)
    }

    pub fn arg(&self, loc: &Loc) -> Option<&Arg> {
        self.jdk_collections.get(loc).or_else(|| self.args.get(loc))
    }

    /// Includes nested generic declarations, which do not prove a runtime JVM check redundant.
    pub(super) fn annotation_arg(&self, loc: &Loc) -> Option<&Arg> {
        self.nested_argument(loc).or_else(|| self.arg(loc))
    }

    pub(super) fn field_annotation_arg(&self, owner: &str, name: &str, desc: &str) -> Option<&Arg> {
        let (o, n, d) = self.resolve_field(owner, name, desc);
        self.annotation_arg(&Loc::Field(o, n, d))
    }

    pub fn field_arg(&self, owner: &str, name: &str, desc: &str) -> Option<&Arg> {
        let (o, n, d) = self.resolve_field(owner, name, desc);
        self.arg(&Loc::Field(o, n, d))
    }

    pub fn is_var_local(&self, loc: &Loc) -> bool {
        self.var_locals.contains(loc)
    }

    /// The container class a value of this type holds (directly or in arrays).
    pub fn container_of(&self, ty: &IrType) -> Option<&str> {
        fn inner(e: &ArrayElemType) -> Option<&String> {
            match e {
                ArrayElemType::Ref(c) => Some(c),
                ArrayElemType::Array(x) => inner(x),
                _ => None,
            }
        }
        let c = match ty {
            IrType::Ref(c) => c,
            IrType::Array(e) => inner(e)?,
            _ => return None,
        };
        if let Some(class) = jdk_collection(c) {
            return Some(class);
        }
        if let Some((class, _)) = self.pairs.get_key_value(c) {
            return Some(class);
        }
        self.bound.get_key_value(c).map(|(k, _)| k.as_str())
    }

    /// The type argument of the containers an expression of method `key` evaluates to;
    /// `temps` are extra temps of the emitted body.
    pub fn expr_arg<'a>(
        &'a self,
        key: &MethodKey,
        e: &IrExpr,
        temps: &'a HashMap<u32, Arg>,
    ) -> Option<&'a Arg> {
        match e {
            IrExpr::Local(lv, _) => self.arg(&Loc::Local(key.clone(), *lv)),
            IrExpr::Temp(id, _) => self
                .arg(&Loc::Temp(key.clone(), *id))
                .or_else(|| temps.get(id)),
            IrExpr::StackReg(r, _) => self.arg(&Loc::Stack(key.clone(), *r)),
            IrExpr::GetField {
                field, receiver, ..
            } if !matches!(receiver.as_ref(), IrExpr::This(_))
                && self.parametric_fields.contains(&self.resolve_field(
                    &field.owner,
                    &field.name,
                    &field.descriptor,
                )) =>
            {
                self.expr_arg(key, receiver, temps)
            }
            IrExpr::GetStatic { field, .. } | IrExpr::GetField { field, .. } => {
                self.field_arg(&field.owner, &field.name, &field.descriptor)
            }
            IrExpr::CheckCast {
                expr,
                target: IrType::Ref(c),
            } if c == ITERATOR => self.iterator_arg(key, expr, temps),
            IrExpr::CheckCast {
                target: IrType::Ref(c),
                ..
            } if jdk_collection(c).is_some() => self.jdk_collection_arg(key, e),
            IrExpr::ArrayLoad { array, .. } | IrExpr::CheckCast { expr: array, .. } => {
                self.expr_arg(key, array, temps)
            }
            IrExpr::Invoke {
                method, receiver, ..
            } => {
                if collections::is_view(method) {
                    return self.jdk_collection_arg(key, e);
                }
                // A raw use of an internal forwarding interface has no proven element type.
                if method.name == "iterator" && self.iteration_aliases.contains_key(&method.owner) {
                    return None;
                }
                let k = self.resolve_method(&method.owner, &method.name, &method.descriptor)?;
                if let Some(r) = receiver
                    && !matches!(r.as_ref(), IrExpr::This(_))
                    && self.parametric_returns.contains(&k)
                {
                    return self.expr_arg(key, r, temps);
                }
                self.arg(&Loc::Return(k))
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                if matches!(then_expr.as_ref(), IrExpr::Null) {
                    return self.expr_arg(key, else_expr, temps);
                }
                let a = self.expr_arg(key, then_expr, temps)?;
                (matches!(else_expr.as_ref(), IrExpr::Null)
                    || self.expr_arg(key, else_expr, temps) == Some(a))
                .then_some(a)
            }
            _ => None,
        }
    }

    /// What an element a container hands out is, when the call is to one of its methods
    /// returning `T`: `Some(None)` for the `T` of the method's own class, `Some(Some(x))` for a
    /// class `x`; `None` when it is not such a call or the container has no argument.
    pub fn elem_of<'a>(
        &'a self,
        key: &MethodKey,
        e: &IrExpr,
        temps: &'a HashMap<u32, Arg>,
    ) -> Option<Option<&'a str>> {
        let IrExpr::Invoke {
            method,
            receiver: Some(r),
            ..
        } = e
        else {
            return None;
        };
        let class = self.container_of(&r.ty())?;
        if !self.elem_returns.contains(&(
            class.to_string(),
            method.name.clone(),
            method.descriptor.clone(),
        )) {
            return None;
        }
        if matches!(r.as_ref(), IrExpr::This(_)) {
            return Some(None);
        }
        match self.expr_arg(key, r, temps)? {
            Arg::Class(x) => Some(Some(x.as_str())),
            Arg::Pair { .. } | Arg::Array(_) | Arg::Map { .. } | Arg::Parameterized { .. } => None,
            Arg::Var => Some(None),
        }
    }

    /// Whether the emitted code types an expression of method `key` (in a container class) as
    /// the class's `T`.
    pub fn is_var_expr(&self, key: &MethodKey, e: &IrExpr, temps: &HashMap<u32, Arg>) -> bool {
        match e {
            IrExpr::Null => true,
            IrExpr::ArrayLoad { .. } => self.iterator_array_read(&key.0, e),
            IrExpr::Local(lv, _) => self.var_locals.contains(&Loc::Local(key.clone(), *lv)),
            IrExpr::Temp(id, _) => self.var_locals.contains(&Loc::Temp(key.clone(), *id)),
            IrExpr::StackReg(r, _) => self.var_locals.contains(&Loc::Stack(key.clone(), *r)),
            IrExpr::Invoke { .. } => matches!(self.elem_of(key, e, temps), Some(None)),
            IrExpr::CheckCast {
                expr,
                target: IrType::Ref(x),
            } => {
                self.is_var_expr(key, expr, temps)
                    && self
                        .bound
                        .get(&key.0)
                        .is_some_and(|b| b == x || x == OBJECT || self.is_sub(b, x))
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.is_var_expr(key, then_expr, temps) && self.is_var_expr(key, else_expr, temps),
            _ => false,
        }
    }

    /// The element class the emitter can use in place of the erased IR type at this use,
    /// including when deciding whether a JVM checkcast can be omitted.
    pub fn narrowed_type(
        &self,
        key: &MethodKey,
        e: &IrExpr,
        temps: &HashMap<u32, Arg>,
    ) -> Option<IrType> {
        if let IrExpr::Invoke { method, .. } = e
            && method.name == "next"
            && method.descriptor == "()Ljava/lang/Object;"
            && let Some(arg) = self.iterator_elements.get(&method.owner)
        {
            return arg.ir_type();
        }
        if let IrExpr::GetField {
            field, receiver, ..
        } = e
            && let Some(slot) = self.pair_component(&field.owner, &field.name, &field.descriptor)
            && let Some(Arg::Pair { class, parts }) = self.expr_arg(key, receiver, temps)
            && class == &field.owner
        {
            return parts[slot].clone().map(IrType::Ref);
        }
        if let Some(ty) = self.collection_read_type(key, e) {
            return Some(ty);
        }
        if !self.iterator_read_is_guarded(key, e) {
            return None;
        }
        match self.elem_of(key, e, temps)? {
            Some(x) => Some(IrType::Ref(x.to_string())),
            None => self
                .bound
                .get(&key.0)
                .filter(|b| b.as_str() != OBJECT)
                .map(|b| IrType::Ref(b.clone())),
        }
    }
}

/// `C` in a rendered type (as a whole word, not a member access) with its argument.
pub fn apply_arg(ts: &str, class_ts: &str, arg_ts: &str) -> String {
    replace_word(ts, class_ts, &format!("{class_ts}<{arg_ts}>"), true)
}

/// Replaces `word` (whole identifier) in `ts`; with `types_only`, not where a `.` follows (a
/// static member) or `<` (already given an argument).
pub fn replace_word(ts: &str, word: &str, with: &str, types_only: bool) -> String {
    let bytes = ts.as_bytes();
    let w = word.as_bytes();
    let ident = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let mut out = String::with_capacity(ts.len() + 8);
    let (mut i, mut copied) = (0, 0);
    while i < bytes.len() {
        if bytes[i..].starts_with(w)
            && (i == 0 || !ident(bytes[i - 1]) && bytes[i - 1] != b'.')
            && bytes.get(i + w.len()).is_none_or(|&c| !ident(c))
            && !(types_only && matches!(bytes.get(i + w.len()), Some(b'.') | Some(b'<')))
        {
            out.push_str(&ts[copied..i]);
            out.push_str(with);
            i += w.len();
            copied = i;
        } else {
            i += 1;
        }
    }
    out.push_str(&ts[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::{AccessFlags, ConstantPool, FieldInfo, MemberRef, MethodInfo};
    use lazarus_ir::{InvokeKind, IrBlock, IrParam, TypeBucket};

    mod jdk_lists;
    mod jdk_maps;

    fn class(
        name: &str,
        sup: &str,
        fields: &[(&str, &str, bool)],
        methods: &[(&str, &str, bool)],
    ) -> ClassFile {
        ClassFile {
            minor_version: 0,
            major_version: 49,
            constant_pool: ConstantPool {
                entries: Vec::new(),
            },
            access_flags: AccessFlags(AccessFlags::PUBLIC),
            this_class: name.to_string(),
            super_class: Some(sup.to_string()),
            interfaces: Vec::new(),
            fields: fields
                .iter()
                .map(|(n, d, st)| FieldInfo {
                    access_flags: AccessFlags(if *st { AccessFlags::STATIC } else { 0 }),
                    name: n.to_string(),
                    descriptor: d.to_string(),
                    constant_value: None,
                    signature: None,
                })
                .collect(),
            methods: methods
                .iter()
                .map(|(n, d, st)| MethodInfo {
                    access_flags: AccessFlags(if *st { AccessFlags::STATIC } else { 0 }),
                    name: n.to_string(),
                    descriptor: d.to_string(),
                    code: None,
                    exceptions: Vec::new(),
                    signature: None,
                })
                .collect(),
            source_file: None,
            signature: None,
            inner_classes: Vec::new(),
        }
    }

    fn method(
        class: &str,
        name: &str,
        desc: &str,
        is_static: bool,
        stmts: Vec<IrStmt>,
        ret: Option<IrExpr>,
    ) -> IrMethod {
        let md = parse_method_descriptor(desc).unwrap();
        let mut slot = if is_static { 0 } else { 1 };
        let params = md
            .params
            .iter()
            .map(|ft| {
                let p = IrParam {
                    slot,
                    field_type: ft.clone(),
                    ir_type: IrType::from_field_type(ft),
                };
                slot += 1;
                p
            })
            .collect();
        IrMethod {
            class_name: class.to_string(),
            method_name: name.to_string(),
            descriptor: desc.to_string(),
            is_static,
            params,
            return_type: md.ret.clone(),
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts,
                terminator: IrTerminator::Return(ret),
                exception_edges: Vec::new(),
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        }
    }

    fn r(c: &str) -> IrType {
        IrType::Ref(c.to_string())
    }

    fn member(owner: &str, name: &str, desc: &str) -> MemberRef {
        MemberRef {
            owner: owner.to_string(),
            name: name.to_string(),
            descriptor: desc.to_string(),
            is_interface: false,
        }
    }

    fn get(owner: &str, name: &str, desc: &str) -> IrExpr {
        IrExpr::GetStatic {
            field: member(owner, name, desc),
            ty: r(&desc[1..desc.len() - 1]),
        }
    }

    fn put(owner: &str, name: &str, desc: &str, value: IrExpr) -> IrStmt {
        IrStmt::PutStatic {
            field: member(owner, name, desc),
            value,
        }
    }

    fn new(c: &str, desc: &str, args: Vec<IrExpr>) -> IrExpr {
        IrExpr::NewObject {
            class: c.to_string(),
            ctor_desc: desc.to_string(),
            args,
        }
    }

    fn invoke(
        recv: IrExpr,
        owner: &str,
        name: &str,
        desc: &str,
        args: Vec<IrExpr>,
        ret: IrType,
    ) -> IrExpr {
        IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method: member(owner, name, desc),
            receiver: Some(Box::new(recv)),
            args,
            ret_ty: ret,
        }
    }

    fn call(recv: IrExpr, owner: &str, name: &str, desc: &str, args: Vec<IrExpr>) -> IrStmt {
        IrStmt::Expr(invoke(recv, owner, name, desc, args, IrType::Void))
    }

    /// A node class `N` (with subclasses `X` and `Y`), a list `L` of them with a method moving
    /// its nodes to another list, an iterator `I` over a list, and statics holding lists of `X`
    /// (`a`, `c`) and of `Y` (`b`) and an iterator over `a`.
    fn program(move_between: bool) -> (Vec<ClassFile>, Vec<Vec<IrMethod>>) {
        let obj = "java/lang/Object";
        let classes = vec![
            class("N", obj, &[], &[]),
            class("X", "N", &[], &[]),
            class("Y", "N", &[], &[]),
            class(
                "L",
                obj,
                &[("s", "LN;", false)],
                &[
                    ("push", "(LN;)V", false),
                    ("pop", "()LN;", false),
                    ("moveTo", "(LL;)V", false),
                    ("<init>", "()V", false),
                ],
            ),
            class(
                "I",
                obj,
                &[("l", "LL;", false)],
                &[("<init>", "(LL;)V", false), ("next", "()LN;", false)],
            ),
            class(
                "H",
                obj,
                &[
                    ("a", "LL;", true),
                    ("b", "LL;", true),
                    ("c", "LL;", true),
                    ("it", "LI;", true),
                ],
                &[("<clinit>", "()V", true)],
            ),
        ];
        let other = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Ref,
            },
            r("L"),
        );
        let list = vec![
            method("L", "push", "(LN;)V", false, Vec::new(), None),
            method("L", "pop", "()LN;", false, Vec::new(), Some(IrExpr::Null)),
            // moveTo(other): other.push(this.pop())
            method(
                "L",
                "moveTo",
                "(LL;)V",
                false,
                vec![call(
                    other.clone(),
                    "L",
                    "push",
                    "(LN;)V",
                    vec![invoke(
                        IrExpr::This("L".to_string()),
                        "L",
                        "pop",
                        "()LN;",
                        Vec::new(),
                        r("N"),
                    )],
                )],
                None,
            ),
            method("L", "<init>", "()V", false, Vec::new(), None),
        ];
        let iter = vec![
            method(
                "I",
                "<init>",
                "(LL;)V",
                false,
                vec![IrStmt::PutField {
                    receiver: IrExpr::This("I".to_string()),
                    field: member("I", "l", "LL;"),
                    value: other,
                }],
                None,
            ),
            method("I", "next", "()LN;", false, Vec::new(), Some(IrExpr::Null)),
        ];
        let mut init = vec![
            put("H", "a", "LL;", new("L", "()V", Vec::new())),
            put("H", "b", "LL;", new("L", "()V", Vec::new())),
            put("H", "c", "LL;", new("L", "()V", Vec::new())),
            call(
                get("H", "a", "LL;"),
                "L",
                "push",
                "(LN;)V",
                vec![new("X", "()V", Vec::new())],
            ),
            call(
                get("H", "b", "LL;"),
                "L",
                "push",
                "(LN;)V",
                vec![new("Y", "()V", Vec::new())],
            ),
            call(
                get("H", "c", "LL;"),
                "L",
                "push",
                "(LN;)V",
                vec![new("X", "()V", Vec::new())],
            ),
            put(
                "H",
                "it",
                "LI;",
                new("I", "(LL;)V", vec![get("H", "a", "LL;")]),
            ),
            call(
                get("H", "a", "LL;"),
                "L",
                "moveTo",
                "(LL;)V",
                vec![get("H", "c", "LL;")],
            ),
        ];
        if move_between {
            init.push(call(
                get("H", "a", "LL;"),
                "L",
                "moveTo",
                "(LL;)V",
                vec![get("H", "b", "LL;")],
            ));
        }
        let methods = vec![
            Vec::new(),
            Vec::new(),
            Vec::new(),
            list,
            iter,
            vec![method("H", "<clinit>", "()V", true, init, None)],
        ];
        (classes, methods)
    }

    fn analyse_program(move_between: bool) -> Generics {
        let (classes, methods) = program(move_between);
        let internal: BTreeSet<String> = classes.iter().map(|c| c.this_class.clone()).collect();
        find_generics(
            &classes,
            &methods,
            &internal,
            &BTreeSet::new(),
            &HashMap::new(),
            &BTreeSet::new(),
        )
    }

    fn field(g: &Generics, owner: &str, name: &str) -> Option<Arg> {
        let desc = if name == "it" { "LI;" } else { "LL;" };
        g.field_arg(owner, name, desc).cloned()
    }

    fn class_arg(c: &str) -> Option<Arg> {
        Some(Arg::Class(c.to_string()))
    }

    #[test]
    fn pair_components_follow_writes_and_returns_but_stop_at_erased_aliases() {
        let obj = "Ljava/lang/Object;";
        let ctor = "(Ljava/lang/Object;Ljava/lang/Object;)V";
        let fields = [
            ("saved", "LP;", true),
            ("other", "LP;", true),
            ("raw", "LP;", true),
            ("cache", "LC;", true),
            ("alias", "LC;", true),
        ];
        let classes = vec![
            class("X", OBJECT, &[], &[]),
            class("Y", OBJECT, &[], &[]),
            class(
                "P",
                OBJECT,
                &[("b", obj, false), ("a", obj, false)],
                &[("<init>", ctor, false)],
            ),
            class(
                "C",
                OBJECT,
                &[("shared", obj, true)],
                &[
                    ("store", "(Ljava/lang/Object;)V", false),
                    ("find", "()Ljava/lang/Object;", false),
                ],
            ),
            class(
                "H",
                OBJECT,
                &fields,
                &[("<clinit>", "()V", true), ("result", "()LP;", true)],
            ),
        ];
        let local = |slot| {
            IrExpr::Local(
                LocalVar {
                    slot,
                    bucket: TypeBucket::Ref,
                },
                r(OBJECT),
            )
        };
        let write = |receiver, name, value| IrStmt::PutField {
            field: member("P", name, obj),
            receiver,
            value,
        };
        let pair = |a, b| new("P", ctor, vec![a, b]);
        let make = |c| new(c, "()V", vec![]);
        let held = |f| get("H", f, "LP;");
        let cache = |f| get("H", f, "LC;");
        let cache_read = || {
            invoke(
                cache("alias"),
                "C",
                "find",
                "()Ljava/lang/Object;",
                vec![],
                r(OBJECT),
            )
        };
        let component = |receiver, name| IrExpr::GetField {
            field: member("P", name, obj),
            receiver: Box::new(receiver),
            ty: r(OBJECT),
        };
        let methods = vec![
            vec![],
            vec![],
            vec![method(
                "P",
                "<init>",
                ctor,
                false,
                vec![
                    write(IrExpr::This("P".into()), "b", local(2)),
                    write(IrExpr::This("P".into()), "a", local(1)),
                ],
                None,
            )],
            vec![
                method(
                    "C",
                    "store",
                    "(Ljava/lang/Object;)V",
                    false,
                    vec![put("C", "shared", obj, local(1))],
                    None,
                ),
                method(
                    "C",
                    "find",
                    "()Ljava/lang/Object;",
                    false,
                    vec![],
                    Some(get("C", "shared", obj)),
                ),
            ],
            vec![
                method(
                    "H",
                    "<clinit>",
                    "()V",
                    true,
                    vec![
                        put("H", "saved", "LP;", pair(IrExpr::Null, IrExpr::Null)),
                        write(held("saved"), "a", make("X")),
                        write(held("saved"), "b", make("Y")),
                        put("H", "other", "LP;", pair(make("Y"), make("X"))),
                        // A conflicting write invalidates only the first component.
                        write(held("other"), "a", make("X")),
                        put("H", "raw", "LP;", pair(make("X"), make("Y"))),
                        IrStmt::Expr(IrExpr::Invoke {
                            kind: InvokeKind::Static,
                            method: member("External", "take", "(Ljava/lang/Object;)V"),
                            receiver: None,
                            args: vec![held("raw")],
                            ret_ty: IrType::Void,
                        }),
                        put("H", "cache", "LC;", make("C")),
                        put("H", "alias", "LC;", cache("cache")),
                        call(
                            cache("cache"),
                            "C",
                            "store",
                            "(Ljava/lang/Object;)V",
                            vec![pair(make("Y"), make("X"))],
                        ),
                        // The cache still contains a P, but another reference changed P.a.
                        write(
                            IrExpr::CheckCast {
                                expr: Box::new(get("C", "shared", obj)),
                                target: r("P"),
                            },
                            "a",
                            make("X"),
                        ),
                    ],
                    None,
                ),
                method("H", "result", "()LP;", true, vec![], Some(held("saved"))),
            ],
        ];
        let internal = classes.iter().map(|c| c.this_class.clone()).collect();
        let g = find_generics(
            &classes,
            &methods,
            &internal,
            &BTreeSet::new(),
            &HashMap::new(),
            &BTreeSet::new(),
        );
        let expected = |a: Option<&str>, b: &str| Arg::Pair {
            class: "P".into(),
            parts: [a.map(str::to_string), Some(b.into())],
        };
        let k = ("H".into(), "result".into(), "()LP;".into());
        assert_eq!(
            g.arg(&Loc::Return(k.clone())),
            Some(&expected(Some("X"), "Y"))
        );
        assert_eq!(g.field_arg("H", "other", "LP;"), Some(&expected(None, "X")));
        assert_eq!(g.field_arg("H", "raw", "LP;"), None);
        assert_eq!(
            g.field_arg("H", "alias", "LC;"),
            Some(&Arg::Class("P".into()))
        );
        for (receiver, name, ty) in [
            (held("saved"), "a", Some(r("X"))),
            (held("other"), "a", None),
            (held("other"), "b", Some(r("X"))),
            (held("raw"), "a", None),
            (
                IrExpr::CheckCast {
                    expr: Box::new(cache_read()),
                    target: r("P"),
                },
                "a",
                None,
            ),
        ] {
            assert_eq!(
                g.narrowed_type(&k, &component(receiver, name), &HashMap::new()),
                ty
            );
        }
    }

    #[test]
    fn each_list_holds_what_is_put_in_it_and_an_iterator_what_its_list_holds() {
        let g = analyse_program(false);
        assert_eq!(g.bound.get("L").map(String::as_str), Some("N"));
        assert_eq!(g.bound.get("I").map(String::as_str), Some("N"));
        assert_eq!(field(&g, "H", "a"), class_arg("X"));
        assert_eq!(field(&g, "H", "b"), class_arg("Y"));
        // moving the nodes of `a` into `c` ties the two, which both hold `X`
        assert_eq!(field(&g, "H", "c"), class_arg("X"));
        assert_eq!(field(&g, "H", "it"), class_arg("X"));
        // inside the classes, their own `T`
        assert_eq!(field(&g, "I", "l"), Some(Arg::Var));
        let move_to = ("L".to_string(), "moveTo".to_string(), "(LL;)V".to_string());
        let param = Loc::Local(
            move_to,
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Ref,
            },
        );
        assert_eq!(g.arg(&param), Some(&Arg::Var));
    }

    #[test]
    fn moving_nodes_between_lists_of_different_classes_types_neither() {
        let g = analyse_program(true);
        assert_eq!(field(&g, "H", "a"), None);
        assert_eq!(field(&g, "H", "b"), None);
        assert_eq!(field(&g, "H", "it"), None);
    }

    #[test]
    fn interface_default_iterator_does_not_narrow_dispatch_to_an_implementor() {
        let factory = "()Ljava/util/Iterator;";
        let iterable = "java/lang/Iterable";
        let owners = [("Farm", "Plums", "Plum"), ("Override", "Opals", "Opal")];
        let mut g = Generics::default();
        let mut classes = Vec::new();
        let mut methods = Vec::new();
        for (owner, backing, item) in owners {
            let mut cf = class(owner, OBJECT, &[], &[("iterator", factory, false)]);
            if owner == "Farm" {
                cf.access_flags = AccessFlags(AccessFlags::INTERFACE | AccessFlags::ABSTRACT);
                cf.interfaces.push(iterable.into());
            } else {
                cf.interfaces.push("Farm".into());
            }
            classes.push(cf);
            let source = (backing.to_owned(), "iterator".into(), factory.into());
            let arg = Arg::Class(item.into());
            g.methods.insert(source.clone());
            g.args.insert(Loc::Return(source), arg.clone());
            g.iterator_factories.insert(backing.into(), arg);
            let result = invoke(
                new(backing, "()V", vec![]),
                backing,
                "iterator",
                factory,
                vec![],
                r(ITERATOR),
            );
            methods.push(vec![method(
                owner,
                "iterator",
                factory,
                false,
                vec![],
                Some(result),
            )]);
        }
        iterators::infer_delegates(&mut g, &classes, &methods, &BTreeSet::new());
        assert_eq!(g.iterator_interface_arg("Farm", iterable), None);
        assert_eq!(
            g.iterator_interface_arg("Override", iterable),
            Some(&Arg::Class("Opal".into()))
        );
    }

    #[test]
    fn queue_snapshots_allow_sorting_but_reject_array_writes_or_escapes() {
        let owner = "Heap";
        let base = "java/util/AbstractQueue";
        let desc = "()[Ljava/lang/Object;";
        let arr = IrType::Array(Box::new(ArrayElemType::Ref(OBJECT.into())));
        let slot = LocalVar {
            slot: 1,
            bucket: TypeBucket::Ref,
        };
        let local = IrExpr::Local(slot, arr.clone());
        let snapshot = IrExpr::Invoke {
            kind: InvokeKind::Special,
            method: member(base, "toArray", desc),
            receiver: Some(Box::new(IrExpr::This(owner.into()))),
            args: vec![],
            ret_ty: arr.clone(),
        };
        let op = |c, n| {
            IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Static,
                method: member(c, n, "([Ljava/lang/Object;)V"),
                receiver: None,
                args: vec![local.clone()],
                ret_ty: IrType::Void,
            })
        };
        let overwrite = IrStmt::ArrayStore {
            elem: ArrayElemType::Ref(OBJECT.into()),
            array: local.clone(),
            index: IrExpr::IntConst(0),
            value: new("Unrelated", "()V", vec![]),
        };
        for (effect, trusted) in [
            (op("java/util/Arrays", "sort"), true),
            (op("Foreign", "sort"), false),
            (overwrite, false),
        ] {
            let cf = class(owner, base, &[], &[("toArray", desc, false)]);
            let m = method(
                owner,
                "toArray",
                desc,
                false,
                vec![
                    IrStmt::AssignLocal {
                        dst: slot,
                        value: snapshot.clone(),
                    },
                    effect,
                ],
                Some(local.clone()),
            );
            let k = (owner.into(), "toArray".into(), desc.into());
            let mut g = Generics::default();
            g.parametric_returns.insert((
                owner.into(),
                "iterator".into(),
                "()Ljava/util/Iterator;".into(),
            ));
            g.elem_params.insert(
                (owner.into(), "offer".into(), "(Ljava/lang/Object;)Z".into()),
                BTreeSet::from([0]),
            );
            for name in ["peek", "poll"] {
                g.elem_returns
                    .insert((owner.into(), name.into(), "()Ljava/lang/Object;".into()));
            }
            iterators::infer_delegates(&mut g, &[cf], &[vec![m]], &BTreeSet::new());
            assert_eq!(g.queue_element_array_return(&k), trusted);
            assert_eq!(g.iterator_interface_arg(owner, base).is_some(), trusted);
        }
    }

    #[test]
    fn erased_forwarding_interface_keeps_each_implementations_element() {
        let iterable = "java/lang/Iterable";
        let next = "()Ljava/lang/Object;";
        let factory = "()Ljava/util/Iterator;";
        let mut alias = class("Source", OBJECT, &[], &[("iterator", factory, false)]);
        alias.access_flags = AccessFlags(AccessFlags::INTERFACE | AccessFlags::ABSTRACT);
        alias.interfaces.push(iterable.into());
        alias.methods[0].access_flags = AccessFlags(AccessFlags::ABSTRACT);
        let mut classes = vec![alias];
        let mut methods = vec![Vec::new()];
        for (owner, cursor, item) in [
            ("Pages", "PageCursor", "Page"),
            ("Skills", "SkillCursor", "Skill"),
        ] {
            let mut source = class(owner, OBJECT, &[], &[("iterator", factory, false)]);
            source.interfaces.push("Source".into());
            let mut view = class(cursor, OBJECT, &[], &[("next", next, false)]);
            view.interfaces.push(ITERATOR.into());
            classes.extend([source, view, class(item, OBJECT, &[], &[])]);
            methods.extend([
                vec![method(
                    owner,
                    "iterator",
                    factory,
                    false,
                    vec![],
                    Some(new(cursor, "()V", vec![])),
                )],
                vec![method(
                    cursor,
                    "next",
                    next,
                    false,
                    vec![],
                    Some(new(item, "()V", vec![])),
                )],
                vec![],
            ]);
        }
        let internal = classes.iter().map(|c| c.this_class.clone()).collect();
        let g = find_generics(
            &classes,
            &methods,
            &internal,
            &BTreeSet::new(),
            &HashMap::new(),
            &BTreeSet::new(),
        );
        assert_eq!(
            g.iterator_interface_arg("Source", iterable),
            Some(&Arg::Var)
        );
        assert_eq!(
            g.iterator_interface_arg("Pages", "Source"),
            Some(&Arg::Class("Page".into()))
        );
        assert_eq!(
            g.iterator_interface_arg("Skills", "Source"),
            Some(&Arg::Class("Skill".into()))
        );
        let key = ("Use".into(), "walk".into(), "()V".into());
        let raw = invoke(
            get("Use", "input", "LSource;"),
            "Source",
            "iterator",
            factory,
            vec![],
            r(ITERATOR),
        );
        assert_eq!(g.iterator_arg(&key, &raw, &HashMap::new()), None);
        assert!(!g.iterator_factories.contains_key("Source"));
    }

    #[test]
    fn a_shared_iterator_cast_requires_an_uninterrupted_traversal_from_reset() {
        let mut g = Generics::default();
        let factory = "()Ljava/util/Iterator;";
        let source = ("Box".to_owned(), "iterator".into(), factory.into());
        let item = Arg::Class("Item".into());
        g.methods.insert(source.clone());
        g.args.insert(Loc::Return(source), item.clone());
        g.iterator_factories.insert("Box".into(), item);
        g.shared_iterator_factories.insert("Box".into());
        g.reset_iterator_factories.insert("Box".into());
        g.iterator_protocol_fields
            .insert(member("Node", "link", "LNode;"));
        g.fields
            .insert(("Node".into(), "link".into(), "LNode;".into()));
        g.supers.insert("Item".into(), "Node".into());
        let reference = |slot| LocalVar {
            slot,
            bucket: TypeBucket::Ref,
        };
        let slot = reference(2);
        let cursor = IrExpr::Local(slot, r(ITERATOR));
        let acquire = || {
            invoke(
                get("Host", "box", "LBox;"),
                "Box",
                "iterator",
                factory,
                vec![],
                r(ITERATOR),
            )
        };
        let reset = IrStmt::AssignLocal {
            dst: slot,
            value: acquire(),
        };
        let next = || {
            invoke(
                cursor.clone(),
                ITERATOR,
                "next",
                "()Ljava/lang/Object;",
                vec![],
                r(OBJECT),
            )
        };
        let has_next = invoke(
            cursor.clone(),
            ITERATOR,
            "hasNext",
            "()Z",
            vec![],
            IrType::Int,
        );
        let write = |field| IrStmt::PutField {
            field,
            receiver: IrExpr::Local(reference(0), r("Item")),
            value: IrExpr::Null,
        };
        let alias = IrStmt::Expr(acquire());
        let mutation = write(member("Item", "link", "LNode;"));
        let unrelated = write(member("Item", "chat", "Ljava/lang/String;"));
        let callback = call(
            IrExpr::Local(reference(1), r("Observer")),
            "Observer",
            "visit",
            "()V",
            vec![],
        );
        let nested = IrStmt::Expr(IrExpr::Invoke {
            kind: lazarus_ir::InvokeKind::Static,
            method: member(
                "Observer",
                "apply",
                "(Ljava/lang/Object;Ljava/lang/Object;)V",
            ),
            receiver: None,
            args: vec![acquire(), next()],
            ret_ty: IrType::Void,
        });
        let scenarios = [
            (
                "adjacent",
                vec![],
                vec![IrStmt::Expr(next()), unrelated],
                true,
            ),
            (
                "rawAfterEnd",
                vec![IrStmt::Expr(next())],
                vec![IrStmt::Expr(next())],
                false,
            ),
            (
                "aliasBefore",
                vec![alias.clone()],
                vec![IrStmt::Expr(next())],
                false,
            ),
            (
                "aliasBetween",
                vec![],
                vec![alias.clone(), IrStmt::Expr(next())],
                false,
            ),
            (
                "callbackOnBackedge",
                vec![],
                vec![IrStmt::Expr(next()), callback.clone()],
                false,
            ),
            (
                "linkWrite",
                vec![],
                vec![IrStmt::Expr(next()), mutation],
                false,
            ),
            ("siblingOperand", vec![], vec![nested], false),
            (
                "newTraversal",
                vec![callback, reset.clone()],
                vec![IrStmt::Expr(next())],
                true,
            ),
        ];
        for (name, before, body, guarded) in scenarios {
            let mut m = method(
                "Host",
                name,
                "(LItem;LObserver;)V",
                true,
                vec![reset.clone()],
                None,
            );
            m.locals.insert(slot, r(ITERATOR));
            m.blocks[0].stmts.extend(before);
            m.blocks[0].terminator = IrTerminator::Goto(1);
            for (id, stmts, terminator) in [
                (
                    1,
                    vec![],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: lazarus_ir::CmpOp::Ne,
                            lhs: has_next.clone(),
                            rhs: IrExpr::IntConst(0),
                        },
                        true_target: 2,
                        false_target: 3,
                    },
                ),
                (2, body, IrTerminator::Goto(1)),
                (3, vec![], IrTerminator::Return(None)),
            ] {
                let mut block = m.blocks[0].clone();
                block.id = id;
                block.stmts = stmts;
                block.terminator = terminator;
                m.blocks.push(block);
            }
            let k = (
                m.class_name.clone(),
                m.method_name.clone(),
                m.descriptor.clone(),
            );
            iterators::infer_locals(&mut g, &m, &BTreeSet::from([k.clone()]));
            assert!(
                !g.iterator_read_is_guarded(&k, &next()),
                "suspending {name}"
            );
            iterators::infer_locals(&mut g, &m, &BTreeSet::new());
            assert_eq!(g.iterator_read_is_guarded(&k, &next()), guarded, "{name}");
        }
    }

    #[test]
    fn erased_only_views_take_their_owners_element_type_when_new_or_exclusively_owned() {
        let factory = "()Ljava/util/Iterator;";
        let erased = "()Ljava/lang/Object;";
        for (cached, replaced) in [(false, false), (true, false), (true, true)] {
            let (mut classes, mut methods) = program(false);
            classes[3].interfaces.push("java/lang/Iterable".into());
            classes[4].interfaces.push(ITERATOR.into());
            classes[4].methods.retain(|m| m.name != "next");
            methods[4].retain(|m| m.method_name != "next");
            // Exercise a cursor instantiated only by its generic collection.
            methods[5][0].blocks[0]
                .stmts
                .retain(|s| !matches!(s, IrStmt::PutStatic { field, .. } if field.name == "it"));
            let owner = IrExpr::This("L".into());
            let view = IrExpr::This("I".into());
            let create = new("I", "(LL;)V", vec![owner.clone()]);
            let cache = member("L", "cached", "LI;");
            let factory_result = if cached {
                let extra = class("L", OBJECT, &[("cached", "LI;", false)], &[]);
                classes[3].fields.extend(extra.fields);
                let ctor = methods[3]
                    .iter_mut()
                    .find(|m| m.method_name == "<init>")
                    .unwrap();
                ctor.blocks[0].stmts.push(IrStmt::PutField {
                    field: cache.clone(),
                    receiver: owner.clone(),
                    value: create,
                });
                if replaced {
                    methods[5][0].blocks[0].stmts.push(IrStmt::PutField {
                        field: cache.clone(),
                        receiver: get("H", "a", "LL;"),
                        value: new("I", "(LL;)V", vec![get("H", "b", "LL;")]),
                    });
                }
                IrExpr::GetField {
                    field: cache,
                    receiver: Box::new(owner),
                    ty: r("I"),
                }
            } else {
                create
            };
            let held = IrExpr::GetField {
                field: member("I", "l", "LL;"),
                receiver: Box::new(view),
                ty: r("L"),
            };
            let element = invoke(held, "L", "pop", "()LN;", vec![], r("N"));
            for (index, m) in [
                (
                    3,
                    method(
                        "L",
                        "iterator",
                        factory,
                        false,
                        vec![],
                        Some(factory_result),
                    ),
                ),
                (4, method("I", "next", erased, false, vec![], Some(element))),
            ] {
                let extra = class(
                    &m.class_name,
                    OBJECT,
                    &[],
                    &[(&m.method_name, &m.descriptor, false)],
                );
                classes[index].methods.extend(extra.methods);
                methods[index].push(m);
            }
            let internal = classes.iter().map(|c| c.this_class.clone()).collect();
            let g = find_generics(
                &classes,
                &methods,
                &internal,
                &BTreeSet::new(),
                &HashMap::new(),
                &BTreeSet::new(),
            );
            assert_eq!(
                g.typed_iterator_interface("L", "java/lang/Iterable"),
                !replaced
            );
            assert_eq!(
                g.shared_iterator_factories.contains("L"),
                cached && !replaced
            );
        }
    }

    #[test]
    fn erased_iterators_keep_the_element_type_only_for_known_views_and_consistent_sources() {
        let list = IrExpr::GetField {
            field: member("I", "l", "LL;"),
            receiver: Box::new(IrExpr::This("I".into())),
            ty: r("L"),
        };
        let element = invoke(list.clone(), "L", "pop", "()LN;", vec![], r("N"));
        let sentinel = IrExpr::GetField {
            field: member("L", "s", "LN;"),
            receiver: Box::new(list.clone()),
            ty: r("N"),
        };
        let cursor = IrExpr::GetField {
            field: member("I", "cursor", "LN;"),
            receiver: Box::new(IrExpr::This("I".into())),
            ty: r("N"),
        };
        let factory = "()Ljava/util/Iterator;";
        let erased = "()Ljava/lang/Object;";
        let returning = |e| method("I", "next", erased, false, vec![], Some(e));
        let guarded = |head| {
            let mut m = returning(cursor.clone());
            let mut success = m.blocks[0].clone();
            success.id = 1;
            let mut empty = success.clone();
            empty.id = 2;
            empty.terminator = IrTerminator::Return(Some(IrExpr::Null));
            m.blocks[0].terminator = IrTerminator::CondBranch {
                cond: lazarus_ir::IrCondition::RefCmp {
                    eq: false,
                    lhs: cursor.clone(),
                    rhs: head,
                },
                true_target: 1,
                false_target: 2,
            };
            m.blocks.extend([success, empty]);
            m
        };
        let make = |f| {
            invoke(
                get("H", f, "LL;"),
                "L",
                "iterator",
                factory,
                vec![],
                r(ITERATOR),
            )
        };
        let local = |slot| LocalVar {
            slot,
            bucket: TypeBucket::Ref,
        };
        let read = |slot| IrExpr::Local(local(slot), r(ITERATOR));
        let next = |slot| invoke(read(slot), ITERATOR, "next", erased, vec![], r(OBJECT));
        let assign = |slot, value| IrStmt::AssignLocal {
            dst: local(slot),
            value,
        };
        for (next_method, trusted) in [
            (returning(element), true),
            (guarded(sentinel.clone()), true),
            (returning(cursor.clone()), false),
            (returning(sentinel.clone()), false),
            (
                guarded(IrExpr::GetField {
                    field: member("L", "other", "LN;"),
                    receiver: Box::new(list),
                    ty: r("N"),
                }),
                false,
            ),
            (returning(new("Y", "()V", vec![])), false),
        ] {
            let (mut classes, mut methods) = program(false);
            classes[3].interfaces.push("java/lang/Iterable".into());
            classes[4].interfaces.push(ITERATOR.into());
            for (i, name) in [(0, "link"), (3, "other"), (4, "cursor")] {
                let extra = class(&classes[i].this_class, OBJECT, &[(name, "LN;", false)], &[]);
                classes[i].fields.extend(extra.fields);
            }
            let own_head = IrExpr::GetField {
                field: member("L", "s", "LN;"),
                receiver: Box::new(IrExpr::This("L".into())),
                ty: r("N"),
            };
            let ctor = |m: &&mut IrMethod| m.method_name == "<init>";
            methods[3].iter_mut().find(ctor).unwrap().blocks[0]
                .stmts
                .extend([
                    IrStmt::PutField {
                        field: member("L", "s", "LN;"),
                        receiver: IrExpr::This("L".into()),
                        value: new("N", "()V", vec![]),
                    },
                    IrStmt::PutField {
                        field: member("N", "link", "LN;"),
                        receiver: own_head.clone(),
                        value: own_head,
                    },
                ]);
            methods[4].iter_mut().find(ctor).unwrap().blocks[0]
                .stmts
                .push(IrStmt::PutField {
                    field: member("I", "cursor", "LN;"),
                    receiver: IrExpr::This("I".into()),
                    value: IrExpr::GetField {
                        field: member("N", "link", "LN;"),
                        receiver: Box::new(sentinel.clone()),
                        ty: r("N"),
                    },
                });
            let mut add = |index: usize, m: IrMethod| {
                let info = class(
                    &m.class_name,
                    OBJECT,
                    &[],
                    &[(&m.method_name, &m.descriptor, m.is_static)],
                );
                classes[index].methods.extend(info.methods);
                methods[index].push(m);
            };
            add(
                3,
                method(
                    "L",
                    "iterator",
                    factory,
                    false,
                    vec![],
                    Some(new("I", "(LL;)V", vec![IrExpr::This("L".into())])),
                ),
            );
            add(4, next_method);
            let mut use_it = method(
                "H",
                "read",
                "(Ljava/util/Iterator;)V",
                true,
                vec![
                    assign(1, make("a")),
                    assign(2, read(1)),
                    assign(3, make("a")),
                    assign(3, make("b")),
                    assign(4, make("a")),
                    assign(4, read(0)),
                    assign(5, make("a")),
                    assign(6, make("a")),
                    assign(7, make("a")),
                ],
                None,
            );
            let k = ("H".into(), "read".into(), use_it.descriptor.clone());
            use_it
                .locals
                .extend((0..8).map(|s| (local(s), r(ITERATOR))));
            let block = |id, stmts, terminator| IrBlock {
                id,
                start_pc: id,
                stmts,
                terminator,
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            };
            use_it.blocks[0].terminator = IrTerminator::Goto(1);
            for (id, slot, count) in [(1, 5, 1), (3, 6, 2), (5, 7, 1)] {
                let check = IrTerminator::CondBranch {
                    cond: lazarus_ir::IrCondition::IntCmp {
                        op: lazarus_ir::CmpOp::Eq,
                        lhs: invoke(read(slot), ITERATOR, "hasNext", "()Z", vec![], IrType::Int),
                        rhs: IrExpr::IntConst(0),
                    },
                    true_target: id + 2,
                    false_target: id + 1,
                };
                use_it.blocks.push(block(id, vec![], check));
                use_it.blocks.push(block(
                    id + 1,
                    vec![IrStmt::Expr(next(slot)); count],
                    IrTerminator::Goto(id),
                ));
            }
            use_it.blocks.push(block(
                7,
                vec![IrStmt::Expr(next(7))],
                IrTerminator::Return(None),
            ));
            add(5, use_it);
            // A fixed wrapper and its delegate are deliberately in reverse dependency order.
            let nested = invoke(
                new("Wrapper", "()V", vec![]),
                "Wrapper",
                "iterator",
                factory,
                vec![],
                r(ITERATOR),
            );
            let mixed = IrExpr::Ternary {
                cond: Box::new(IrCondition::IsNull {
                    is_null: true,
                    expr: get("H", "a", "LL;"),
                }),
                then_expr: Box::new(make("a")),
                else_expr: Box::new(make("b")),
                ty: r(ITERATOR),
            };
            for (owner, result) in [
                ("Outer", nested),
                ("Wrapper", make("a")),
                ("Mixed", mixed),
                ("Cached", get("H", "old", "Ljava/util/Iterator;")),
            ] {
                let mut cf = class(owner, OBJECT, &[], &[("iterator", factory, false)]);
                cf.interfaces.push("java/lang/Iterable".into());
                classes.push(cf);
                methods.push(vec![method(
                    owner,
                    "iterator",
                    factory,
                    false,
                    vec![],
                    Some(result),
                )]);
            }
            let internal = classes.iter().map(|c| c.this_class.clone()).collect();
            let g = find_generics(
                &classes,
                &methods,
                &internal,
                &BTreeSet::new(),
                &HashMap::new(),
                &BTreeSet::new(),
            );
            assert_eq!(
                g.typed_iterator_interface("L", "java/lang/Iterable"),
                trusted
            );
            assert_eq!(g.typed_iterator_interface("I", ITERATOR), trusted);
            for owner in ["Outer", "Wrapper", "Mixed", "Cached"] {
                let expected = (trusted && matches!(owner, "Outer" | "Wrapper"))
                    .then(|| Arg::Class("X".into()));
                let key = (owner.to_owned(), "iterator".into(), factory.into());
                assert_eq!(
                    g.iterator_interface_arg(owner, "java/lang/Iterable"),
                    expected.as_ref()
                );
                assert_eq!(g.arg(&Loc::Return(key)), expected.as_ref());
                assert!(!g.bound.contains_key(owner));
            }
            for i in 0..8 {
                let typed = trusted && matches!(i, 1 | 2 | 5..=7);
                assert_eq!(
                    g.elem_of(&k, &next(i), &HashMap::new()),
                    typed.then_some(Some("X"))
                );
                let guarded = trusted && i == 5;
                assert_eq!(
                    g.narrowed_type(&k, &next(i), &HashMap::new()),
                    guarded.then(|| r("X"))
                );
            }
        }
    }
}
