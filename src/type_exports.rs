//! Public type contracts. Templates are compiler metadata, never VM values.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
const PARAM: &str = "_nexa_param_";
const ARG: &str = "_nexa_arg_";
const NOMINAL: &str = "_nexa_type_";
const INSTANCE: &str = "_nexa_instance_";

/// Public type contract exposed by a compiled library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeExport {
    /// Exported type name.
    pub name: String,
    /// Exact version of this public type contract.
    pub version: SymbolVersion,
    /// Selected for new source-level imports. Not part of the pinned ABI.
    pub default: bool,
    /// Exported type descriptor or generic template metadata.
    pub ty: Type,
    /// A closed-world interface exposes its method contracts, including an empty interface.
    pub interface: bool,
    /// Named method signatures included in the contract.
    pub methods: Vec<(String, Signature)>,
}
/// Type contract required from a linked dependency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeImport {
    /// Logical path of the library supplying the type.
    pub path: String,
    /// Expected exported type contract.
    pub contract: TypeExport,
}

/// Derives the internal nominal type name from library `path` and type `name` (both
/// `&str`). Returns a deterministic `String` scoped to that library.
#[doc(hidden)]
pub fn nominal(path: &str, name: &str) -> String {
    format!("{NOMINAL}{}", Id::symbol(&format!("type:{path}"), name))
}

/// Derives a version-specific nominal identity. Version 1.0 retains the original identity.
#[doc(hidden)]
pub fn versioned_nominal(path: &str, name: &str, version: SymbolVersion) -> String {
    format!("{NOMINAL}{}", nominal_id(path, name, version))
}

/// Returns the symbolic ID used in the version-specific nominal identity.
#[doc(hidden)]
pub fn nominal_id(path: &str, name: &str, version: SymbolVersion) -> Id {
    if version == SymbolVersion::INITIAL {
        Id::symbol(&format!("type:{path}"), name)
    } else {
        Id::symbol(&format!("type:{path}@{version}"), name)
    }
}

impl TypeExport {
    /// A default-selection change does not change an already pinned contract.
    pub fn matches_contract(&self, other: &Self) -> bool {
        self.name == other.name
            && self.version == other.version
            && self.ty == other.ty
            && self.interface == other.interface
            && self.methods == other.methods
    }
}

/// Checks whether `n` (`&str`) uses a reserved nominal or instantiated-type prefix.
/// Returns `bool`.
#[doc(hidden)]
pub fn internal(n: &str) -> bool {
    n.starts_with(NOMINAL) || n.starts_with(INSTANCE)
}

/// Encodes a generic type application using `name` (`String`) and ordered `args`
/// (`Vec<Type>`). Returns a `Type` containing numbered argument markers; it does not
/// instantiate the template.
#[doc(hidden)]
pub fn application(name: String, args: Vec<Type>) -> Type {
    Type::Struct(
        name,
        args.into_iter()
            .enumerate()
            .map(|(i, t)| (format!("{ARG}{i}"), t))
            .collect::<Vec<_>>()
            .into(),
    )
}

/// Extracts encoded generic arguments from `t` (`&Type`). Returns `Option<Vec<Type>>`;
/// nonstructs and structs lacking the argument marker yield `None`.
#[doc(hidden)]
pub fn arguments(t: &Type) -> Option<Vec<Type>> {
    let Type::Struct(_, f) = t else { return None };
    if f.is_empty() || !f[0].0.starts_with(ARG) {
        return None;
    }
    Some(f.iter().map(|(_, t)| t.clone()).collect())
}

/// Encodes a generic template with `name` (`String`), ordered parameter/constraint
/// pairs `params` (`Vec<(String, String)>`), and `fields` (`Vec<(String, Type)>`).
/// Returns the metadata `Type` without validating it.
#[doc(hidden)]
pub fn template(name: String, params: Vec<(String, String)>, fields: Vec<(String, Type)>) -> Type {
    Type::Struct(
        name,
        params
            .into_iter()
            .map(|(n, c)| (format!("{PARAM}{n}"), Type::Struct(c, vec![].into())))
            .chain(fields)
            .collect::<Vec<_>>()
            .into(),
    )
}

/// Decodes the leading generic parameter metadata from `t` (`&Type`). Returns
/// `Option<Vec<(String, String)>>`; absent or malformed parameter markers yield `None`.
pub(crate) fn parameters(t: &Type) -> Option<Vec<(String, String)>> {
    let Type::Struct(_, fields) = t else {
        return None;
    };
    let params = fields
        .iter()
        .take_while(|(n, _)| n.starts_with(PARAM))
        .map(|(n, t)| {
            let Type::Struct(c, f) = t else { return None };
            if !f.is_empty() {
                return None;
            }
            Some((n[PARAM.len()..].to_owned(), c.clone()))
        })
        .collect::<Option<Vec<_>>>()?;
    if params.is_empty() {
        None
    } else {
        Some(params)
    }
}

/// Checks whether `t` (`&Type`) begins with a generic parameter marker. Returns `bool`;
/// this is a structural test, not full template validation.
#[doc(hidden)]
pub fn is_template(t: &Type) -> bool {
    matches!(t, Type::Struct(_, f) if f.first().is_some_and(|(n, _)| n.starts_with(PARAM)))
}

// Template fields contain placeholders only for explicitly declared parameters.
// Concrete subtrees are resolved before serialization. No AST or arbitrary source
// code from an external library is executed by the compiler.
/// Normalizes the template `t` (`&Type`) using the known `types` (`&BTreeMap<String,
/// Type>`) and mutable resolver `resolve` (`impl FnMut(&Type, &BTreeMap<String, Type>)
/// -> Result<Type>`). Returns `Result<Type>`; malformed metadata, resolver errors, and
/// validation failures propagate. The resolver may have caller-defined side effects.
#[doc(hidden)]
pub fn normalize(
    t: &Type,
    types: &BTreeMap<String, Type>,
    resolve: &mut impl FnMut(&Type, &BTreeMap<String, Type>) -> Result<Type>,
) -> Result<Type> {
    let params = parameters(t).ok_or("invalid generic parameters")?;
    let Type::Struct(name, fields) = t else {
        return Err("expected generic struct".into());
    };

    /// Rebuilds the descriptor in post-order without recursive normalization.
    fn walk(
        t: &Type,
        params: &[(String, String)],
        types: &BTreeMap<String, Type>,
        resolve: &mut impl FnMut(&Type, &BTreeMap<String, Type>) -> Result<Type>,
    ) -> Result<Type> {
        enum Step<'a> {
            Visit(&'a Type),
            Array(u16),
            Slice,
            Optional,
            Map,
            Tuple(usize),
        }
        let mut pending = vec![Step::Visit(t)];
        let mut output = Vec::<Type>::new();
        while let Some(step) = pending.pop() {
            match step {
                Step::Visit(ty) => match ty {
                    Type::Struct(n, f) if f.is_empty() && params.iter().any(|(p, _)| p == n) => {
                        output.push(ty.clone());
                    }
                    Type::Array(n, e) => {
                        pending.push(Step::Array(*n));
                        pending.push(Step::Visit(e));
                    }
                    Type::Slice(e) => {
                        pending.push(Step::Slice);
                        pending.push(Step::Visit(e));
                    }
                    Type::Optional(e) => {
                        pending.push(Step::Optional);
                        pending.push(Step::Visit(e));
                    }
                    Type::Map(k, v) => {
                        pending.push(Step::Map);
                        pending.push(Step::Visit(v));
                        pending.push(Step::Visit(k));
                    }
                    Type::Tuple(ts) => {
                        pending.push(Step::Tuple(ts.len()));
                        pending.extend(ts.iter().rev().map(Step::Visit));
                    }
                    _ => output.push(resolve(ty, types)?),
                },
                Step::Array(count) => {
                    let ty = output.pop().ok_or("type stack")?;
                    output.push(Type::Array(count, Arc::new(ty)));
                }
                Step::Slice => {
                    let ty = output.pop().ok_or("type stack")?;
                    output.push(Type::Slice(Arc::new(ty)));
                }
                Step::Optional => {
                    let ty = output.pop().ok_or("type stack")?;
                    output.push(Type::Optional(Arc::new(ty)));
                }
                Step::Map => {
                    let value = output.pop().ok_or("type stack")?;
                    let key = output.pop().ok_or("type stack")?;
                    output.push(Type::Map(Arc::new(key), Arc::new(value)));
                }
                Step::Tuple(len) => {
                    let start = output.len().checked_sub(len).ok_or("type stack")?;
                    let fields = output.split_off(start);
                    output.push(Type::Tuple(fields.into()));
                }
            }
        }
        output.pop().ok_or_else(|| "type stack".into())
    }
    let fields = fields
        .iter()
        .skip(params.len())
        .map(|(n, t)| Ok((n.clone(), walk(t, &params, types, resolve)?)))
        .collect::<Result<Vec<_>>>()?;
    let result = template(name.clone(), params, fields);
    validate_template(&result)?;
    Ok(result)
}

/// Instantiates generic template `t` (`&Type`) using concrete `args` (`Vec<Type>`).
/// Returns `Result<Type>`; rejects malformed templates, incorrect arity, invalid types,
/// unsatisfied constraints, and invalid instantiated types.
#[doc(hidden)]
pub fn instantiate(t: &Type, args: Vec<Type>) -> Result<Type> {
    let params = parameters(t).ok_or("expected generic struct type")?;
    let Type::Struct(name, fields) = t else {
        return Err("expected generic struct".into());
    };
    if params.len() != args.len() {
        return Err("generic type argument count".into());
    }
    // Validate concrete arguments before substituting them into the template.
    let mut bindings = BTreeMap::new();
    for ((p, c), arg) in params.iter().zip(&args) {
        arg.validate()?;
        match c.as_str() {
            "any" => {}
            "numeric" if data_ops::numeric(arg) => {}
            "comparable" if arg.key() => {}
            _ => return Err(format!("generic type argument does not satisfy {c}")),
        }
        bindings.insert(p.clone(), arg.clone());
    }

    /// Replaces template parameters in post-order without recursion.
    fn subst(t: &Type, b: &BTreeMap<String, Type>) -> Type {
        enum Step<'a> {
            Visit(&'a Type),
            Array(u16),
            Slice,
            Optional,
            Map,
            Tuple(usize),
        }
        let mut pending = vec![Step::Visit(t)];
        let mut output = Vec::<Type>::new();
        while let Some(step) = pending.pop() {
            match step {
                Step::Visit(ty) => match ty {
                    Type::Struct(n, f) if f.is_empty() && b.contains_key(n) => {
                        output.push(b[n].clone())
                    }
                    Type::Array(n, e) => {
                        pending.push(Step::Array(*n));
                        pending.push(Step::Visit(e));
                    }
                    Type::Slice(e) => {
                        pending.push(Step::Slice);
                        pending.push(Step::Visit(e));
                    }
                    Type::Optional(e) => {
                        pending.push(Step::Optional);
                        pending.push(Step::Visit(e));
                    }
                    Type::Map(k, v) => {
                        pending.push(Step::Map);
                        pending.push(Step::Visit(v));
                        pending.push(Step::Visit(k));
                    }
                    Type::Tuple(ts) => {
                        pending.push(Step::Tuple(ts.len()));
                        pending.extend(ts.iter().rev().map(Step::Visit));
                    }
                    _ => output.push(ty.clone()),
                },
                Step::Array(count) => {
                    let ty = output.pop().expect("type stack");
                    output.push(Type::Array(count, Arc::new(ty)));
                }
                Step::Slice => {
                    let ty = output.pop().expect("type stack");
                    output.push(Type::Slice(Arc::new(ty)));
                }
                Step::Optional => {
                    let ty = output.pop().expect("type stack");
                    output.push(Type::Optional(Arc::new(ty)));
                }
                Step::Map => {
                    let value = output.pop().expect("type stack");
                    let key = output.pop().expect("type stack");
                    output.push(Type::Map(Arc::new(key), Arc::new(value)));
                }
                Step::Tuple(len) => {
                    let begin = output.len() - len;
                    let fields = output.split_off(begin);
                    output.push(Type::Tuple(fields.into()));
                }
            }
        }
        output.pop().expect("type stack")
    }
    let fields = fields
        .iter()
        .skip(params.len())
        .map(|(n, t)| (n.clone(), subst(t, &bindings)))
        .collect::<Vec<_>>();
    // Canonical encoded concrete argument types; alias spelling is not identity.
    let id = Id::symbol(name, &binary::type_key(&args));
    let result = Type::Struct(format!("{INSTANCE}{id}"), fields.into());
    result.validate()?;
    Ok(result)
}

/// Validates generic template wire types, parameters, constraints and fields.
/// Both traversals use heap-backed worklists; only actual format constraints apply.
pub(crate) fn validate_template(t: &Type) -> Result<()> {
    let mut pending = vec![t];
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Struct(n, fields) => {
                if !valid_name(n) || fields.len() > MAX_LOCALS {
                    return Err("invalid generic wire type".into());
                }
                for (name, _) in fields.iter() {
                    if !valid_name(name) {
                        return Err("invalid generic wire field".into());
                    }
                }
                pending.extend(fields.iter().rev().map(|(_, ty)| ty));
            }
            Type::Array(_, e) | Type::Slice(e) | Type::Optional(e) => pending.push(e),
            Type::Map(k, v) => {
                pending.push(v);
                pending.push(k);
            }
            Type::Tuple(ts) => {
                if ts.len() > MAX_LOCALS {
                    return Err("generic wire tuple limit".into());
                }
                pending.extend(ts.iter().rev());
            }
            _ => {}
        }
    }
    let params = parameters(t).ok_or("invalid generic template")?;
    let Type::Struct(name, fields) = t else {
        return Err("expected generic struct".into());
    };
    if !valid_name(name) || fields.len() > MAX_LOCALS {
        return Err("generic type declaration limit".into());
    }
    let mut names = BTreeSet::new();
    for (n, c) in &params {
        if !valid_name(&format!("{PARAM}{n}"))
            || !valid_name(n)
            || n.starts_with("_nexa_")
            || !names.insert(n.clone())
            || !matches!(c.as_str(), "any" | "numeric" | "comparable")
        {
            return Err("invalid generic type parameter or constraint".into());
        }
    }

    let mut field_names = BTreeSet::new();
    for (n, t) in fields.iter().skip(params.len()) {
        if !valid_name(n) || n.starts_with("_nexa_") || !field_names.insert(n) {
            return Err("invalid generic struct field".into());
        }
        pending.push(t);
        while let Some(ty) = pending.pop() {
            match ty {
                Type::Struct(n, f) if f.is_empty() && params.iter().any(|(p, _)| p == n) => {}
                Type::Array(n, e) => {
                    if *n as usize > data::MAX_COLLECTION {
                        return Err("generic array limit".into());
                    }
                    pending.push(e);
                }
                Type::Slice(e) | Type::Optional(e) => pending.push(e),
                Type::Map(k, v) => {
                    if !k.key()
                        && !matches!(k.as_ref(), Type::Struct(n, f) if f.is_empty() && params.iter().any(|(p, c)| p == n && c == "comparable"))
                    {
                        return Err("generic map key requires comparable constraint".into());
                    }
                    pending.push(v);
                    pending.push(k);
                }
                Type::Tuple(ts) => {
                    if ts.len() < 2 || ts.len() > MAX_LOCALS {
                        return Err("generic tuple limit".into());
                    }
                    pending.extend(ts.iter().rev());
                }
                _ => {
                    if is_template(ty) || arguments(ty).is_some() {
                        return Err("unresolved generic field type".into());
                    }
                    ty.validate()?;
                }
            }
        }
    }
    Ok(())
}

/// Validates exported type contract `c` (`&TypeExport`) for library `path` (`&str`).
/// Returns `Result<()>`; rejects invalid identity, template or interface metadata,
/// invalid method signatures, and duplicate methods.
fn verify_contract(path: &str, c: &TypeExport) -> Result<()> {
    if c.ty.contains_reference()
        || c.methods.iter().any(|(_, sig)| {
            sig.args
                .iter()
                .chain(sig.result.iter())
                .any(Type::contains_reference)
        })
    {
        return Err("execution reference type contracts are not yet verifiable".into());
    }
    if let Type::Enum(n, _, _) = &c.ty {
        if !valid_name(&c.name)
            || c.name.starts_with("_nexa_")
            || n != &versioned_nominal(path, &c.name, c.version)
            || c.interface
            || !c.methods.is_empty()
        {
            return Err("invalid exported enum contract".into());
        }
        return c.ty.validate();
    }
    let Type::Struct(n, fields) = &c.ty else {
        return Err("exported type must be a named type".into());
    };
    if !valid_name(&c.name)
        || c.name.starts_with("_nexa_")
        || n != &versioned_nominal(path, &c.name, c.version)
    {
        return Err("invalid exported type identity".into());
    }
    if is_template(&c.ty) {
        if c.interface || !c.methods.is_empty() {
            return Err("generic interface declaration unsupported".into());
        }
        return validate_template(&c.ty);
    }
    c.ty.validate()?;
    let tagged = fields
        .first()
        .is_some_and(|(n, t)| n == "_nexa_iface_tag" && t == &Type::Int);
    if tagged != c.interface
        || (!c.interface && !c.methods.is_empty())
        || c.methods.len() > MAX_LOCALS
    {
        return Err("invalid exported interface contract".into());
    }
    if c.interface
        && (fields.len() > FORMAT_COUNT
            || fields.iter().skip(1).enumerate().any(|(i, (n, t))| {
                n != &format!("_nexa_iface_{i}") || !matches!(t, Type::Optional(_))
            }))
    {
        return Err("invalid interface variant table".into());
    }
    let mut methods = BTreeSet::new();
    for (n, sig) in &c.methods {
        if !valid_name(n) || !methods.insert(n) || sig.args.len() >= MAX_LOCALS {
            return Err("invalid interface method".into());
        }
        for t in sig.args.iter().chain(sig.result.iter()) {
            t.validate()?;
        }
    }
    Ok(())
}

/// Derives the internal dispatcher name from nominal type `ty` and method `name` (both
/// `&str`). Returns a deterministic `String`.
pub(crate) fn method_name(ty: &str, name: &str) -> String {
    format!("_nexa_method_{}", Id::symbol(ty, name))
}

/// Validates the public type contracts of module `m` (`&Module`). Returns `Result<()>`;
/// rejects invalid library identity, oversized or duplicate contracts, missing
/// interface dispatchers, undeclared dependencies, and invalid imported contracts.
pub(crate) fn verify(m: &Module) -> Result<()> {
    if m.type_exports.len() > FORMAT_COUNT || m.type_imports.len() > FORMAT_COUNT {
        return Err("type contract limit".into());
    }
    if let Some(path) = &m.identity {
        if !m.library || !valid_import_path(path) || stdlib::reserved_path(path) {
            return Err("invalid library identity".into());
        }
    }
    let mut names = BTreeSet::new();
    let mut defaults = BTreeSet::new();
    for c in &m.type_exports {
        let path = m
            .identity
            .as_deref()
            .ok_or("public types require library identity")?;
        verify_contract(path, c)?;
        if !names.insert((&c.name, c.version)) || (c.default && !defaults.insert(&c.name)) {
            return Err("duplicate type export".into());
        }
        if c.interface {
            let Type::Struct(n, _) = &c.ty else {
                unreachable!()
            };
            for (name, sig) in &c.methods {
                let expected = Signature {
                    args: std::iter::once(c.ty.clone())
                        .chain(sig.args.iter().cloned())
                        .collect(),
                    result: sig.result.clone(),
                };
                if !m
                    .default_function_export(&method_name(n, name))
                    .is_some_and(|f| !f.asynchronous && f.signature == expected)
                {
                    return Err("missing exported interface dispatcher".into());
                }
            }
        }
    }
    let mut names = BTreeSet::new();
    for i in &m.type_imports {
        if !m.dependencies.contains(&i.path)
            || !names.insert((&i.path, &i.contract.name, i.contract.version))
        {
            return Err("invalid or duplicate imported type".into());
        }
        verify_contract(&i.path, &i.contract)?;
    }
    Ok(())
}
