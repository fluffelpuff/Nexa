//! Independent typed control-flow verification. Only bounded structured loop backedges.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};

/// Consumes one operand type from `s` (`&mut Vec<Type>`) and checks it
/// against `t` (`Type`). Returns `Ok(())` for an exact match.
///
/// # Errors
///
/// Rejects an empty stack or mismatched type; a mismatched operand is removed.
fn pop(s: &mut Vec<Type>, t: Type) -> Result<()> {
    if s.pop() == Some(t) {
        Ok(())
    } else {
        Err("operand type/stack mismatch".into())
    }
}

/// Validates `s` (`&Signature`) for parameter count and well-formed types.
/// Returns `Ok(())` when all argument and optional result types are valid.
///
/// # Errors
///
/// Rejects excessive parameter counts or invalid types.
fn signature(s: &Signature) -> Result<()> {
    for t in s.args.iter().chain(s.result.iter()) {
        t.validate()?;
    }
    Ok(())
}

/// Applies `sig` (`&Signature`) to the abstract stack `s` (`&mut Vec<Type>`).
/// Consumes arguments in reverse order and pushes the optional result type.
/// Returns `Ok(())` when the signature matches.
///
/// # Errors
///
/// Rejects missing or mismatched arguments; the stack may be partially consumed.
fn call(s: &mut Vec<Type>, sig: &Signature) -> Result<()> {
    for t in sig.args.iter().rev() {
        pop(s, t.clone())?;
    }
    if let Some(t) = &sig.result {
        s.push(t.clone());
    }
    Ok(())
}

/// Independently validates `m` (`&Module`) before execution or encoding.
/// Checks resource limits, identifiers, imports, host contracts, state,
/// function bytecode, profile-specific entry rules, type exports, and UI.
/// Returns `Ok(())` for a verified module without modifying it.
///
/// # Errors
///
/// Returns an error for any invalid module structure, duplicate identifiers,
/// resource-limit violation, or failed instruction/type/UI verification.
pub fn verify(m: &Module) -> Result<()> {
    // Compilation and wire validation have no host execution policy attached.
    verify_with_contained(m, &BTreeSet::new())
}

/// Verifies a module whose binary contains the libraries `contained` names. Those are
/// no dynamic libraries for the compiler profile.
pub(crate) fn verify_with_contained(m: &Module, contained: &BTreeSet<&str>) -> Result<()> {
    if crate::features::compiler_profile(&m.execution.disabled_features)?
        != m.execution.disabled_features
    {
        return Err("unordered or duplicate compiler profile features".into());
    }

    if m.execution
        .source_features
        .is_some_and(|mask| mask & !features::SOURCE_FEATURE_MASK != 0)
    {
        return Err("invalid source feature mask".into());
    }
    if !m.execution.embedded_resources.is_empty() {
        if m.execution
            .source_features
            .is_none_or(|mask| mask & features::SOURCE_RESOURCES == 0)
            || m.execution.embedded_resources.iter().any(|resource| {
                !valid_name(&resource.name)
                    || (resource.text && std::str::from_utf8(&resource.data).is_err())
            })
        {
            return Err("invalid embedded resources".into());
        }
        features::require_compiler_feature(&m.execution.disabled_features, "resources")?;
    }
    if !m.execution.filesystem_resources.is_empty() {
        if m.execution
            .source_features
            .is_none_or(|mask| mask & features::SOURCE_RESOURCES == 0)
            || m.execution
                .filesystem_resources
                .iter()
                .any(|(name, _)| !valid_name(name))
        {
            return Err("invalid filesystem resources".into());
        }
        features::require_compiler_feature(&m.execution.disabled_features, "resources")?;
        features::require_compiler_feature(&m.execution.disabled_features, "fs")?;
    }
    crate::foreign::verify(m)?;
    verify_loop_regions(m)?;
    verify_profile_capabilities(m, contained)?;
    verify_profile_types(m)?;
    if m.language == Language::PlusPlus
        && (m.ui.is_some()
            || m.functions.iter().any(|f| {
                f.owner.is_some()
                    || f.code
                        .iter()
                        .any(|op| matches!(op, Op::Emit(id) if m.execution.event(*id).is_none()))
            }))
    {
        return Err("NX++ profile forbids UI, component functions and component events".into());
    }
    let mut names = BTreeSet::new();
    let mut imports = BTreeSet::new();
    let mut total = 0usize;
    let mut ids = BTreeSet::new();
    let mut host_registry = contracts::Registry::default();
    for h in &m.hosts {
        if !ids.insert(h.id) {
            return Err("duplicate function ID".into());
        }
        host_registry.register_function(h.clone())?;
        // Embedded foreign blocks number their functions by namespace.
        let foreign = h.alias.starts_with("nexa_foreign/") && h.id == Id::symbol(&h.alias, &h.name);
        let builtin = h.alias == "text" && crate::text_host::is_text(h.id);
        if !foreign && !builtin && h.id != contracts::function_id(&h.alias, &h.name) {
            return Err(format!(
                "host function {}::{} carries a hand-assigned ID; recompile the module",
                h.alias, h.name
            ));
        }
    }
    if m.library && m.identity.is_none() {
        return Err("invalid library identity: missing module identity".into());
    }
    let mut deps = BTreeSet::new();
    for p in &m.dependencies {
        if !valid_import_path(p) || stdlib::reserved_path(p) || !deps.insert(p.as_str()) {
            return Err("invalid or duplicate dependency".into());
        }
    }
    for i in &m.imports {
        if stdlib::reserved_id(i.id) || !ids.insert(i.id) || !valid_name(&i.symbol) {
            return Err("invalid/duplicate import".into());
        }
        signature(&i.signature)?;
        for (index, t) in i
            .signature
            .args
            .iter()
            .chain(i.signature.result.iter())
            .enumerate()
        {
            if let Type::Reference(ReferenceType::StructInstance(owner)) = t {
                let imported = crate::execution::struct_event_type_import(m, owner.as_ref());
                if index != 0
                    || i.signature.args.is_empty()
                    || !i.symbol.starts_with("_nexa_method_")
                    || imported.is_none_or(|contract| contract.path != i.alias)
                    || !m
                        .execution
                        .struct_events
                        .iter()
                        .any(|group| &group.owner == owner.as_ref())
                {
                    return Err("invalid imported struct instance method receiver".into());
                }
            } else {
                m.execution.verify_type(t)?;
            }
            if stdlib::reserved_path(&i.alias)
                && t.contains_reference()
                && !crate::network_contract::NetOp::from_id(i.target).is_some_and(|op| {
                    op.is_connection()
                        && op.signature() == i.signature
                        && op.path() == i.alias
                        && op.name() == i.symbol
                })
                && !crate::process_contract::ProcOp::from_id(i.target).is_some_and(|op| {
                    op.signature() == i.signature
                        && i.alias == crate::process_contract::PATH
                        && op.name() == i.symbol
                })
            {
                return Err("native execution reference imports are forbidden".into());
            }
        }
        let specialization = if stdlib::reserved_path(&i.alias) {
            if i.symbol_version.is_some() {
                return Err("standard import cannot have a dynamic symbol version".into());
            }
            stdlib::resolve_import(i)?
                .map(|ty| binary::type_key(&[ty]))
                .unwrap_or_default()
        } else {
            if stdlib::reserved_id(i.target)
                || !deps.contains(i.alias.as_str())
                || i.symbol_version.is_none()
                || i.target != Id::symbol("function", &i.symbol)
            {
                return Err("invalid/duplicate import".into());
            }
            String::new()
        };
        if !imports.insert((
            &i.alias,
            &i.symbol,
            i.symbol_version,
            specialization,
            i.asynchronous && stdlib::external(i.target),
        )) {
            return Err("invalid/duplicate import".into());
        }
    }
    for s in &m.states {
        if m.library && s.storage != Storage::State {
            return Err("library cannot declare app store or persistence".into());
        }
        s.initial.validate_literal()?;
        let ty = s.initial.ty();
        if ty.contains_reference() && s.storage != Storage::State {
            return Err("execution references cannot be stored or persisted".into());
        }
        m.execution.verify_type(&ty)?;
        if !valid_name(&s.name) || !names.insert(&s.name) {
            return Err("invalid/duplicate state".into());
        }
    }
    crate::execution::verify(m)?;
    for f in &m.functions {
        if stdlib::reserved_id(f.id)
            || !ids.insert(f.id)
            || !valid_name(&f.name)
            || !names.insert(&f.name)
        {
            return Err("invalid/duplicate function".into());
        }
        signature(&f.signature)?;
        for (index, t) in f
            .signature
            .args
            .iter()
            .chain(f.signature.result.iter())
            .enumerate()
        {
            if t.contains_reference() && (f.owner.is_some() || (f.exported && !m.library)) {
                return Err(
                    "application entry or component execution references are forbidden".into(),
                );
            }
            if let Type::Reference(ReferenceType::StructInstance(owner)) = t {
                if index != 0
                    || f.signature.args.is_empty()
                    || f.owner.is_some()
                    || !f.name.starts_with("_nexa_method_")
                    || m.execution.contains_member(f.id)
                    || crate::execution::struct_event_type_import(m, owner.as_ref()).is_some()
                    || !m
                        .execution
                        .struct_events
                        .iter()
                        .any(|group| &group.owner == owner.as_ref())
                    || (f.exported
                        && (!m.library
                            || !crate::execution::struct_event_public_type(m, owner.as_ref())))
                {
                    return Err("struct instance reference is only allowed as a declared struct method receiver".into());
                }
            } else {
                m.execution.verify_type(t)?;
            }
        }
        total = total.checked_add(f.code.len()).ok_or("code overflow")?;
        verify_function(m, f, |_, _| {}).map_err(|e| format!("{}: {e}", f.name))?;
    }
    // A function marked for the JIT must be one the JIT can translate.
    for (index, f) in m.functions.iter().enumerate() {
        if crate::jit_analysis::marked(m, index) {
            crate::jit_analysis::check(m, index)
                .map_err(|e| format!("{}: #jit code cannot be translated: {e}", f.name))?;
        }
    }
    if !m.library {
        match m.language {
            Language::Sharp => {
                if m.ui
                    .as_ref()
                    .is_none_or(|v| v.nodes.is_empty() && !v.virtual_root)
                {
                    return Err("NX# application requires a root view".into());
                }
                if m.functions.iter().any(|f| f.name == "Main") {
                    return Err("NX# entry is the root view, not a Main function".into());
                }
            }
            Language::PlusPlus => {
                if !m.functions.iter().any(|f| {
                    f.name == "Main"
                        && f.exported
                        && f.owner.is_none()
                        && f.signature.args.is_empty()
                        && f.signature.result.is_none()
                }) {
                    return Err("missing exported parameterless Main without result".into());
                }
            }
        }
    }
    if m.library != m.library_version.is_some() {
        return Err("library version does not match module kind".into());
    }
    if m.dependency_versions.len() != deps.len()
        || m.dependency_versions
            .keys()
            .any(|path| !deps.contains(path.as_str()))
    {
        return Err("dependency versions do not match declared dependencies".into());
    }
    verify_function_exports(m)?;
    crate::type_exports::verify(m)?;
    crate::ui::verify(m)?;
    verify_host_components(m)?;
    Ok(())
}

/// Checks that every host component a template creates is declared by the module
/// itself, under IDs that follow from its names, and is used as declared.
fn verify_host_components(m: &Module) -> Result<()> {
    let Some(view) = &m.ui else { return Ok(()) };
    let mut declared = contracts::Registry::default();
    for c in &view.host {
        if !c.ids_are_derived() {
            return Err(format!(
                "host component {} carries a hand-assigned ID; recompile the module",
                c.name
            ));
        }
        declared.register_component(c.clone())?;
    }
    crate::ui::verify_registry(m, &declared)
}

fn verify_loop_regions(m: &Module) -> Result<()> {
    let regions = &m.execution.loop_regions;
    if regions.is_empty() {
        return Ok(());
    }
    if regions
        .windows(2)
        .any(|pair| (pair[0].function, pair[0].entry) >= (pair[1].function, pair[1].entry))
    {
        return Err("unordered or duplicate loop feature regions".into());
    }
    let functions: BTreeMap<_, _> = m.functions.iter().map(|f| (f.id, f)).collect();
    let mut offset = 0;
    while offset < regions.len() {
        let id = regions[offset].function;
        let f = functions.get(&id).ok_or("unknown loop feature function")?;
        let mut backedges = BTreeMap::new();
        let mut exits = BTreeMap::new();
        for (pc, op) in f.code.iter().enumerate() {
            match op {
                Op::LoopBack(i) => {
                    backedges.insert(crate::limits::position(*i), pc + 1);
                }
                Op::JumpFalse(i) | Op::JumpFalseBlock(i, _) if pc < crate::limits::position(*i) => {
                    exits.insert(crate::limits::position(*i), pc);
                }
                _ => {}
            }
        }
        let mut active = Vec::new();
        while offset < regions.len() && regions[offset].function == id {
            let region = &regions[offset];
            let (entry, end) = (
                crate::limits::position(region.entry),
                crate::limits::position(region.end),
            );
            while active.last().is_some_and(|parent| *parent <= entry) {
                active.pop();
            }
            if entry >= end
                || end > f.code.len()
                || !matches!(f.code.get(entry), Some(Op::LoopEnter))
                || active.last().is_some_and(|parent| *parent < end)
            {
                return Err("invalid loop feature region".into());
            }
            if backedges.get(&entry).is_some_and(|actual| *actual != end) {
                return Err("loop feature region does not cover its backedge".into());
            }
            if exits.get(&end).is_none_or(|pc| *pc <= entry) {
                return Err("loop feature region does not cover its exit".into());
            }
            active.push(end);
            offset += 1;
        }
    }
    Ok(())
}

// Source-only constructs are checked by the compiler. Also enforce the
// feature identities still present in a decoded binary, including assembly.
fn verify_profile_capabilities(m: &Module, contained: &BTreeSet<&str>) -> Result<()> {
    let disabled = &m.execution.disabled_features;
    if disabled.is_empty() {
        return Ok(());
    }
    let require = |name| features::require_compiler_feature(disabled, name);
    if let Some(name) = features::restricted_source_feature(disabled, m.execution.source_features) {
        require(name)?;
    }
    if m.library
        || m.dependencies
            .iter()
            .any(|path| !contained.contains(path.as_str()))
    {
        require("dynlibs")?;
    }
    if m.language == Language::Sharp {
        require("nxsharp")?;
    }
    if m.ui.is_some() {
        require("components")?;
        require("ndi")?;
    }
    if let Some(view) = &m.ui {
        if view
            .nodes
            .iter()
            .chain(
                view.components
                    .iter()
                    .flat_map(|component| component.nodes.iter()),
            )
            .any(|node| matches!(&node.kind, crate::ui::NodeKind::For { .. }))
        {
            require("loop.range")?;
        }
    }
    if !m.execution.events.is_empty()
        || m.ui
            .as_ref()
            .is_some_and(|v| v.components.iter().any(|c| !c.events.is_empty()))
    {
        require("events")?;
    }
    if !m.execution.struct_events.is_empty() {
        require("events.struct")?;
    }
    for function in &m.functions {
        if function.asynchronous {
            require("async")?;
        }
        if function.name.starts_with("_nexa_generic_") {
            require("generics")?;
        }
        if function.name.starts_with("_nexa_method_") {
            require("methods")?;
        }
        if disabled.iter().any(|name| features::loop_feature(name)) {
            for (_, _, kind) in features::loop_regions(m, function) {
                if let Some(name) = features::restricted_loop(disabled, kind) {
                    require(name)?;
                }
            }
        }
        for op in &function.code {
            features::require_profile_operation(disabled, op)?;
            if let Op::Call(id) | Op::AwaitCall(id) | Op::DeferCall(id) | Op::FunctionRef(id) = op {
                if disabled.iter().any(|name| name == "methods")
                    && m.functions
                        .iter()
                        .any(|target| target.id == *id && target.name.starts_with("_nexa_method_"))
                {
                    require("methods")?;
                }
            }
        }
    }
    for host in &m.hosts {
        if features::network_module(&host.alias) {
            require("network")?;
        }
        if let Some(name) = features::module_feature(&host.alias) {
            require(name)?;
        }
    }
    for import in &m.imports {
        if import.symbol_version.is_none() {
            if let Some(name) = features::module_feature(&import.alias) {
                require(name)?;
            }
        }
        if let Some(op) = crate::network_contract::NetOp::from_id(import.target) {
            require("network")?;
            require(op.policy())?;
        }
        if import.asynchronous {
            require("async")?;
        }
        if import.symbol.starts_with("_nexa_method_") {
            require("methods")?;
        }
        if import.symbol.starts_with("_nexa_generic_") {
            require("generics")?;
        }
    }
    Ok(())
}

// A profile is checked against the actual descriptors as well as the
// verifier's operand stack, including types inferred from instruction results.
fn verify_profile_types(m: &Module) -> Result<()> {
    let disabled = &m.execution.disabled_features;
    if !features::profile_checks_types(disabled) {
        return Ok(());
    }
    let check = |ty: &Type| features::require_resolved_profile_type(disabled, ty);
    let check_signature = |sig: &Signature| -> Result<()> {
        for ty in sig.args.iter().chain(sig.result.iter()) {
            check(ty)?;
        }
        Ok(())
    };
    for function in &m.functions {
        check_signature(&function.signature)?;
        for ty in &function.locals {
            check(ty)?;
        }
    }
    for host in &m.hosts {
        check_signature(&host.signature)?;
    }
    for import in &m.imports {
        check_signature(&import.signature)?;
    }
    for export in &m.function_exports {
        check_signature(&export.signature)?;
    }
    for contract in m
        .type_exports
        .iter()
        .chain(m.type_imports.iter().map(|i| &i.contract))
    {
        check(&contract.ty)?;
        for (_, sig) in &contract.methods {
            check_signature(sig)?;
        }
    }
    for state in &m.states {
        check(&state.initial.ty())?;
    }
    for context in &m.execution.contexts {
        for slot in &context.slots {
            check(&slot.ty)?;
        }
    }
    for contract in &m.execution.imports {
        for slot in &contract.slots {
            check(&slot.ty)?;
        }
        for member in &contract.members {
            check_signature(&member.signature)?;
        }
    }
    for event in &m.execution.events {
        for ty in &event.args {
            check(ty)?;
        }
    }
    for group in &m.execution.struct_events {
        check(&group.owner)?;
        if let Some(specialization) = &group.specialization {
            for ty in &specialization.args {
                check(ty)?;
            }
        }
        for event in &group.events {
            for ty in &event.args {
                check(ty)?;
            }
        }
    }
    if let Some(view) = &m.ui {
        for component in &view.components {
            for event in &component.events {
                for ty in &event.args {
                    check(ty)?;
                }
            }
        }
    }
    Ok(())
}

/// Verify the public table against the actual, independently checked functions.
fn verify_function_exports(m: &Module) -> Result<()> {
    if !m.library && !m.function_exports.is_empty() {
        return Err("invalid function export table".into());
    }
    let functions: std::collections::BTreeMap<_, _> =
        m.functions.iter().map(|f| (f.id, f)).collect();
    let mut versions = BTreeSet::new();
    let mut defaults = BTreeSet::new();
    let mut targets = BTreeSet::new();
    for e in &m.function_exports {
        if !valid_name(&e.name)
            || !versions.insert((&e.name, e.version))
            || (e.default && !defaults.insert(&e.name))
        {
            return Err("invalid or duplicate function export version/default".into());
        }
        let f = functions
            .get(&e.target)
            .ok_or("missing function export target")?;
        if !f.exported
            || f.owner.is_some()
            || f.signature != e.signature
            || f.asynchronous != e.asynchronous
        {
            return Err("function export target contract mismatch".into());
        }
        targets.insert(e.target);
    }
    if m.library
        && m.functions
            .iter()
            .any(|f| f.exported && f.owner.is_none() && !targets.contains(&f.id))
    {
        return Err("public function missing from export table".into());
    }
    Ok(())
}

/// System callbacks are local to the subscribing module and component scope.
/// Protected execution members require a bound receiver and are not ordinary callbacks.
fn verify_system_handler(m: &Module, caller: &Function, handler: Id, args: &[Type]) -> Result<()> {
    let target = m
        .functions
        .iter()
        .find(|f| f.id == handler)
        .ok_or("unknown system event handler")?;
    if target.owner != caller.owner
        || m.execution.contains_member(handler)
        || target.signature.args.as_slice() != args
        || target.signature.result.is_some()
    {
        return Err("invalid system event handler scope or signature".into());
    }
    Ok(())
}

/// Checks that `TakeLocal` and `TakeIndex` appear only in the updates they
/// are made for: `TakeLocal i; (key TakeIndex)*; (key value SetIndex | value
/// Append); SetIndex*; StoreLocal i` with one final `SetIndex` for each
/// `TakeIndex`. Each key and value is one
/// `Const` or a `LoadLocal` of another local. The local therefore gets a value
/// again before anything can read it, and every member taken out of a
/// collection is put back. These instructions never branch, so code can only
/// leave such an update by an error, which ends the task.
fn verify_takes(code: &[Op]) -> Result<()> {
    use Op::*;
    let operand = |at: usize, root: u64| {
        matches!(code.get(at), Some(Const(_)))
            || matches!(code.get(at), Some(LoadLocal(i)) if *i != root)
    };
    let is = |at: usize, op: &Op| code.get(at) == Some(op);
    let update = |start: usize, root: u64| -> Option<usize> {
        let mut at = start;
        let mut depth = 0usize;
        while operand(at, root) && is(at + 1, &TakeIndex) {
            depth += 1;
            at += 2;
        }
        if operand(at, root) && is(at + 1, &Append) {
            at += 2;
        } else if operand(at, root) && operand(at + 1, root) && is(at + 2, &SetIndex) {
            at += 3;
        } else {
            return None;
        }
        for _ in 0..depth {
            if !is(at, &SetIndex) {
                return None;
            }
            at += 1;
        }
        is(at, &StoreLocal(root)).then_some(at + 1)
    };
    let mut pc = 0;
    while pc < code.len() {
        match &code[pc] {
            TakeIndex => return Err("TakeIndex outside an update after TakeLocal".into()),
            TakeLocal(root) => {
                pc = update(pc + 1, *root)
                    .ok_or("TakeLocal must start an update that stores the local again")?;
            }
            _ => pc += 1,
        }
    }
    Ok(())
}

/// Verifies `f` (`&Function`) in the context of `m` (`&Module`).
/// Tracks abstract operand types across control flow and checks every
/// instruction, branch, structured loop, and return. Returns `Ok(())`
/// when all reachable instruction states are consistent.
///
/// # Errors
///
/// Rejects invalid locals, instruction shapes, jumps, call signatures,
/// unreachable instructions, incompatible stack merges, and resource limits.
fn verify_function(
    m: &Module,
    f: &Function,
    mut observe_types: impl FnMut(usize, &[Type]),
) -> Result<()> {
    use Op::*;
    verify_takes(&f.code)?;
    for t in &f.locals {
        // Instance identities are internal locals only, never public function,
        // state, host, or aggregate types. Require a local owner contract.
        if let Type::Reference(ReferenceType::StructInstance(owner)) = t {
            if !m
                .execution
                .struct_events
                .iter()
                .any(|g| &g.owner == owner.as_ref())
            {
                return Err("unknown struct instance local owner".into());
            }
            // A bare declaration is not a capability; require an actual
            // instance instruction in this function as well.
            if !f
                .code
                .iter()
                .any(|op| matches!(op, Feature(id, _) if crate::features::is_struct_instance(*id)))
            {
                return Err("struct instance references are not yet available in bytecode without an instance feature".into());
            }
            t.validate()?;
        } else {
            m.execution.verify_type(t)?;
        }
    }
    if !f.locals.starts_with(&f.signature.args) || f.code.is_empty() {
        return Err("invalid function shape".into());
    }
    // Every backward edge belongs to a unique, properly nested loop. An
    // ordinary branch may leave a loop, but cannot bypass its entry guard.
    let mut loops = Vec::new();
    let mut entries = BTreeSet::new();
    let mut loop_starts = BTreeSet::new();
    for (pc, op) in f.code.iter().enumerate() {
        match op {
            LoopEnter => {
                entries.insert(pc);
            }
            LoopBack(i) => {
                let start = crate::limits::position(*i);
                if start + 1 >= pc || !entries.contains(&start) || !loop_starts.insert(start) {
                    return Err("invalid loop backedge".into());
                }
                loops.push((start, pc));
            }
            _ => {}
        }
    }
    // Sort once and track the active, properly nested loop regions. A region
    // starting before its parent's backedge must also end within the parent.
    // This preserves the crossing-region rule without pairwise comparisons.
    loops.sort_unstable_by_key(|&(start, _)| start);
    let mut active = Vec::<(usize, usize)>::new();
    for &(start, end) in &loops {
        while active
            .last()
            .is_some_and(|&(_, parent_end)| parent_end < start)
        {
            active.pop();
        }
        if active
            .last()
            .is_some_and(|&(_, parent_end)| end > parent_end)
        {
            return Err("crossing loop regions".into());
        }
        active.push((start, end));
    }
    // For each target, record the innermost loop whose entry it would bypass.
    // Loop bodies include the backedge but exclude the LoopEnter instruction.
    // Forward branches originating before that entry must not land in its body.
    let mut body_starts = vec![None; f.code.len()];
    for &(start, end) in &loops {
        body_starts[start + 1] = Some((start, end));
    }
    active.clear();
    let mut innermost = vec![None; f.code.len()];
    for pc in 0..f.code.len() {
        while active.last().is_some_and(|&(_, end)| end < pc) {
            active.pop();
        }
        if let Some(region) = body_starts[pc] {
            active.push(region);
        }
        innermost[pc] = active.last().map(|&(start, _)| start);
    }
    // A structured conditional is a region with a normal false edge and a
    // normal join. Its extra skip edge must be a real block exit, not an
    // arbitrary guest-selected jump. Exclude crossings and entry into bodies.
    let mut block_at = vec![None::<(usize, usize)>; f.code.len()];
    let mut blocks = Vec::<(usize, usize)>::new();
    for (pc, op) in f.code.iter().enumerate() {
        while blocks.last().is_some_and(|&(_, end)| pc >= end) {
            blocks.pop();
        }
        block_at[pc] = blocks.last().copied();
        if let JumpFalseBlock(other, end) = op {
            let (other, end) = (
                crate::limits::position(*other),
                crate::limits::position(*end),
            );
            if other <= pc
                || other > end
                || end >= f.code.len()
                || blocks
                    .last()
                    .is_some_and(|&(_, parent_end)| end > parent_end)
                || innermost[pc] != innermost[end]
                || (other != end
                    && !matches!(f.code.get(other - 1), Some(Jump(i)) if crate::limits::position(*i) == end)
                    && !matches!(f.code.get(other - 1), Some(Return)))
            {
                return Err("invalid structured conditional region".into());
            }
            blocks.push((pc, end));
        }
    }
    // Explicit destinations (including implicit loop backedge destinations)
    // must not enter the middle of an optional feature guard or a block.
    // Range extrema of explicit incoming edges. A guard may cover multiple
    // instructions only when no explicit edge enters its true arm from outside.
    // A segment tree keeps nested guard checks O(log n) rather than rescanning
    // potentially overlapping regions for every feature operation.
    let has_optional_features = f
        .code
        .iter()
        .any(|op| matches!(op, Feature(id, _) if *id != crate::features::QUERY));
    let leaf_count = f.code.len().next_power_of_two();
    let mut branch_sources = if has_optional_features {
        vec![(usize::MAX, 0usize); 2 * leaf_count]
    } else {
        Vec::new()
    };
    for (pc, op) in f.code.iter().enumerate() {
        let targets = match op {
            Jump(i) | JumpFalse(i) => [Some(crate::limits::position(*i)), None],
            JumpFalseBlock(other, end) => [
                Some(crate::limits::position(*other)),
                Some(crate::limits::position(*end)),
            ],
            LoopBack(i) => [Some(crate::limits::position(*i) + 1), None],
            _ => [None, None],
        };
        for target in targets.into_iter().flatten() {
            if target >= f.code.len() {
                return Err("branch target out of range".into());
            }
            if has_optional_features {
                let slot = &mut branch_sources[leaf_count + target];
                slot.0 = slot.0.min(pc);
                slot.1 = slot.1.max(pc);
            }
            if innermost[target].is_some_and(|entry| pc < entry) {
                return Err("branch bypasses loop entry".into());
            }
            if block_at[target].is_some_and(|(header, end)| pc < header || pc >= end)
                || block_at[pc].is_some_and(|(header, end)| target <= header || target > end)
            {
                return Err("branch crosses structured conditional boundary".into());
            }
        }
    }
    if has_optional_features {
        for i in (1..leaf_count).rev() {
            branch_sources[i] = (
                branch_sources[2 * i].0.min(branch_sources[2 * i + 1].0),
                branch_sources[2 * i].1.max(branch_sources[2 * i + 1].1),
            );
        }
    }
    let mut guarded_until = BTreeMap::<u16, usize>::new();
    // Forward edges must agree on the complete stack at each merge point.
    let mut incoming = vec![None::<Vec<Type>>; f.code.len()];
    // Track ordinary forward predecessors independently of synthetic SKIP
    // edges, so a structured block cannot invent its only continuation.
    let mut ordinary_predecessor = vec![None::<usize>; f.code.len()];
    incoming[0] = Some(vec![]);
    for pc in 0..f.code.len() {
        let mut s = incoming[pc].take().ok_or("unreachable instruction")?;
        observe_types(pc, &s);
        let mut next = vec![pc + 1];
        if has_optional_features && pc > 0 && branch_sources[leaf_count + pc].0 == usize::MAX {
            if let Feature(query, bytes) = &f.code[pc - 1] {
                if *query == crate::features::QUERY {
                    if let Ok(id) = crate::features::query_target(bytes) {
                        if let JumpFalse(other) | JumpFalseBlock(other, _) = &f.code[pc] {
                            let (start, end) = (pc + 1, crate::limits::position(*other));
                            if start < end {
                                let (mut l, mut r) = (leaf_count + start, leaf_count + end);
                                let (mut min, mut max) = (usize::MAX, 0usize);
                                while l < r {
                                    if l % 2 == 1 {
                                        min = min.min(branch_sources[l].0);
                                        max = max.max(branch_sources[l].1);
                                        l += 1;
                                    }
                                    if r % 2 == 1 {
                                        r -= 1;
                                        min = min.min(branch_sources[r].0);
                                        max = max.max(branch_sources[r].1);
                                    }
                                    l /= 2;
                                    r /= 2;
                                }
                                if min >= start && max < end {
                                    let until = guarded_until.entry(id).or_default();
                                    *until = (*until).max(end);
                                }
                            }
                        }
                    }
                }
            }
        }
        match f.code[pc].clone() {
            Const(v) => {
                v.validate_literal()?;
                let ty = v.ty();
                if let Value::NullReference(ReferenceType::StructInstance(owner)) = &v {
                    // A typed null may only clear a matching internal local.
                    // It cannot construct an identity, enter a public signature,
                    // or be used as an arbitrary instance operand.
                    let Some(StoreLocal(slot)) = f.code.get(pc + 1) else {
                        return Err("struct instance null must clear a local".into());
                    };
                    if crate::limits::position(*slot) < f.signature.args.len()
                        || f.locals.get(crate::limits::position(*slot)) != Some(&ty)
                        || !m
                            .execution
                            .struct_events
                            .iter()
                            .any(|group| &group.owner == owner.as_ref())
                    {
                        return Err("invalid struct instance local clear".into());
                    }
                } else {
                    m.execution.verify_type(&ty)?;
                }
                s.push(ty);
            }
            LoadLocal(i) | TakeLocal(i) => s.push(
                f.locals
                    .get(crate::limits::position(i))
                    .ok_or("local index")?
                    .clone(),
            ),
            StoreLocal(i) => pop(
                &mut s,
                f.locals
                    .get(crate::limits::position(i))
                    .ok_or("local index")?
                    .clone(),
            )?,
            LoadState(i) => s.push(
                m.states
                    .get(crate::limits::position(i))
                    .ok_or("state index")?
                    .initial
                    .ty(),
            ),
            StoreState(i) => pop(
                &mut s,
                m.states
                    .get(crate::limits::position(i))
                    .ok_or("state index")?
                    .initial
                    .ty(),
            )?,
            Add(t) | Sub(t) | Mul(t) | Div(t) | Rem(t) | Lt(t) | Le(t) => {
                if !data_ops::numeric(&t) {
                    return Err("numeric operand required".into());
                }
                pop(&mut s, t.clone())?;
                pop(&mut s, t.clone())?;
                s.push(if matches!(f.code[pc], Lt(_) | Le(_)) {
                    Type::Bool
                } else {
                    t
                });
            }
            Neg(t) => {
                if !matches!(t, Type::Int | Type::Float64 | Type::Float(_)) {
                    return Err("invalid negation".into());
                }
                pop(&mut s, t.clone())?;
                s.push(t);
            }
            Eq(t) => {
                m.execution.verify_type(&t)?;
                if t.contains_reference() {
                    return Err("reference identity requires RefEqual".into());
                }
                pop(&mut s, t.clone())?;
                pop(&mut s, t)?;
                s.push(Type::Bool);
            }
            Not => {
                pop(&mut s, Type::Bool)?;
                s.push(Type::Bool);
            }
            And | Or => {
                pop(&mut s, Type::Bool)?;
                pop(&mut s, Type::Bool)?;
                s.push(Type::Bool);
            }
            ScheduleTimer(id) | CancelTimer(id) => {
                let target = m
                    .functions
                    .iter()
                    .find(|f| f.id == id)
                    .ok_or("unknown timer callback")?;
                if m.language != Language::Sharp
                    || target.owner != f.owner
                    || !target.asynchronous
                    || !target.signature.args.is_empty()
                    || target.signature.result.is_some()
                {
                    return Err("invalid timer callback".into());
                }
                if matches!(f.code[pc], ScheduleTimer(_)) {
                    pop(&mut s, Type::Bool)?;
                    pop(&mut s, Type::Int)?;
                }
            }
            CancelTask(id) => {
                let target = m
                    .functions
                    .iter()
                    .find(|f| f.id == id)
                    .ok_or("unknown task callback")?;
                if m.language != Language::Sharp || target.owner != f.owner || !target.asynchronous
                {
                    return Err("invalid task callback scope or signature".into());
                }
            }
            Emit(id) => {
                let args = if let Some(event) = m.execution.event(id) {
                    &event.args
                } else {
                    let owner = f.owner.ok_or("emit outside custom component")?;
                    let component =
                        m.ui.as_ref()
                            .and_then(|v| v.component(owner))
                            .filter(|c| c.external.is_none())
                            .ok_or("unknown emit owner")?;
                    &component
                        .events
                        .iter()
                        .find(|e| e.id == id)
                        .ok_or("unknown emitted event")?
                        .args
                };
                for ty in args.iter().rev() {
                    pop(&mut s, ty.clone())?;
                }
            }
            Call(i) | AwaitCall(i) => {
                let target = m
                    .functions
                    .iter()
                    .find(|f| f.id == i)
                    .ok_or("function ID")?;
                let awaited = matches!(f.code[pc], AwaitCall(_));
                if target.asynchronous != awaited || (awaited && !f.asynchronous) {
                    return Err("invalid async function call".into());
                }
                call(&mut s, &target.signature)?;
            }
            CallImport(i) | AwaitImport(i) => {
                let target = m.imports.iter().find(|f| f.id == i).ok_or("import ID")?;
                let awaited = matches!(f.code[pc], AwaitImport(_));
                if target.asynchronous != awaited
                    || (awaited && !f.asynchronous)
                    || (stdlib::external(target.target) && awaited != f.asynchronous)
                {
                    return Err("invalid async library call".into());
                }
                call(&mut s, &target.signature)?;
            }
            DeferCall(i) | DeferImport(i) => {
                let (sig, asynchronous) = if matches!(f.code[pc], DeferCall(_)) {
                    let target = m
                        .functions
                        .iter()
                        .find(|f| f.id == i)
                        .ok_or("defer function ID")?;
                    (&target.signature, target.asynchronous)
                } else {
                    let target = m
                        .imports
                        .iter()
                        .find(|f| f.id == i)
                        .ok_or("defer import ID")?;
                    if stdlib::reserved_path(&target.alias) {
                        return Err("standard functions cannot be deferred".into());
                    }
                    (&target.signature, target.asynchronous)
                };
                if asynchronous || sig.result.is_some() {
                    return Err("invalid deferred target".into());
                }
                call(&mut s, sig)?;
            }
            CallHost(i) | AwaitHost(i) => {
                if matches!(f.code[pc], AwaitHost(_)) != f.asynchronous {
                    return Err("invalid async host call".into());
                }
                call(
                    &mut s,
                    &m.hosts
                        .iter()
                        .find(|h| h.id == i)
                        .ok_or("host ID")?
                        .signature,
                )?;
            }
            CallNSI(contract) | AwaitNSI(contract) => {
                let awaited = matches!(f.code[pc], AwaitNSI(_));
                if contract.asynchronous != awaited || (awaited && !f.asynchronous) {
                    return Err("invalid async NSI call".into());
                }
                contracts::Registry::default().register_nsi_function(contract.clone())?;
                call(&mut s, &contract.signature)?;
            }
            Info(query) => call(&mut s, &query.signature())?,
            HasChunk | ReadChunk => call(
                &mut s,
                &crate::binary::dynamic_section::signature(matches!(f.code[pc], ReadChunk)),
            )?,
            Feature(id, operands) => {
                if id == crate::features::QUERY {
                    crate::features::query_target(&operands)?;
                    s.push(Type::Bool);
                } else if id == crate::features::VM_FEATURE_AVAILABLE {
                    crate::features::capability_query(&operands)?;
                    s.push(Type::Bool);
                } else if id == crate::features::NSI_AVAILABLE {
                    let contract = binary::decode_nsi_contract(&operands)?;
                    contracts::Registry::default().register_nsi_function(contract)?;
                    s.push(Type::Bool);
                } else if crate::features::is_struct_instance(id) {
                    use crate::features::*;
                    let (owner, event, handler) = instance_operands(id, &operands)?;
                    let group = m
                        .execution
                        .struct_events
                        .get(owner)
                        .ok_or("unknown struct instance owner")?;
                    let reference = Type::Reference(ReferenceType::StructInstance(
                        std::sync::Arc::new(group.owner.clone()),
                    ));
                    match id {
                        STRUCT_INSTANCE_CREATE => {
                            pop(&mut s, group.owner.clone())?;
                            s.push(reference);
                        }
                        STRUCT_INSTANCE_READ => {
                            pop(&mut s, reference)?;
                            s.push(group.owner.clone());
                        }
                        STRUCT_INSTANCE_WRITE => {
                            pop(&mut s, group.owner.clone())?;
                            pop(&mut s, reference)?;
                        }
                        STRUCT_INSTANCE_SUBSCRIBE | STRUCT_INSTANCE_EMIT => {
                            let event = group
                                .events
                                .get(event.ok_or("missing instance event index")?)
                                .ok_or("unknown struct instance event")?;
                            if id == STRUCT_INSTANCE_SUBSCRIBE {
                                let handler = handler.ok_or("missing instance handler")?;
                                let target = m
                                    .functions
                                    .iter()
                                    .find(|f| f.id == handler)
                                    .ok_or("unknown struct event handler")?;
                                if target.exported
                                    || target.owner.is_some()
                                    || target.signature.result.is_some()
                                    || target.signature.args != event.args
                                    || m.execution.contains_member(handler)
                                {
                                    return Err("invalid struct event handler".into());
                                }
                            } else {
                                for ty in event.args.iter().rev() {
                                    pop(&mut s, ty.clone())?;
                                }
                            }
                            pop(&mut s, reference)?;
                        }
                        _ => return Err("unknown struct instance feature".into()),
                    }
                } else {
                    // The exact availability query dominates this entire true arm.
                    // Unknown operations remain stack-neutral and never execute
                    // on this runtime. A future implementation must verify its
                    // actual operands and stack signature independently.
                    if guarded_until.get(&id).is_none_or(|end| pc >= *end) {
                        return Err("unsupported required feature".into());
                    }
                }
            }
            RestrictOpcode(target, _) => target.validate()?,
            SubscribeHost(event, handler) => {
                verify_system_handler(m, f, handler, &event.args)?;
                if event.id != contracts::event_id(&event.alias, &event.name) {
                    return Err("host event ID does not follow from its name".into());
                }
                contracts::Registry::default().register_host_event(event)?;
                s.push(Type::Reference(ReferenceType::HostSubscription));
            }
            UnsubscribeHost => pop(&mut s, Type::Reference(ReferenceType::HostSubscription))?,
            SubscribeNSI(event, handler) => {
                verify_system_handler(m, f, handler, &event.args)?;
                contracts::Registry::default().register_nsi_event(event)?;
                s.push(Type::Reference(ReferenceType::NsiSubscription));
            }
            UnsubscribeNSI => pop(&mut s, Type::Reference(ReferenceType::NsiSubscription))?,
            Jump(i) | JumpFalse(i) => {
                let target = crate::limits::position(i);
                if target <= pc || target >= f.code.len() {
                    return Err("invalid/ backward jump".into());
                }
                if matches!(f.code[pc], JumpFalse(_)) {
                    pop(&mut s, Type::Bool)?;
                    next.push(target);
                } else {
                    next = vec![target];
                }
            }
            JumpFalseBlock(other, end) => {
                pop(&mut s, Type::Bool)?;
                next.push(crate::limits::position(other));
                // Verify the SKIP edge against all ordinary stack merges.
                next.push(crate::limits::position(end));
            }
            LoopEnter => {
                if !s.is_empty() {
                    return Err("nonempty loop entry stack".into());
                }
            }
            LoopBack(_) => {
                if !s.is_empty() {
                    return Err("nonempty loop backedge stack".into());
                }
                next.clear();
            }
            Concat => {
                pop(&mut s, Type::String)?;
                pop(&mut s, Type::String)?;
                s.push(Type::String);
            }
            ToText => {
                if !s.pop().ok_or("empty stack")?.scalar() {
                    return Err("text conversion requires scalar".into());
                }
                s.push(Type::String);
            }
            Pop => {
                s.pop().ok_or("empty stack")?;
            }
            Return => {
                if let Some(t) = &f.signature.result {
                    pop(&mut s, t.clone())?;
                }
                if !s.is_empty() {
                    return Err("nonempty return stack".into());
                }
                next.clear();
            }
            JitMark => {
                if !s.is_empty() {
                    return Err("JitMark needs an empty operand stack".into());
                }
            }
            JitEnd => {}
            op if crate::execution::uses_opcode(&op) => {
                crate::execution::check(m, f, &op, &mut s)?;
            }
            op => {
                if let Make(t, _) | Convert(t) = &op {
                    m.execution.verify_type(t)?;
                }
                if !data_ops::check(&op, &mut s)? {
                    return Err("unknown instruction".into());
                }
            }
        }
        observe_types(pc, &s);
        if features::profile_checks_types(&m.execution.disabled_features) {
            for ty in &s {
                features::require_resolved_profile_type(&m.execution.disabled_features, ty)?;
            }
        }
        let ordinary_reachable = pc == 0 || ordinary_predecessor[pc].is_some();
        let structured = matches!(f.code[pc], JumpFalseBlock(..));
        let edge_count = next.len();
        for (index, n) in next.into_iter().enumerate() {
            let slot = incoming.get_mut(n).ok_or("fallthrough past function")?;
            match slot {
                Some(old) if *old != s => return Err("inconsistent branch stack".into()),
                Some(_) => {}
                // The last successor takes the stack over: copying it at every
                // instruction would cost time quadratic in the stack depth.
                None if index + 1 == edge_count => *slot = Some(std::mem::take(&mut s)),
                None => *slot = Some(s.clone()),
            }
            // The final edge of JumpFalseBlock is the synthetic SKIP edge.
            if ordinary_reachable && !(structured && index + 1 == edge_count) {
                ordinary_predecessor[n] = Some(pc);
            }
        }
    }
    for (pc, op) in f.code.iter().enumerate() {
        if let JumpFalseBlock(_, end) = op {
            if ordinary_predecessor[crate::limits::position(*end)].is_none_or(|source| source < pc)
            {
                return Err("structured conditional has no ordinary join".into());
            }
        }
    }
    Ok(())
}

/// The operand types before and then after each instruction of `f`, for the
/// JIT analysis. Fails like `verify` on an invalid function.
pub(crate) fn function_types(
    m: &Module,
    f: &Function,
    observe: impl FnMut(usize, &[Type]),
) -> Result<()> {
    verify_function(m, f, observe)
}

// Reuse the verifier's operand types for trusted VM restrictions. Observe both
// sides of each instruction, so a denied result cannot trigger a host call
// before the restriction is enforced. No bytecode or opcode is changed.
#[cfg(feature = "runtime")]
pub(crate) fn observe_function_types(
    m: &Module,
    f: &Function,
    observe: impl FnMut(usize, &[Type]),
) -> Result<()> {
    verify_function(m, f, observe)
}
