//! Textual NXBC frontend. It emits ordinary modules and uses the independent verifier.
use super::*;
use nexa::execution::{
    ContextDescriptor, ContextMember, ContextSlot, VStackDescriptor, Visibility,
};

fn text(p: &mut Parser) -> Result<String> {
    match p.next() {
        Tok::Str(s) => Ok(s),
        _ => Err("expected quoted string".into()),
    }
}
fn number(p: &mut Parser) -> Result<u128> {
    let Tok::Num(n) = p.next() else {
        return Err("expected unsigned operand".into());
    };
    if n == 0 {
        if let Tok::Word(w) = p.peek() {
            if let Some(hex) = w.strip_prefix('x') {
                let value =
                    u128::from_str_radix(hex, 16).map_err(|_| "invalid hexadecimal operand")?;
                p.next();
                return Ok(value);
            }
        }
    }
    u128::try_from(n).map_err(|_| "negative operand".into())
}
fn operand(p: &mut Parser) -> Result<u64> {
    u64::try_from(number(p)?).map_err(|_| "operand must not be negative".into())
}
fn resolve(t: &Type, declared: &BTreeMap<String, Type>) -> Result<Type> {
    resolve_type_impl(t, declared, &mut vec![], true)
}
fn ty(p: &mut Parser, declared: &BTreeMap<String, Type>) -> Result<Type> {
    resolve(&p.ty_impl(true)?, declared)
}
fn types(p: &mut Parser, declared: &BTreeMap<String, Type>) -> Result<Vec<Type>> {
    p.expect("(")?;
    let mut out = vec![];
    if !p.sym(")") {
        loop {
            out.push(ty(p, declared)?);
            if p.sym(")") {
                break;
            }
            p.expect(",")?;
        }
    }
    Ok(out)
}
fn visibility(p: &mut Parser) -> Result<Visibility> {
    if p.word("public") {
        Ok(Visibility::Public)
    } else if p.word("private") {
        Ok(Visibility::Private)
    } else {
        Err("expected public or private visibility".into())
    }
}
fn version(p: &mut Parser) -> Result<SymbolVersion> {
    if !p.sym("@") {
        return Ok(SymbolVersion::INITIAL);
    }
    let Tok::Str(v) = p.next() else {
        return Err("expected descriptor version".into());
    };
    let (major, minor) = v.split_once('.').ok_or("invalid descriptor version")?;
    Ok(SymbolVersion {
        major: major.parse().map_err(|_| "invalid major version")?,
        minor: minor.parse().map_err(|_| "invalid minor version")?,
    })
}
fn versioned_name(name: &str, version: SymbolVersion) -> String {
    format!("{name}@{}.{}", version.major, version.minor)
}
pub(super) fn descriptor_name(p: &mut Parser) -> Result<String> {
    let mut name = p.name()?;
    if p.sym(".") {
        name.push('.');
        name.push_str(&p.name()?);
    }
    if p.peek() == &Tok::Sym("@") {
        Ok(versioned_name(&name, version(p)?))
    } else {
        Ok(name)
    }
}
fn literal(p: &mut Parser, declared: &BTreeMap<String, Type>) -> Result<Value> {
    if p.word("enum") {
        let t = ty(p, declared)?;
        let Type::Enum(_, _, members) = &t else {
            return Err("expected enum type".into());
        };
        let member = p.name()?;
        let number = members
            .iter()
            .find(|(n, _)| n == &member)
            .ok_or("unknown enum member")?
            .1;
        return Value::enum_value(t, number);
    }
    if let Some(w) = match p.peek() {
        Tok::Word(name) => FloatWidth::named(name),
        _ => None,
    } {
        p.next();
        let negative = p.sym("-");
        let text = match p.next() {
            Tok::Float(text) => text,
            Tok::Num(n) => n.to_string(),
            Tok::MinInt if negative => i64::MIN.unsigned_abs().to_string(),
            _ => return Err("expected float literal".into()),
        };
        return nexa::float::parse(
            &Type::Float(w),
            &if negative { format!("-{text}") } else { text },
        );
    }
    if p.word("byte") {
        return Ok(Value::Byte(
            u8::try_from(number(p)?).map_err(|_| "byte overflow")?,
        ));
    }
    if p.word("true") {
        return Ok(Value::Bool(true));
    }
    if p.word("false") {
        return Ok(Value::Bool(false));
    }
    if p.word("nil") {
        return Ok(Value::Error(None));
    }
    let negative = p.sym("-");
    match p.next() {
        Tok::Num(n) => Ok(Value::Int(if negative { -n } else { n })),
        Tok::MinInt if negative => Ok(Value::Int(i64::MIN)),
        Tok::MinInt => Err("integer out of range".into()),
        Tok::Float(n) => {
            let n: f64 = n.parse().map_err(|_| "invalid float64")?;
            Value::float(if negative { -n } else { n })
        }
        Tok::Str(s) if !negative => Value::text(&s),
        _ => Err("invalid constant operand".into()),
    }
}
fn hex_bytes(p: &mut Parser) -> Result<Vec<u8>> {
    let s = text(p)?;
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid feature operands".into());
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|_| "invalid feature byte".into()))
        .collect()
}

// Names correspond to the existing wire tags, including the reserved holes.
const OPCODE_NAMES: &[&str] = &[
    "Const",
    "LoadLocal",
    "StoreLocal",
    "LoadState",
    "StoreState",
    "Add",
    "Sub",
    "Mul",
    "Div",
    "Rem",
    "Neg",
    "Eq",
    "Lt",
    "Le",
    "Not",
    "And",
    "Or",
    "Call",
    "CallImport",
    "Jump",
    "JumpFalse",
    "Pop",
    "Return",
    "CallHost",
    "ToText",
    "Concat",
    "Make",
    "Field",
    "SetField",
    "Index",
    "Len",
    "Append",
    "SetIndex",
    "RemoveKey",
    "IsSome",
    "UnwrapOr",
    "Unwrap",
    "Slice",
    "AwaitCall",
    "AwaitHost",
    "AwaitImport",
    "DeferCall",
    "DeferImport",
    "ErrorNew",
    "ErrorMessage",
    "",
    "Convert",
    "RangeKey",
    "RangeValue",
    "LoopEnter",
    "LoopBack",
    "Emit",
    "",
    "ScheduleTimer",
    "CancelTimer",
    "CancelTask",
    "ContextCreate",
    "ContextLoad",
    "ContextStore",
    "RefEqual",
    "FunctionRef",
    "FunctionRefImport",
    "ContextFunctionRef",
    "CallIndirect",
    "AwaitIndirect",
    "CallContext",
    "AwaitContext",
    "VStackCreate",
    "VStackSetBudget",
    "VStackStart",
    "VStackStatus",
    "VStackCancel",
    "VStackYield",
    "VStackSuspend",
    "VStackResume",
    "VStackJoin",
    "VStackFunctionRef",
    "SubscribeHost",
    "UnsubscribeHost",
    "CallNSI",
    "AwaitNSI",
    "SubscribeNSI",
    "UnsubscribeNSI",
    "Feature",
    "RestrictOpcode",
    "Info",
    "HasChunk",
    "ReadChunk",
    "JitMark",
    "JitEnd",
    "TakeLocal",
    "TakeIndex",
];
fn feature_id(p: &mut Parser) -> Result<u16> {
    u16::try_from(number(p)?).map_err(|_| "feature ID out of range".into())
}
fn restriction(p: &mut Parser) -> Result<Op> {
    let name = p.name()?;
    let target = if name == "Feature" && p.sym("(") {
        let id = feature_id(p)?;
        p.expect(")")?;
        RestrictionTarget::Feature(id)
    } else {
        let tag = if name == "JumpFalseBlock" {
            20
        } else {
            OPCODE_NAMES
                .iter()
                .position(|n| *n == name.as_str())
                .ok_or("unknown opcode name")? as u8
        };
        RestrictionTarget::Opcode(tag)
    };
    p.expect(",")?;
    let mode = if p.word("TRAP") {
        RestrictionMode::Trap
    } else if p.word("SKIP") {
        RestrictionMode::Skip
    } else {
        return Err("expected TRAP or SKIP".into());
    };
    Ok(Op::RestrictOpcode(target, mode))
}

fn local_id(p: &mut Parser) -> Result<Id> {
    Ok(Id::symbol("function", &p.name()?))
}

struct Assembly<'a> {
    declarations: Ast,
    registry: &'a contracts::Registry,
    libraries: BTreeMap<String, Module>,
    module: Module,
    descriptor_names: BTreeSet<String>,
}
impl Assembly<'_> {
    fn declare_type(&mut self, name: String, ty: Type) -> Result<()> {
        if self.descriptor_names.contains(&name)
            || self.declarations.types.insert(name, ty).is_some()
        {
            return Err("duplicate assembly type or descriptor".into());
        }
        Ok(())
    }
    fn declare_descriptor_type(&mut self, name: String, reference: ReferenceType) -> Result<()> {
        let version = match &reference {
            ReferenceType::Context(id) | ReferenceType::VStack(id) => id.version,
            _ => return Err("expected execution descriptor".into()),
        };
        let ty = Type::Reference(reference);
        self.declare_type(versioned_name(&name, version), ty.clone())?;
        if self.descriptor_names.insert(name.clone()) {
            if self.declarations.types.insert(name, ty).is_some() {
                return Err("duplicate assembly type or descriptor".into());
            }
        } else {
            // An unqualified version is allowed only when it is unique.
            self.declarations.types.remove(&name);
        }
        Ok(())
    }
    fn enumeration(&mut self, p: &mut Parser, exported: bool) -> Result<()> {
        let (name, mut ty) = p.enum_decl()?;
        if let Some(path) = self.module.identity.as_deref() {
            if let Type::Enum(n, _, _) = &mut ty {
                *n = type_exports::nominal(path, &name);
            }
        } else if exported {
            return Err("public types require a library".into());
        }
        self.declare_type(name.clone(), ty)?;
        if exported {
            self.declarations.public_types.insert(name);
        }
        Ok(())
    }
    fn record(&mut self, p: &mut Parser, typed: bool, exported: bool) -> Result<()> {
        let name = p.name()?;
        let mut generic = vec![];
        if p.sym("[") {
            loop {
                let parameter = p.name()?;
                let constraint = p.name()?;
                if generic.iter().any(|(n, _)| n == &parameter) {
                    return Err("duplicate generic type parameter".into());
                }
                generic.push((parameter, constraint));
                if p.sym("]") {
                    break;
                }
                p.expect(",")?;
            }
        }
        if typed && !p.word("struct") {
            return Err("expected struct declaration".into());
        }
        if exported && !self.module.library {
            return Err("public types require a library".into());
        }
        p.expect("{")?;
        let mut fields = vec![];
        while !p.sym("}") {
            fields.push((p.name()?, p.ty_impl(true)?));
            p.expect(";")?;
        }
        let nominal = if exported {
            type_exports::nominal(
                self.module
                    .identity
                    .as_deref()
                    .ok_or("public types require a library")?,
                &name,
            )
        } else {
            name.clone()
        };
        let ty = if generic.is_empty() {
            Type::Struct(nominal, fields.into())
        } else {
            type_exports::template(nominal, generic, fields)
        };
        self.declare_type(name.clone(), ty)?;
        if exported {
            self.declarations.public_types.insert(name);
        }
        Ok(())
    }
    fn import_types(&mut self) -> Result<()> {
        for (alias, path) in self.declarations.imports.clone() {
            embedded::complete(&mut self.libraries, std::iter::once(&path))?;
            let lib = self
                .libraries
                .get(&path)
                .ok_or("unknown assembly type library")?;
            let version = lib.library_version.ok_or("missing library version")?;
            let types = lib
                .type_exports
                .iter()
                .filter(|c| c.default)
                .cloned()
                .collect::<Vec<_>>();
            let descriptors = nexa::execution::descriptor_exports(lib)?;
            self.module
                .dependency_versions
                .insert(path.clone(), version);
            if !self.module.dependencies.contains(&path) {
                self.module.dependencies.push(path.clone());
            }
            for contract in types {
                self.declare_type(format!("{alias}.{}", contract.name), contract.ty.clone())?;
                self.module.type_imports.push(type_exports::TypeImport {
                    path: path.clone(),
                    contract,
                });
            }
            for contract in descriptors {
                let identity = contract.identity.clone();
                let name = format!("{alias}.{}", identity.name);
                let reference = if contract.entry.is_some() {
                    ReferenceType::VStack(identity)
                } else {
                    ReferenceType::Context(identity)
                };
                self.declare_descriptor_type(name, reference)?;
                self.module.execution.imports.push(contract);
            }
        }
        Ok(())
    }
    fn descriptor(&mut self, p: &mut Parser, stack: bool) -> Result<()> {
        let name = p.name()?;
        let version = version(p)?;
        let identity = DescriptorRef {
            module: None,
            name: name.clone(),
            version,
        };
        let kind = if stack { "vstack" } else { "context" };
        let id = Id::symbol(kind, &versioned_name(&name, version));
        self.declare_descriptor_type(
            name.clone(),
            if stack {
                ReferenceType::VStack(identity)
            } else {
                ReferenceType::Context(identity)
            },
        )?;
        p.expect("{")?;
        let mut slots = vec![];
        let mut members = vec![];
        let mut entry = None;
        while !p.sym("}") {
            if !stack && p.word("slot") {
                let name = p.name()?;
                let ty = p.ty_impl(true)?;
                let read = visibility(p)?;
                let write = visibility(p)?;
                slots.push(ContextSlot {
                    name,
                    ty,
                    read,
                    write,
                });
            } else if stack && p.word("entry") {
                let target = local_id(p)?;
                if entry.replace(target).is_some() {
                    return Err("duplicate virtual stack entry".into());
                }
                members.push(ContextMember {
                    target,
                    visibility: Visibility::Public,
                });
            } else if p.word("member") {
                let visibility = visibility(p)?;
                members.push(ContextMember {
                    target: local_id(p)?,
                    visibility,
                });
            } else {
                return Err("invalid execution descriptor declaration".into());
            }
            p.expect(";")?;
        }
        if stack {
            self.module.execution.vstacks.push(VStackDescriptor {
                id,
                name,
                version,
                entry: entry.ok_or("missing virtual stack entry")?,
                members,
            });
        } else {
            self.module.execution.contexts.push(ContextDescriptor {
                id,
                name,
                version,
                slots,
                members,
            });
        }
        Ok(())
    }
    fn instruction(&mut self, p: &mut Parser, name: &str) -> Result<Op> {
        use Op::*;
        Ok(match name {
            "Const" => Const(literal(p, &self.declarations.types)?),
            "LoadLocal" => LoadLocal(operand(p)?),
            "StoreLocal" => StoreLocal(operand(p)?),
            "LoadState" => LoadState(operand(p)?),
            "StoreState" => StoreState(operand(p)?),
            "Add" => Add(ty(p, &self.declarations.types)?),
            "Sub" => Sub(ty(p, &self.declarations.types)?),
            "Mul" => Mul(ty(p, &self.declarations.types)?),
            "Div" => Div(ty(p, &self.declarations.types)?),
            "Rem" => Rem(ty(p, &self.declarations.types)?),
            "Neg" => Neg(ty(p, &self.declarations.types)?),
            "Eq" => Eq(ty(p, &self.declarations.types)?),
            "Lt" => Lt(ty(p, &self.declarations.types)?),
            "Le" => Le(ty(p, &self.declarations.types)?),
            "Not" => Not,
            "And" => And,
            "Or" => Or,
            "Call" => Call(local_id(p)?),
            "AwaitCall" => AwaitCall(local_id(p)?),
            "DeferCall" => DeferCall(local_id(p)?),
            "FunctionRef" => FunctionRef(local_id(p)?),
            "Jump" => Jump(operand(p)?),
            "JumpFalse" => JumpFalse(operand(p)?),
            "JumpFalseBlock" => {
                let otherwise = operand(p)?;
                p.expect(",")?;
                JumpFalseBlock(otherwise, operand(p)?)
            }
            "LoopEnter" => LoopEnter,
            "LoopBack" => LoopBack(operand(p)?),
            "Pop" => Pop,
            "Return" => Return,
            "ToText" => ToText,
            "Concat" => Concat,
            "Convert" => Convert(ty(p, &self.declarations.types)?),
            "Make" => {
                let t = ty(p, &self.declarations.types)?;
                p.expect(",")?;
                Make(t, operand(p)?)
            }
            "Field" => Field(operand(p)?),
            "SetField" => SetField(operand(p)?),
            "Index" => Index,
            "Len" => Len,
            "Append" => Append,
            "SetIndex" => SetIndex,
            "RemoveKey" => RemoveKey,
            "IsSome" => IsSome,
            "UnwrapOr" => UnwrapOr,
            "Unwrap" => Unwrap,
            "Slice" => Slice,
            "RangeKey" => RangeKey,
            "RangeValue" => RangeValue,
            "ErrorNew" => ErrorNew,
            "ErrorMessage" => ErrorMessage,
            "HasChunk" => HasChunk,
            "ReadChunk" => ReadChunk,
            "JitMark" => JitMark,
            "JitEnd" => JitEnd,
            "TakeLocal" => TakeLocal(operand(p)?),
            "TakeIndex" => TakeIndex,
            "RefEqual" => RefEqual,
            "CallIndirect" => CallIndirect,
            "AwaitIndirect" => AwaitIndirect,
            "ContextCreate" => {
                let name = descriptor_name(p)?;
                let Some(Type::Reference(ReferenceType::Context(id))) =
                    self.declarations.types.get(&name)
                else {
                    return Err("unknown or ambiguous data context".into());
                };
                if id.module.is_some() {
                    return Err("cannot create external data context".into());
                }
                ContextCreate(
                    self.module
                        .execution
                        .contexts
                        .iter()
                        .find(|d| d.name == id.name && d.version == id.version)
                        .ok_or("unknown data context")?
                        .id,
                )
            }
            "ContextLoad" => ContextLoad(operand(p)?),
            "ContextStore" => ContextStore(operand(p)?),
            "ContextFunctionRef" => ContextFunctionRef(local_id(p)?),
            "CallContext" => CallContext(local_id(p)?),
            "AwaitContext" => AwaitContext(local_id(p)?),
            "VStackCreate" => {
                let name = descriptor_name(p)?;
                let Some(Type::Reference(ReferenceType::VStack(id))) =
                    self.declarations.types.get(&name)
                else {
                    return Err("unknown or ambiguous virtual stack".into());
                };
                if id.module.is_some() {
                    return Err("cannot create external virtual stack".into());
                }
                VStackCreate(
                    self.module
                        .execution
                        .vstacks
                        .iter()
                        .find(|d| d.name == id.name && d.version == id.version)
                        .ok_or("unknown virtual stack")?
                        .id,
                )
            }
            "VStackSetBudget" => VStackSetBudget,
            "VStackStart" => VStackStart,
            "VStackStatus" => VStackStatus,
            "VStackCancel" => VStackCancel,
            "VStackYield" => VStackYield,
            "VStackSuspend" => VStackSuspend,
            "VStackResume" => VStackResume,
            "VStackJoin" => VStackJoin,
            "VStackFunctionRef" => VStackFunctionRef(local_id(p)?),
            "CallHost" | "AwaitHost" => {
                let path = text(p)?;
                p.expect(",")?;
                let symbol = p.name()?;
                let host = self
                    .registry
                    .named_function(&path, &symbol)
                    .ok_or("unknown host function")?
                    .clone();
                let id = host.id;
                if self.module.library
                    && !self.registry.library_host_allowed(
                        self.module.identity.as_deref().ok_or("missing identity")?,
                        id,
                    )
                {
                    return Err("library host function not granted".into());
                }
                if !self.module.hosts.contains(&host) {
                    self.module.hosts.push(host);
                }
                if name == "CallHost" {
                    CallHost(id)
                } else {
                    AwaitHost(id)
                }
            }
            "CallImport" | "AwaitImport" | "DeferImport" | "FunctionRefImport" => {
                let path = text(p)?;
                p.expect(",")?;
                let mut symbol = p.name()?;
                if p.sym(".") {
                    let method = p.name()?;
                    symbol = self.interface_method(&path, &symbol, &method)?;
                }
                let import = self.import(&path, &symbol, name == "AwaitImport")?;
                match name {
                    "CallImport" => CallImport(import),
                    "AwaitImport" => AwaitImport(import),
                    "DeferImport" => DeferImport(import),
                    _ => FunctionRefImport(import),
                }
            }
            "CallNSI" | "AwaitNSI" => {
                let contract = self
                    .declarations
                    .nsi_functions
                    .get(&p.name()?)
                    .ok_or("unknown NSI alias")?
                    .clone();
                if name == "CallNSI" {
                    CallNSI(contract)
                } else {
                    AwaitNSI(contract)
                }
            }
            "SubscribeNSI" => {
                let event = self
                    .declarations
                    .nsi_events
                    .get(&p.name()?)
                    .ok_or("unknown NSI event alias")?
                    .clone();
                p.expect(",")?;
                SubscribeNSI(event, local_id(p)?)
            }
            "SubscribeHost" => {
                let path = text(p)?;
                p.expect(",")?;
                let symbol = p.name()?;
                p.expect(",")?;
                let event = self
                    .registry
                    .named_host_event(&path, &symbol)
                    .ok_or("unknown host event")?
                    .clone();
                SubscribeHost(event, local_id(p)?)
            }
            "UnsubscribeHost" => UnsubscribeHost,
            "UnsubscribeNSI" => UnsubscribeNSI,
            "Feature" => {
                let id = feature_id(p)?;
                p.expect(",")?;
                Feature(id, hex_bytes(p)?)
            }
            "RestrictOpcode" => restriction(p)?,
            "Info" => Info(nexa::info::InfoQuery::from_assembly(&p.name()?)?),
            _ => return Err(format!("unsupported assembly instruction {name}")),
        })
    }
    // Resolve only methods declared in an explicitly imported closed interface contract.
    // The existing import machinery and verifier enforce the dispatcher signature.
    fn interface_method(&self, path: &str, name: &str, method: &str) -> Result<String> {
        let contract = &self
            .module
            .type_imports
            .iter()
            .find(|i| {
                i.path == path
                    && i.contract.name == name
                    && i.contract.interface
                    && i.contract.default
            })
            .ok_or("unknown imported interface")?
            .contract;
        let signature = &contract
            .methods
            .iter()
            .find(|(n, _)| n == method)
            .ok_or("unknown imported interface method")?
            .1;
        let Type::Struct(nominal, _) = &contract.ty else {
            return Err("invalid imported interface type".into());
        };
        let symbol = method_name(nominal, method);
        let function = self
            .libraries
            .get(path)
            .and_then(|lib| lib.default_function_export(&symbol))
            .ok_or("missing imported interface dispatcher")?;
        let expected = Signature {
            args: std::iter::once(contract.ty.clone())
                .chain(signature.args.iter().cloned())
                .collect(),
            result: signature.result.clone(),
        };
        if function.asynchronous || function.signature != expected {
            return Err("imported interface dispatcher signature mismatch".into());
        }
        Ok(symbol)
    }
    fn import(&mut self, path: &str, name: &str, awaited: bool) -> Result<Id> {
        // Use the same embedded-library discovery rules as the NX source compiler.
        let root = path.to_owned();
        embedded::complete(&mut self.libraries, std::iter::once(&root))?;
        let import = if let Some(lib) = self.libraries.get(path) {
            let f = lib
                .default_function_export(name)
                .ok_or("unknown library export")?;
            self.module.dependency_versions.insert(
                path.into(),
                lib.library_version.ok_or("missing library version")?,
            );
            if !self.module.dependencies.iter().any(|p| p == path) {
                self.module.dependencies.push(path.into());
            }
            Import {
                id: Id::symbol(&format!("import:{path}"), name),
                target: Id::symbol("function", name),
                asynchronous: f.asynchronous,
                alias: path.into(),
                symbol: name.into(),
                symbol_version: Some(f.version),
                signature: binary::qualify_signature(&f.signature, Some(path))?,
            }
        } else {
            let (_, _, target, signature) = stdlib::catalog()
                .find(|(p, n, _, _)| *p == path && *n == name)
                .ok_or("unknown import")?;
            let network = nexa::network_contract::NetOp::from_id(target);
            if network.is_some_and(|op| !op.build_enabled()) {
                return Err("network operation disabled by build profile".into());
            }
            if nexa::process_contract::ProcOp::from_id(target).is_some_and(|op| !op.build_enabled())
            {
                return Err("processes disabled by build profile".into());
            }
            let asynchronous = awaited && stdlib::external(target);
            Import {
                id: Id::symbol(
                    &format!("stdlib-import:{path}:{name}"),
                    if asynchronous { "async" } else { "" },
                ),
                target,
                asynchronous,
                alias: path.into(),
                symbol: name.into(),
                symbol_version: None,
                signature,
            }
        };
        let id = import.id;
        if !self.module.imports.contains(&import) {
            self.module.imports.push(import);
        }
        Ok(id)
    }
    /// Reads the declarations at the start of one source.
    fn prologue(&mut self, p: &mut Parser) -> Result<()> {
        loop {
            if p.peek() == &Tok::Sym("[") {
                // `[version ...]` above the next exported declaration, as in NX++.
                p.export_attributes(&mut self.declarations)?;
            } else if p.word("registry") {
                p.nsi_registry(&mut self.declarations, true)?;
            } else if p.word("import") {
                p.import_entry(&mut self.declarations)?;
                p.expect(";")?;
            } else if p.word("enum") {
                self.enumeration(p, false)?;
            } else if p.peek() == &Tok::Word("export".into())
                && matches!(p.t.get(p.p + 1), Some(Tok::Word(w)) if w == "enum")
            {
                p.next();
                p.next();
                self.enumeration(p, true)?;
            } else if p.word("struct") {
                self.record(p, false, false)?;
            } else if p.word("type") {
                self.record(p, true, false)?;
            } else if p.peek() == &Tok::Word("export".into())
                && matches!(p.t.get(p.p + 1), Some(Tok::Word(w)) if w == "struct" || w == "type")
            {
                p.next();
                let typed = p.word("type");
                if !typed {
                    p.word("struct");
                }
                self.record(p, typed, true)?;
            } else if p.word("context") {
                self.descriptor(p, false)?;
            } else if p.word("vstack") {
                self.descriptor(p, true)?;
            } else {
                break;
            }
        }
        Ok(())
    }
    /// Reads the states and functions of one source.
    fn definitions(
        &mut self,
        p: &mut Parser,
        resolved_types: &BTreeMap<String, Type>,
    ) -> Result<()> {
        while p.peek() != &Tok::End {
            if p.peek() == &Tok::Sym("[") {
                p.export_attributes(&mut self.declarations)?;
            } else if p.word("state") {
                let name = p.name()?;
                let initial = if p.sym("=") {
                    literal(p, &self.declarations.types)?
                } else {
                    let expected = ty(p, &self.declarations.types)?;
                    p.expect("=")?;
                    let expr = p.expr(0)?;
                    let mut value =
                        if let Some(value) = super::direct_float_literal(&expr, &expected) {
                            value?
                        } else {
                            super::literal(
                                &expr,
                                resolved_types,
                                &BTreeMap::new(),
                                &p.disabled_features,
                            )?
                        };
                    if value.ty() == Type::Int
                        && matches!(expected, Type::Byte | Type::Float64 | Type::Float(_))
                    {
                        value = data_ops::convert(value, &expected)?;
                    }
                    if value.ty() != expected {
                        return Err("assembly state type mismatch".into());
                    }
                    value
                };
                p.expect(";")?;
                self.module.states.push(State {
                    name,
                    initial,
                    storage: Storage::State,
                });
            } else {
                self.function(p)?;
            }
        }
        Ok(())
    }
    fn function(&mut self, p: &mut Parser) -> Result<()> {
        let exported = p.word("export");
        let asynchronous = p.word("async");
        if !p.word("fn") {
            return Err("expected assembly function".into());
        }
        let name = p.name()?;
        let args = types(p, &self.declarations.types)?;
        p.expect("-")?;
        p.expect(">")?;
        let result = if p.word("void") {
            None
        } else {
            Some(ty(p, &self.declarations.types)?)
        };
        let mut locals = args.clone();
        if p.word("locals") {
            locals.extend(types(p, &self.declarations.types)?);
        }
        p.expect("{")?;
        let mut code = vec![];
        while !p.sym("}") {
            let instruction = p.name()?;
            let op = self
                .instruction(p, &instruction)
                .map_err(|e| format!("{name} instruction {}: {e}", code.len()))?;
            code.push(op);
            p.expect(";")?;
        }
        self.module.functions.push(Function {
            id: Id::symbol("function", &name),
            exported: exported || (!self.module.library && name == "Main"),
            name,
            signature: Signature { args, result },
            owner: None,
            asynchronous,
            locals,
            code,
        });
        Ok(())
    }
}

/// Assemble logic-profile applications or libraries. NSI declarations are symbolic and do not grant rights.
pub fn compile(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    version: Option<LibraryVersion>,
) -> Result<Module> {
    compile_for_target(
        sources, library, identity, libraries, registry, version, false,
    )
}

pub fn compile_for_target(
    sources: &[&str],
    library: bool,
    identity: Option<&str>,
    libraries: &[(String, Vec<u8>)],
    registry: &contracts::Registry,
    version: Option<LibraryVersion>,
    wasm_target: bool,
) -> Result<Module> {
    if sources.is_empty()
        || (library && identity.is_none())
        || (!library && (identity.is_some() || version.is_some()))
        || identity.is_some_and(|p| {
            !valid_import_path(p) || stdlib::reserved_path(p) || embedded::contains(p)
        })
    {
        return Err("invalid assembly compilation options".into());
    }
    let registry = embedded::effective_registry(registry)?;
    let mut libs = BTreeMap::new();
    for (path, bytes) in libraries {
        let lib = binary::decode(bytes)?;
        if !valid_import_path(path)
            || stdlib::reserved_path(path)
            || embedded::contains(path)
            || !lib.library
            || lib.identity.as_deref() != Some(path.as_str())
            || libs.insert(path.clone(), lib).is_some()
        {
            return Err("invalid or duplicate assembly library".into());
        }
    }
    let mut a = Assembly {
        declarations: Ast::default(),
        registry: &registry,
        libraries: libs,
        descriptor_names: BTreeSet::new(),
        module: Module {
            jit: false,
            language: Language::PlusPlus,
            library,
            identity: identity.map(str::to_owned),
            library_version: library.then_some(version.unwrap_or(LibraryVersion::INITIAL)),
            dependency_versions: BTreeMap::new(),
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            dependencies: vec![],
            execution: Default::default(),
            hosts: vec![],
            imports: vec![],
            states: vec![],
            functions: vec![],
            ui: None,
        },
    };
    // Collect declarations before resolving signatures or assembling any function.
    a.declare_type(
        "HostSubscription".into(),
        Type::Reference(ReferenceType::HostSubscription),
    )?;
    a.declare_type(
        "NsiSubscription".into(),
        Type::Reference(ReferenceType::NsiSubscription),
    )?;
    a.declare_type(
        "tcp.Connection".into(),
        Type::Reference(ReferenceType::TcpConnection),
    )?;
    a.declare_type(
        "udp.Socket".into(),
        Type::Reference(ReferenceType::UdpSocket),
    )?;
    a.declare_type(
        "webrtc.PeerConnection".into(),
        Type::Reference(ReferenceType::WebRtcPeerConnection),
    )?;
    a.declare_type(
        "webrtc.DataChannel".into(),
        Type::Reference(ReferenceType::WebRtcDataChannel),
    )?;
    a.declare_type(
        "process.Process".into(),
        Type::Reference(ReferenceType::Process),
    )?;
    a.declare_type(
        "ssh.Connection".into(),
        Type::Reference(ReferenceType::SshConnection),
    )?;
    a.declare_type(
        "ssh.Channel".into(),
        Type::Reference(ReferenceType::SshChannel),
    )?;
    a.declare_type(
        "websocket.Connection".into(),
        Type::Reference(ReferenceType::WebSocketConnection),
    )?;
    a.declare_type(
        "tls.Connection".into(),
        Type::Reference(ReferenceType::TlsConnection),
    )?;
    let mut parsers = vec![];
    for (i, source) in sources.iter().enumerate() {
        let number = if sources.len() > 1 { i as u32 + 1 } else { 0 };
        let (tokens, lines) = lex_lines(source, true).map_err(|error| in_source(number, error))?;
        let mut p = Parser {
            t: tokens,
            p: 0,
            instance_handlers: vec![],
            instance_handler_prefix: 0,
            disabled_features: vec![],
            source: number,
            lines,
        };
        a.prologue(&mut p)
            .map_err(|error| p.last_read().locate(error))?;
        parsers.push(p);
    }
    a.import_types()?;
    for d in &mut a.module.execution.contexts {
        if a.declarations.types.contains_key(&d.name) {
            d.id = Id::symbol("context", &d.name);
        }
    }
    for d in &mut a.module.execution.vstacks {
        if a.declarations.types.contains_key(&d.name) {
            d.id = Id::symbol("vstack", &d.name);
        }
    }
    let mut resolved_types = BTreeMap::new();
    for (name, declared) in &a.declarations.types {
        let ty = if type_exports::is_template(declared) {
            type_exports::normalize(declared, &a.declarations.types, &mut |t, types| {
                resolve_type_impl(t, types, &mut vec![name.clone()], true)
            })?
        } else {
            // Reject invalid or recursive records even if no function uses them.
            resolve(
                &Type::Struct(name.clone(), vec![].into()),
                &a.declarations.types,
            )?
        };
        resolved_types.insert(name.clone(), ty);
    }
    for name in &a.declarations.public_types {
        let ty = resolved_types[name].clone();
        a.module.type_exports.push(type_exports::TypeExport {
            name: name.clone(),
            version: SymbolVersion::INITIAL,
            default: true,
            ty,
            interface: false,
            methods: vec![],
        });
    }
    for descriptor in &mut a.module.execution.contexts {
        for slot in &mut descriptor.slots {
            slot.ty = resolve(&slot.ty, &a.declarations.types)?;
        }
    }
    let mut contracts = contracts::Registry::default();
    for f in a.declarations.nsi_functions.values_mut() {
        for t in f
            .signature
            .args
            .iter_mut()
            .chain(f.signature.result.iter_mut())
        {
            *t = resolve(t, &a.declarations.types)?;
        }
        contracts.register_nsi_function(f.clone())?;
    }
    for e in a.declarations.nsi_events.values_mut() {
        for t in &mut e.args {
            *t = resolve(t, &a.declarations.types)?;
        }
        contracts.register_nsi_event(e.clone())?;
    }
    for mut p in parsers {
        a.definitions(&mut p, &resolved_types)
            .map_err(|error| p.last_read().locate(error))?;
    }
    for name in a
        .module
        .functions
        .iter()
        .map(|f| &f.name)
        .chain(a.module.states.iter().map(|s| &s.name))
    {
        if a.declarations.nsi_functions.contains_key(name)
            || a.declarations.nsi_events.contains_key(name)
        {
            return Err("conflicting assembly NSI alias".into());
        }
    }
    let contracts = super::export_contracts(&a.declarations, library)?;
    if !contracts.types.is_empty()
        || !contracts.components.is_empty()
        || !contracts.interface_variants.is_empty()
    {
        return Err("in NexaAssembly, [version] belongs above exported functions".into());
    }
    if library {
        a.module.function_exports = a
            .module
            .functions
            .iter()
            .filter(|f| f.exported)
            .map(FunctionExport::initial)
            .collect();
        crate::export_config::apply(&mut a.module, &contracts.functions)?;
    }
    a.module.execution.disabled_features = super::compiler_profile(&[])?;
    a.module.execution.source_features = Some(features::SOURCE_ASSEMBLY);
    // JIT is used as soon as a function is marked; the flag lets the VM translate them.
    a.module.jit = a
        .module
        .functions
        .iter()
        .any(|f| f.code.iter().any(|op| matches!(op, Op::JitMark)));
    verifier::verify(&a.module)?;
    if wasm_target || cfg!(target_arch = "wasm32") {
        nexa::foreign::verify_wasm_graph(&a.module, &a.libraries)?;
    } else {
        nexa::foreign_build_features!().verify_graph(&a.module, &a.libraries)?;
    }
    Ok(a.module)
}

/// Parse one inline instruction with the existing assembly operand decoder.
/// Its output is verified as part of the surrounding compiled NX function.
pub(super) fn inline_instruction(g: &mut Generator<'_, '_>, source: &str) -> Result<Op> {
    let mut p = Parser {
        t: lex_mode(source, true)?,
        p: 0,
        instance_handlers: vec![],
        instance_handler_prefix: 0,
        disabled_features: vec![],
        source: 0,
        lines: vec![],
    };
    let name = p.name()?;
    if name == "Const"
        && matches!(p.peek(), Tok::Word(w) if matches!(w.as_str(), "int" | "string" | "bool" | "float64"))
    {
        let ty = match p.next() {
            Tok::Word(w) => w,
            _ => unreachable!(),
        };
        let value = literal(&mut p, g.env.types)?;
        let expected = match ty.as_str() {
            "int" => Type::Int,
            "string" => Type::String,
            "bool" => Type::Bool,
            _ => Type::Float64,
        };
        if value.ty() != expected {
            return Err("inline Const operand type mismatch".into());
        }
        if p.peek() != &Tok::End {
            return Err("trailing inline instruction operands".into());
        }
        return Ok(Op::Const(value));
    }
    // Host and library calls must use a module explicitly imported by NX.
    let library_operand = matches!(
        name.as_str(),
        "CallImport" | "AwaitImport" | "DeferImport" | "FunctionRefImport"
    );
    if library_operand || matches!(name.as_str(), "CallHost" | "AwaitHost" | "SubscribeHost") {
        let Tok::Str(path) = p.peek() else {
            return Err("inline import requires a quoted path".into());
        };
        if !g.env.allowed.values().any(|allowed| allowed == path) {
            return Err("undeclared inline assembly import".into());
        }
    }
    // High-level function IDs can be component-local; use the existing symbol table.
    if matches!(
        name.as_str(),
        "Call" | "AwaitCall" | "DeferCall" | "FunctionRef"
    ) {
        let symbol = p.name()?;
        let (id, _) = g
            .env
            .functions
            .get(&symbol)
            .ok_or("unknown inline function")?;
        if p.peek() != &Tok::End {
            return Err("trailing inline instruction operands".into());
        }
        return Ok(match name.as_str() {
            "Call" => Op::Call(*id),
            "AwaitCall" => Op::AwaitCall(*id),
            "DeferCall" => Op::DeferCall(*id),
            _ => Op::FunctionRef(*id),
        });
    }
    let mut declarations = Ast {
        types: g.env.types.clone(),
        nsi_functions: g.env.nsi_functions.clone(),
        nsi_events: g.env.nsi_events.clone(),
        ..Default::default()
    };
    declarations
        .nsi_functions
        .extend(g.local_nsi_functions.clone());
    declarations.nsi_events.extend(g.local_nsi_events.clone());
    let mut a = Assembly {
        declarations,
        registry: g.env.registry,
        libraries: if library_operand {
            g.env.libraries.clone()
        } else {
            BTreeMap::new()
        },
        descriptor_names: BTreeSet::new(),
        module: Module {
            jit: false,
            language: Language::PlusPlus,
            library: false,
            identity: None,
            library_version: None,
            dependency_versions: BTreeMap::new(),
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            dependencies: vec![],
            execution: Default::default(),
            hosts: vec![],
            imports: vec![],
            states: vec![],
            functions: vec![],
            ui: None,
        },
    };
    let op = a.instruction(&mut p, &name)?;
    if p.peek() != &Tok::End {
        return Err("trailing inline instruction operands".into());
    }
    for host in a.module.hosts {
        if !g.env.hosts.contains(&host) {
            g.env.hosts.push(host);
        }
    }
    for import in a.module.imports {
        if !g.env.imports.contains(&import) {
            g.env.imports.push(import);
        }
    }
    Ok(op)
}
