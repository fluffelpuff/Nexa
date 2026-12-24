//! Read-only runtime information; no reflection or host hardware inspection.
use super::{memory, Task, Vm};
use crate::{
    binary,
    features::{self, CapabilityQuery},
    info::{self, InfoQuery},
    RestrictionMode, RestrictionTarget, Result, Value,
};

fn integer(n: u64) -> Result<Value> {
    Ok(Value::Int(
        i64::try_from(n).map_err(|_| "Info integer out of range")?,
    ))
}
fn limit(n: Option<u64>) -> Result<Value> {
    n.map_or(Ok(Value::Int(-1)), integer)
}
fn logical_limit(n: usize) -> Result<Value> {
    limit((n != usize::MAX).then_some(n as u64))
}

impl Vm {
    pub(super) fn info_value(
        &self,
        module: usize,
        query: InfoQuery,
        args: &[Value],
        task: &Task,
        roots: &memory::Roots<'_>,
    ) -> Result<Value> {
        use InfoQuery::*;
        match query {
            VMVersion => Value::text(env!("CARGO_PKG_VERSION")),
            OperatingSystem => Value::text(std::env::consts::OS),
            Architecture => Value::text(std::env::consts::ARCH),
            ExecutionMode => Value::text(if self.jit_running() {
                "jit"
            } else {
                "interpreter"
            }),
            ExecutionEnvironment => Value::text(if cfg!(target_arch = "wasm32") {
                "wasm"
            } else {
                "native"
            }),
            BuildFingerprint => Value::text(include_str!("../../ABI-FINGERPRINT").trim()),
            ProgramLanguage => Value::text(self.program.language().name()),
            ModuleName => Value::text(
                self.program.modules[module]
                    .identity
                    .as_deref()
                    .unwrap_or(""),
            ),
            ModuleVersion => Value::text(
                &self.program.modules[module]
                    .library_version
                    .map(|v| v.to_string())
                    .unwrap_or_default(),
            ),
            StackId => integer(
                task.vstack
                    .as_ref()
                    .map(|v| self.references.stack_key(v))
                    .transpose()?
                    .unwrap_or(0),
            ),
            IsRootStack => Ok(Value::Bool(task.vstack.is_none())),
            ParentStackId => match task.vstack.as_ref() {
                Some(v) => integer(self.references.stack_parent(v)?),
                None => Ok(Value::Int(-1)),
            },
            MemoryUsed => integer(Self::task_size(task) as u64),
            MemoryLimit => logical_limit(self.limits.memory.task),
            QuantumRemaining => integer(u64::from(task.fuel)),
            QuantumLimit => integer(u64::from(self.limits.fuel)),
            QuantumUsed => integer(u64::from(self.limits.fuel.saturating_sub(task.fuel))),
            StackFuelRemaining => limit(task.budget.fuel_remaining),
            SharedFuelRemaining => limit(self.shared_fuel_remaining),
            StackMemoryLimit => limit(task.budget.memory_limit),
            SharedMemoryLimit => limit(self.shared_memory_limit),
            SharedMemoryUsed => {
                let mut account = memory::MemoryAccount::retained(self)?;
                roots(&mut account)?;
                account.task(task)?;
                integer(account.bytes())
            }
            StackMemoryUsed => {
                let mut account = memory::MemoryAccount::default();
                account.task_execution(task)?;
                integer(account.bytes())
            }
            FileSystemMode => {
                #[cfg(feature = "without-fs")]
                {
                    Value::text("disabled")
                }
                #[cfg(not(feature = "without-fs"))]
                {
                    use crate::filesystem::FsMode;
                    let denied = |name| {
                        self.require_vm_feature(name).is_err()
                            || task.frames.iter().any(|frame| {
                                self.program.modules[frame.target.module]
                                    .execution
                                    .disabled_features
                                    .iter()
                                    .any(|n| n == name)
                            })
                    };
                    let mode = if denied("fs") {
                        FsMode::Disabled
                    } else if denied("fs.full") {
                        self.filesystem.mode().min(FsMode::Restricted)
                    } else {
                        self.filesystem.mode()
                    };
                    Value::text(match mode {
                        FsMode::Disabled => "disabled",
                        FsMode::Restricted => "restricted",
                        FsMode::Full => "full",
                    })
                }
            }
            FeatureAvailable | DatatypeAvailable => {
                let [Value::String(name)] = args else {
                    return Err("expected Info string operand".into());
                };
                if query == DatatypeAvailable && !features::datatype(name) {
                    return Ok(Value::Bool(false));
                }
                let target = if features::capability(name).is_some() {
                    CapabilityQuery::Named(name)
                } else if query == FeatureAvailable && crate::valid_import_path(name) {
                    CapabilityQuery::Module(name)
                } else {
                    return Ok(Value::Bool(false));
                };
                Ok(Value::Bool(self.named_feature_available(
                    module,
                    task.security.as_ref(),
                    target,
                )?))
            }
            OpcodeAvailable | OpcodeRestriction => {
                let [Value::Int(tag)] = args else {
                    return Err("expected Info opcode operand".into());
                };
                let tag = u8::try_from(*tag)
                    .ok()
                    .filter(|tag| binary::is_opcode_tag(*tag));
                let Some(tag) = tag else {
                    return if query == OpcodeAvailable {
                        Ok(Value::Bool(false))
                    } else {
                        Value::text("unsupported")
                    };
                };
                let selector = RestrictionTarget::Opcode(tag);
                let local = task
                    .security
                    .as_ref()
                    .map(|s| s.mode(selector))
                    .transpose()?
                    .flatten();
                let mode = self.opcode_restrictions.mode(selector).max(local);
                if query == OpcodeRestriction {
                    return Value::text(match mode {
                        None => "none",
                        Some(RestrictionMode::Skip) => "skip",
                        Some(RestrictionMode::Trap) => "trap",
                    });
                }
                // Wire-level availability is separate from permissions for a specific operand.
                let available = if tag == info::OPCODE {
                    self.named_feature_available(
                        module,
                        task.security.as_ref(),
                        CapabilityQuery::Named("info"),
                    )?
                } else {
                    let disabled = &self.program.modules[module].execution.disabled_features;
                    let enabled = |name| {
                        self.require_vm_feature(name).is_ok()
                            && features::require_compiler_feature(disabled, name).is_ok()
                    };
                    let asynchronous = (!matches!(tag, 38..=40 | 64 | 66 | 80)
                        || (enabled("async") && enabled("await")))
                        && (!matches!(tag, 72 | 75) || enabled("async"));
                    let nsi = !matches!(tag, 79..=82) || enabled("nsi");
                    let references =
                        !matches!(tag, 56..=76 | 77..=78 | 81..=82) || enabled("reference");
                    let events = tag != 51 || enabled("events");
                    let booleans = !matches!(tag, 11..=16 | 34 | 59) || enabled("bool");
                    let strings = !matches!(tag, 24..=25) || enabled("string");
                    asynchronous && nsi && references && events && booleans && strings
                };
                Ok(Value::Bool(available && mode.is_none()))
            }
        }
    }
}
