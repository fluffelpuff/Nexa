//! Program arguments and environment variables of one VM. The host supplies both;
//! nothing here reads or changes the environment of the host process unasked.
use crate::{limits, Result, Type, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Names and values of one environment, and whether names ignore case.
#[derive(Clone, Debug, Default)]
pub struct Environment {
    ignore_case: bool,
    // Keyed by the compared form of the name; the entry keeps the original spelling.
    variables: BTreeMap<String, (Arc<str>, Arc<str>)>,
    bytes: usize,
}

impl Environment {
    /// Builds an environment from pairs of name and value.
    ///
    /// # Errors
    ///
    /// Rejects invalid or repeated names, invalid values and an oversized environment.
    pub fn new<N: AsRef<str>, V: AsRef<str>>(
        variables: impl IntoIterator<Item = (N, V)>,
    ) -> Result<Self> {
        let mut out = Self::default();
        for (name, value) in variables {
            if out.get(name.as_ref()).is_some() {
                return Err(format!("duplicate environment variable: {}", name.as_ref()));
            }
            out.set(name.as_ref(), value.as_ref())?;
        }
        Ok(out)
    }

    /// Copies the environment of this process. Variables that a Nexa string cannot
    /// hold are left out. Names ignore case on Windows. `keep` selects by name.
    pub fn of_process(keep: impl Fn(&str) -> bool) -> Result<Self> {
        let mut out = Self {
            ignore_case: cfg!(windows),
            ..Self::default()
        };
        for (name, value) in std::env::vars_os() {
            let (Ok(name), Ok(value)) = (name.into_string(), value.into_string()) else {
                continue;
            };
            if keep(&name) && check(&name, &value).is_ok() {
                out.set(&name, &value)?;
            }
        }
        Ok(out)
    }

    fn key(&self, name: &str) -> String {
        if self.ignore_case {
            name.to_uppercase()
        } else {
            name.to_owned()
        }
    }

    /// The value of `name`, or `None` if it is not set.
    pub fn get(&self, name: &str) -> Option<&Arc<str>> {
        self.variables.get(&self.key(name)).map(|(_, value)| value)
    }

    /// Sets `name` to `value`; a failure changes nothing.
    ///
    /// # Errors
    ///
    /// Rejects invalid names or values and growth beyond the environment limits.
    pub fn set(&mut self, name: &str, value: &str) -> Result<()> {
        check(name, value)?;
        let key = self.key(name);
        let old = self
            .variables
            .get(&key)
            .map_or(0, |(name, value)| name.len() + value.len());
        let bytes = self.bytes - old + name.len() + value.len();
        if bytes > limits::ENVIRONMENT_BYTES_GUARD {
            return Err("environment size limit".into());
        }
        self.variables.insert(key, (name.into(), value.into()));
        self.bytes = bytes;
        Ok(())
    }

    /// Removes `name` if it is set.
    pub fn remove(&mut self, name: &str) {
        if let Some((name, value)) = self.variables.remove(&self.key(name)) {
            self.bytes -= name.len() + value.len();
        }
    }

    /// The names in ascending order.
    pub fn names(&self) -> impl Iterator<Item = &Arc<str>> {
        self.variables.values().map(|(name, _)| name)
    }
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.contains(['=', '\0']) {
        return Err("invalid environment variable name".into());
    }
    Ok(())
}

fn check(name: &str, value: &str) -> Result<()> {
    check_name(name)?;
    if value.contains('\0') {
        return Err("invalid environment variable value".into());
    }
    Ok(())
}

/// Operations of `std/args` and `std/env`; they need the state of a VM.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LaunchOp {
    ArgCount,
    ArgGet,
    ArgAll,
    EnvGet,
    EnvHas,
    EnvNames,
    EnvSet,
    EnvRemove,
}

impl LaunchOp {
    /// Whether a view may use the operation. Arguments never change, variables may.
    pub(crate) fn reactive_safe(self) -> bool {
        matches!(self, Self::ArgCount | Self::ArgGet | Self::ArgAll)
    }

    pub(crate) fn writes(self) -> bool {
        matches!(self, Self::EnvSet | Self::EnvRemove)
    }
}

/// What the host handed to one VM at its start.
#[derive(Clone, Debug)]
#[cfg_attr(not(feature = "runtime"), allow(dead_code))]
pub(crate) struct Launch {
    // A string slice; the first entry names the program.
    arguments: Value,
    argument_bytes: usize,
    // `None` switches the environment off.
    environment: Option<Environment>,
    // Set by the first read, after which the host can no longer replace the data.
    arguments_used: bool,
    environment_used: bool,
}

fn strings<'a>(values: impl Iterator<Item = &'a str>) -> Result<Value> {
    Value::make(
        Type::Slice(Arc::new(Type::String)),
        values.map(Value::text).collect::<Result<Vec<_>>>()?,
    )
}

// Only a build with the VM lets a host set these.
#[cfg_attr(not(feature = "runtime"), allow(dead_code))]
impl Launch {
    pub(crate) fn new() -> Result<Self> {
        Ok(Self {
            arguments: strings(std::iter::once(""))?,
            argument_bytes: 0,
            environment: Some(Environment::default()),
            arguments_used: false,
            environment_used: false,
        })
    }

    pub(crate) fn set_arguments(&mut self, program: &str, arguments: &[String]) -> Result<()> {
        if self.arguments_used {
            return Err("the program has already read its arguments".into());
        }
        let all = || std::iter::once(program).chain(arguments.iter().map(String::as_str));
        let bytes = all().map(str::len).fold(0usize, usize::saturating_add);
        if bytes > limits::ENVIRONMENT_BYTES_GUARD {
            return Err("argument size limit".into());
        }
        self.arguments = strings(all())?;
        self.argument_bytes = bytes;
        Ok(())
    }

    /// The environment as the program sees it now, for a program it starts. Empty
    /// when the environment is switched off.
    pub(crate) fn environment_map(&self) -> Result<Value> {
        let mut pairs = Vec::new();
        if let Some(environment) = &self.environment {
            let mut names: Vec<_> = environment.names().cloned().collect();
            names.sort();
            for name in names {
                let value = environment.get(&name).cloned().unwrap_or_default();
                pairs.push(Value::String(name));
                pairs.push(Value::String(value));
            }
        }
        Value::make(
            Type::Map(Arc::new(Type::String), Arc::new(Type::String)),
            pairs,
        )
    }
    pub(crate) fn set_environment(&mut self, environment: Option<Environment>) -> Result<()> {
        if self.environment_used {
            return Err("the program has already used its environment".into());
        }
        self.environment = environment;
        Ok(())
    }

    /// Bytes charged to the memory budget of the whole VM.
    pub(crate) fn memory(&self) -> usize {
        self.environment.as_ref().map_or(0, |e| {
            e.variables
                .len()
                .saturating_mul(128)
                .saturating_add(e.bytes.saturating_mul(2))
        }) + self.argument_bytes
    }

    /// Runs `op`. The outer error stops the program, the inner one is for the guest.
    pub(crate) fn run(&mut self, op: LaunchOp, args: &[Value]) -> Result<Result<Value>> {
        use LaunchOp::*;
        let text = |n: usize| match args.get(n) {
            Some(Value::String(s)) => Ok(&**s),
            _ => Err("expected string".to_owned()),
        };
        if matches!(op, ArgCount | ArgGet | ArgAll) {
            self.arguments_used = true;
            let Value::Sequence(_, items) = &self.arguments else {
                return Err("invalid argument list".into());
            };
            return Ok(Ok(match op {
                ArgCount => Value::Int(items.len() as i64),
                ArgAll => self.arguments.clone(),
                _ => {
                    let Some(Value::Int(index)) = args.first() else {
                        return Err("expected int".into());
                    };
                    let item = usize::try_from(*index).ok().and_then(|n| items.get(n));
                    match item {
                        Some(value) => value.clone(),
                        None => return Ok(Err("argument index out of range".into())),
                    }
                }
            }));
        }
        self.environment_used = true;
        let Some(environment) = &mut self.environment else {
            return Ok(match op {
                EnvHas => Ok(Value::Bool(false)),
                EnvNames => Ok(strings(std::iter::empty())?),
                _ => Err("environment disabled".into()),
            });
        };
        if op == EnvNames {
            return Ok(Ok(strings(environment.names().map(|name| &**name))?));
        }
        let name = text(0)?;
        Ok(match op {
            EnvGet => check_name(name).and_then(|()| {
                environment
                    .get(name)
                    .map(|value| Value::String(value.clone()))
                    .ok_or_else(|| "environment variable not set".into())
            }),
            EnvHas => Ok(Value::Bool(environment.get(name).is_some())),
            EnvSet => environment.set(name, text(1)?).map(|()| Value::Error(None)),
            _ => check_name(name).map(|()| {
                environment.remove(name);
                Value::Error(None)
            }),
        })
    }
}
