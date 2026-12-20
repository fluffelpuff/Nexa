//! Module events, events of struct values and `async` tasks that wait for the host.
//!
//! The reference keeps the event queue and the waiting tasks. Every `await` of a
//! host call commits what ran before it; a failing turn leaves no trace.
use super::*;
use nexa::vm::Execution;
use std::collections::VecDeque;

/// Code up to the next `await`, or up to the end.
struct Segment {
    body: Vec<S>,
    /// A local taken before the `await`; it must survive the wait.
    capture: Option<E>,
    /// Argument of the host call, and whether it goes through `Fetch`.
    request: Option<(E, bool)>,
}

/// `Step`, two tasks, two handlers of `E0` and two of `E1`.
struct Routine {
    header: &'static str,
    parameter: bool,
    segments: Vec<Segment>,
}

const HANDLERS: [[usize; 2]; 2] = [[3, 4], [5, 6]];
const ENTRIES: [&str; 3] = ["Step", "Task0", "Task1"];

#[derive(Clone, Copy, Debug)]
enum Job {
    Handler(usize, i64),
    Struct(u8, i64),
}

struct Waiting {
    routine: usize,
    segment: usize,
    locals: Vec<V>,
    argument: i64,
    fetch: bool,
    sequence: u64,
}

struct Reference<'a> {
    routines: &'a [Routine],
    state: Env,
    queue: VecDeque<Job>,
}

impl Reference<'_> {
    /// Runs one turn. `Ok` holds the task if it now waits for the host.
    fn turn(
        &mut self,
        routine: usize,
        segment: usize,
        locals: Vec<V>,
    ) -> Result<Option<Waiting>, ()> {
        let code = &self.routines[routine].segments[segment];
        let mut env = self.state.clone();
        env.vars.extend(locals);
        execute(&code.body, &mut env)?;
        if let Some(capture) = &code.capture {
            let value = capture.eval(&env)?;
            env.vars.push(value);
        }
        let request = match &code.request {
            Some((argument, fetch)) => Some((int(argument.eval(&env)?), *fetch)),
            None => None,
        };
        let locals = env.vars.split_off(VARIABLES.len());
        for raised in std::mem::take(&mut env.emitted) {
            match raised {
                Raised::Module(event, value) => self.queue.extend(
                    HANDLERS[usize::from(event)].map(|handler| Job::Handler(handler, value)),
                ),
                Raised::Struct(handler, value) => self.queue.push_back(Job::Struct(handler, value)),
            }
        }
        self.state = env;
        Ok(request.map(|(argument, fetch)| Waiting {
            routine,
            segment: segment + 1,
            locals,
            argument,
            fetch,
            sequence: 0,
        }))
    }

    fn job(&mut self, job: Job) -> Result<Option<Waiting>, ()> {
        match job {
            Job::Handler(routine, value) => self.turn(routine, 0, vec![V::Int(value)]),
            Job::Struct(handler, value) => {
                let factor = if handler == 0 { 1 } else { 2 };
                self.state.total = self.state.total % 1000 * factor + value % 1000;
                Ok(None)
            }
        }
    }
}

/// Inserts events at random places, also inside loops and branches.
fn sprinkle(rng: &mut Rng, body: &mut Vec<S>, vars: &[V], events: &[u8], loops: usize) {
    for statement in body.iter_mut() {
        match statement {
            S::If(_, then, other) => {
                sprinkle(rng, then, vars, events, loops);
                sprinkle(rng, other, vars, events, loops);
            }
            S::Loop(_, inner) => sprinkle(rng, inner, vars, events, loops + 1),
            S::Switch(_, cases, other) => {
                for (_, inner) in cases.iter_mut() {
                    sprinkle(rng, inner, vars, events, loops);
                }
                sprinkle(rng, other, vars, events, loops);
            }
            _ => {}
        }
    }
    let count = if loops == 0 {
        rng.below(3)
    } else {
        usize::from(rng.chance(25))
    };
    for _ in 0..count {
        let value = |rng: &mut Rng| {
            Gen {
                rng,
                vars,
                state: true,
                counters: loops,
                constant: false,
                mild: true,
            }
            .expr(Ty::Int, 2)
        };
        let statement = if !events.is_empty() && rng.chance(65) {
            let event = rng.pick(events);
            S::Emit(event, value(rng))
        } else {
            let handlers = rng.below(3) as u8;
            S::Raise(value(rng), handlers, value(rng))
        };
        let at = rng.below(body.len() + 1);
        body.insert(at, statement);
    }
}

fn routine(
    rng: &mut Rng,
    header: &'static str,
    parameter: bool,
    awaits: usize,
    events: &[u8],
) -> Routine {
    let mut vars = initial_state(rng);
    if parameter {
        vars.push(V::Int(1));
    }
    let segments = (0..=awaits)
        .map(|segment| {
            let mut body = block(rng, &vars, 1, 0);
            body.truncate(3);
            sprinkle(rng, &mut body, &vars, events, 0);
            let value = |rng: &mut Rng, vars: &[V]| {
                Gen {
                    rng,
                    vars,
                    state: true,
                    counters: 0,
                    constant: false,
                    mild: true,
                }
                .expr(Ty::Int, 2)
            };
            let (capture, request) = if segment < awaits {
                let capture = value(rng, &vars);
                vars.push(V::Int(1));
                let request = (value(rng, &vars), rng.chance(30));
                // The answer of the host.
                vars.push(V::Int(1));
                (Some(capture), Some(request))
            } else {
                (None, None)
            };
            Segment {
                body,
                capture,
                request,
            }
        })
        .collect();
    Routine {
        header,
        parameter,
        segments,
    }
}

fn source(initial: &[V], routines: &[Routine]) -> String {
    let mut out = String::from(
        "#registry\n\tfunction host::Get(int) -> int\n#end\n\n@use host\n\nstruct Probe {\nint value;\nevent Changed(int value);\n}\n\nfn Probe::Set(self, int n) {\nself.value = n;\nemit self.Changed(n);\n}\n\n",
    );
    out.push_str(PRELUDE);
    for (i, v) in initial.iter().enumerate() {
        out.push_str(&format!(
            "state {} v{i} = {};\n",
            v.ty().name(),
            v.literal()
        ));
    }
    out.push_str("state int[] xs = int[]{1, 2, 3};\nstate map[int, int] m = map[int, int]{};\nstate int total = 0;\n\n");
    out.push_str("event E0(int a);\nevent E1(int a);\n\nasync fn Fetch(int x) int {\nint got = await host::Get(x);\nreturn got % 1000 + 1;\n}\n\n");
    for routine in routines {
        out.push_str(routine.header);
        out.push_str(" {\n");
        let mut local = VARIABLES.len();
        if routine.parameter {
            out.push_str(&format!("int v{local} = a;\n"));
            local += 1;
        }
        let mut next = 0;
        for segment in &routine.segments {
            write(&segment.body, &mut out, 0, &mut next);
            if let (Some(capture), Some((argument, fetch))) = (&segment.capture, &segment.request) {
                out.push_str(&format!("int v{local} = {};\n", capture.emit(0)));
                let call = if *fetch { "Fetch" } else { "host::Get" };
                out.push_str(&format!(
                    "int v{} = await {call}({});\n",
                    local + 1,
                    argument.emit(0)
                ));
                local += 2;
            }
        }
        out.push_str("}\n\n");
    }
    out.push_str(&format!(
        "export fn Read() {} {{\n{}}}\n",
        result_types(),
        returned()
    ));
    out
}

/// Compares the outcome of one turn and remembers a task that now waits.
fn settle(
    actual: nexa::Result<Execution>,
    expected: Result<Option<Waiting>, ()>,
    waiting: &mut Vec<Waiting>,
) -> Result<bool, String> {
    match (actual, expected) {
        (Ok(Execution::Completed(_)), Ok(None)) => Ok(false),
        (Ok(Execution::AwaitingHost(request)), Ok(Some(mut task)))
            if request.args == [Value::Int(task.argument)] =>
        {
            task.sequence = request.sequence;
            waiting.push(task);
            Ok(false)
        }
        (Err(_), Err(())) => Ok(true),
        (actual, expected) => Err(format!(
            "VM gives {actual:?}, reference {}",
            match expected {
                Ok(None) => "completes".into(),
                Ok(Some(task)) => format!("waits with {}", task.argument),
                Err(()) => "fails".into(),
            }
        )),
    }
}

pub(super) fn case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed ^ 0x7a5c);
    let initial = initial_state(&mut rng);
    let awaits = |rng: &mut Rng| 1 + rng.below(2);
    let (first, second) = (awaits(&mut rng), awaits(&mut rng));
    let routines = [
        routine(&mut rng, "export fn Step()", false, 0, &[0, 1]),
        routine(&mut rng, "export async fn Task0()", false, first, &[0, 1]),
        routine(&mut rng, "export async fn Task1()", false, second, &[0, 1]),
        routine(&mut rng, "onevent E0(int a)", true, 0, &[1]),
        routine(&mut rng, "onevent E0(int a)", true, 0, &[1]),
        routine(&mut rng, "onevent E1(int a)", true, 0, &[]),
        routine(&mut rng, "async onevent E1(int a)", true, 1, &[]),
    ];
    let source = source(&initial, &routines);
    let fail = |message: String| format!("{message}\n{source}");
    let bytes = valid(&source).map_err(fail)?;
    let mut vm = host_machine(&bytes).map_err(fail)?;
    let mut reference = Reference {
        routines: &routines,
        state: Env {
            vars: initial.clone(),
            xs: vec![1, 2, 3],
            ..Env::default()
        },
        queue: VecDeque::new(),
    };
    let mut waiting: Vec<Waiting> = vec![];
    let mut stopped = false;
    let answer = |rng: &mut Rng| match rng.below(10) {
        0 => i64::MAX,
        1 => -(rng.below(9) as i64),
        _ => rng.below(12) as i64,
    };
    let mut trace = String::new();
    // Random actions first, then everything that is left is brought to an end.
    let mut number = 0;
    loop {
        let draining = number >= 24;
        if draining && waiting.is_empty() && reference.queue.is_empty() {
            break;
        }
        if number > 2000 {
            return Err(fail(format!("the queue does not end\n{trace}")));
        }
        number += 1;
        let choice = if draining {
            if reference.queue.is_empty() {
                6
            } else {
                4
            }
        } else {
            rng.below(11)
        };
        let step = match choice {
            0..=3 => {
                let entry = if choice < 2 { 0 } else { choice - 1 };
                if waiting.len() >= 4 {
                    continue;
                }
                let id = vm
                    .entry(ENTRIES[entry])
                    .ok_or_else(|| fail("missing entry".into()))?;
                trace.push_str(&format!("start {}\n", ENTRIES[entry]));
                let expected = reference.turn(entry, 0, vec![]);
                settle(vm.start(id, &[]), expected, &mut waiting)
            }
            4 | 5 => {
                let job = reference.queue.pop_front();
                trace.push_str(&format!("poll {job:?}\n"));
                match job {
                    None => match vm.poll() {
                        Ok(None) => Ok(false),
                        other => Err(format!("poll without work gives {other:?}")),
                    },
                    Some(job) => {
                        let expected = reference.job(job);
                        match vm.poll() {
                            Ok(None) => Err("an event was not delivered".into()),
                            Ok(Some(execution)) => settle(Ok(execution), expected, &mut waiting),
                            Err(error) => settle(Err(error), expected, &mut waiting),
                        }
                    }
                }
            }
            6 | 7 => {
                if waiting.is_empty() {
                    continue;
                }
                let task = waiting.remove(rng.below(waiting.len()));
                let value = answer(&mut rng);
                trace.push_str(&format!(
                    "resume task in routine {} with {value}\n",
                    task.routine
                ));
                let mut locals = task.locals;
                locals.push(V::Int(if task.fetch { value % 1000 + 1 } else { value }));
                let expected = reference.turn(task.routine, task.segment, locals);
                settle(
                    vm.resume(task.sequence, Some(Value::Int(value))),
                    expected,
                    &mut waiting,
                )
            }
            8 | 9 => {
                if waiting.is_empty() {
                    continue;
                }
                let task = waiting.remove(rng.below(waiting.len()));
                trace.push_str(&format!("drop task in routine {}\n", task.routine));
                let dropped = if choice == 8 {
                    vm.reject(task.sequence)
                } else {
                    vm.cancel_task(task.sequence)
                };
                match dropped {
                    Ok(()) if vm.resume(task.sequence, Some(Value::Int(1))).is_err() => Ok(false),
                    Ok(()) => Err("a dropped task can be resumed".into()),
                    Err(error) => Err(format!("cannot drop a task: {error}")),
                }
            }
            _ => match vm.resume(u64::MAX - 7, Some(Value::Int(1))) {
                Err(_) => Ok(false),
                Ok(other) => Err(format!("an unknown request was resumed: {other:?}")),
            },
        };
        stopped |= step.map_err(|e| fail(format!("{e}\n{trace}")))?;
        let state = vm
            .invoke("Read", &[])
            .map_err(|e| fail(format!("{e}\n{trace}")))?;
        if !state
            .as_ref()
            .is_some_and(|s| same_state(s, &reference.state))
        {
            let env = &reference.state;
            return Err(fail(format!(
                "state differs: VM {state:?}, reference {:?} {:?} {:?} {}\n{trace}",
                env.vars, env.xs, env.m, env.total
            )));
        }
    }
    match vm.poll() {
        Ok(None) => Ok(stopped),
        other => Err(fail(format!("work left over: {other:?}\n{trace}"))),
    }
}
