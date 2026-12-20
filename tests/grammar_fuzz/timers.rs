//! `scheduleTimer`, `cancelTimer`, `cancelTask` and a declared component timer (NX#).
//!
//! The reference keeps a clock. A timer delivers at most once per advance, keeps its
//! phase when it repeats and delivers nothing while its function still waits.
use super::*;
use nexa::vm::Execution;

const SOURCE: &str = "#registry\n\tfunction host::Get(int) -> int\n#end\n\n@use host\n\nstate int t0 = 0;\nstate int t1 = 0;\nstate int t2 = 0;\nstate int t3 = 0;\nstate int got = 0;\n\nasync fn T0() {\nt0 = (t0 + 1) % 1000;\n}\n\nasync fn T1() {\nt1 = (t1 + 1) % 1000;\nint x = await host::Get(t1);\ngot = (got * 7 + x % 1000) % 100000;\n}\n\nasync fn T2() {\nt2 = (t2 + 1) % 1000;\n}\n\nexport fn Start0(int ms, bool again) {\nscheduleTimer(T0, ms, again);\n}\n\nexport fn Start1(int ms, bool again) {\nscheduleTimer(T1, ms, again);\n}\n\nexport fn Start2(int ms, bool again) {\nscheduleTimer(T2, ms, again);\n}\n\nexport fn Stop0() {\ncancelTimer(T0);\n}\n\nexport fn Stop1() {\ncancelTimer(T1);\n}\n\nexport fn Stop2() {\ncancelTimer(T2);\n}\n\nexport fn Cancel1() {\ncancelTask(T1);\n}\n\nexport fn Fail(int ms) {\nscheduleTimer(T0, ms, true);\ncancelTimer(T2);\ncancelTask(T1);\nint z = ms / (ms - ms);\n}\n\nexport fn Read() (int, int, int, int, int) {\nreturn t0, t1, t2, t3, got;\n}\n\nvirtual component Main() {\ntimer every PERIOD {\nt3 = (t3 + 1) % 1000;\n}\n}\n";

#[derive(Clone, Copy)]
struct Timer {
    /// `None` once a one-time timer has queued its only delivery.
    due: Option<u64>,
    interval: u64,
    repeat: bool,
}

/// Timers 0 to 2 are the scheduled ones, 3 is the declared one.
struct Reference {
    clock: u64,
    timers: [Option<Timer>; 4],
    queue: Vec<usize>,
    waiting: Option<(u64, i64)>,
    values: [i64; 5],
}

impl Reference {
    fn schedule(&mut self, timer: usize, interval: u64, repeat: bool) {
        self.timers[timer] = Some(Timer {
            due: Some(self.clock + interval),
            interval,
            repeat,
        });
        self.queue.retain(|&job| job != timer);
    }

    fn cancel(&mut self, timer: usize) {
        self.timers[timer] = None;
        self.queue.retain(|&job| job != timer);
    }

    fn advance(&mut self, milliseconds: u64) {
        self.clock += milliseconds;
        for (index, slot) in self.timers.iter_mut().enumerate() {
            let Some(timer) = slot else { continue };
            let Some(due) = timer.due.filter(|&due| due <= self.clock) else {
                continue;
            };
            let busy = index == 1 && self.waiting.is_some();
            if busy && !timer.repeat {
                continue;
            }
            if !busy && !self.queue.contains(&index) {
                self.queue.push(index);
            }
            timer.due = timer
                .repeat
                .then(|| self.clock + timer.interval - (self.clock - due) % timer.interval);
        }
    }
}

/// Delivers everything that is queued. The effects do not depend on the order.
fn drain(vm: &mut Vm, reference: &mut Reference) -> Result<(), String> {
    let mut expected_request = None;
    let delivered = std::mem::take(&mut reference.queue);
    for &timer in &delivered {
        if timer < 3 && reference.timers[timer].is_some_and(|t| !t.repeat && t.due.is_none()) {
            reference.timers[timer] = None;
        }
        let index = if timer == 3 { 3 } else { timer };
        reference.values[index] = (reference.values[index] + 1) % 1000;
        if timer == 1 {
            expected_request = Some(reference.values[1]);
        }
    }
    let mut count = 0;
    while let Some(execution) = vm.poll()? {
        count += 1;
        match execution {
            Execution::Completed(_) => {}
            Execution::AwaitingHost(request) => {
                let argument = expected_request.take();
                if argument.map(Value::Int).as_ref() != request.args.first() {
                    return Err(format!(
                        "a timer asks the host with {:?}, reference {argument:?}",
                        request.args
                    ));
                }
                reference.waiting = argument.map(|a| (request.sequence, a));
            }
            other => return Err(format!("unexpected {other:?}")),
        }
    }
    if count != delivered.len() || expected_request.is_some() {
        return Err(format!("{count} timer deliveries, reference {delivered:?}"));
    }
    Ok(())
}

pub(super) fn case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed ^ 0x71e5);
    let period = 1 + rng.below(30) as u64;
    let source = SOURCE.replace("PERIOD", &period.to_string());
    let fail = |message: String| format!("{message}\n{source}");
    let bytes = valid_as(&source, Language::Sharp).map_err(fail)?;
    let mut vm = host_machine(&bytes).map_err(fail)?;
    vm.mount().map_err(fail)?;
    let mut reference = Reference {
        clock: 0,
        timers: [None; 4],
        queue: vec![],
        waiting: None,
        values: [0; 5],
    };
    reference.schedule(3, period, true);
    let mut trace = String::new();
    for _ in 0..40 {
        let timer = rng.below(3);
        let step: Result<(), String> = match rng.below(14) {
            0..=2 => {
                let interval = 1 + rng.below(30) as u64;
                let repeat = rng.chance(60);
                trace.push_str(&format!("Start{timer} {interval} {repeat}\n"));
                reference.schedule(timer, interval, repeat);
                vm.invoke(
                    &format!("Start{timer}"),
                    &[Value::Int(interval as i64), Value::Bool(repeat)],
                )
                .map(drop)
            }
            3 => {
                trace.push_str(&format!("Stop{timer}\n"));
                reference.cancel(timer);
                vm.invoke(&format!("Stop{timer}"), &[]).map(drop)
            }
            4 => {
                trace.push_str("Cancel1\n");
                let old = reference.waiting.take();
                vm.invoke("Cancel1", &[])
                    .map(drop)
                    .and_then(|()| match old {
                        Some((sequence, _)) if vm.resume(sequence, Some(Value::Int(1))).is_ok() => {
                            Err("a cancelled task can be resumed".into())
                        }
                        _ => Ok(()),
                    })
            }
            5 => {
                trace.push_str("Fail\n");
                match vm.invoke("Fail", &[Value::Int(1 + rng.below(9) as i64)]) {
                    Err(_) => Ok(()),
                    Ok(_) => Err("Fail() succeeded".into()),
                }
            }
            6..=8 => {
                let milliseconds = rng.below(70) as u32;
                trace.push_str(&format!("advance {milliseconds}\n"));
                reference.advance(u64::from(milliseconds));
                vm.advance_time(milliseconds)
            }
            9..=11 => {
                trace.push_str("drain\n");
                drain(&mut vm, &mut reference)
            }
            _ => match reference.waiting.take() {
                None => Ok(()),
                Some((sequence, _)) => {
                    if rng.chance(75) {
                        let value = rng.below(2000) as i64 - 500;
                        trace.push_str(&format!("resume {value}\n"));
                        reference.values[4] = (reference.values[4] * 7 + value % 1000) % 100_000;
                        match vm.resume(sequence, Some(Value::Int(value))) {
                            Ok(Execution::Completed(_)) => Ok(()),
                            other => Err(format!("resume gives {other:?}")),
                        }
                    } else {
                        trace.push_str("reject\n");
                        vm.reject(sequence)
                    }
                }
            },
        };
        step.map_err(|e| fail(format!("{e}\n{trace}")))?;
        let state = vm
            .invoke("Read", &[])
            .map_err(|e| fail(format!("{e}\n{trace}")))?;
        let same = matches!(&state, Some(Value::Tuple(_, parts))
            if parts.iter().zip(reference.values).all(|(a, b)| *a == Value::Int(b)));
        if !same {
            return Err(fail(format!(
                "state differs: VM {state:?}, reference {:?}\n{trace}",
                reference.values
            )));
        }
    }
    // Unmounting ends every timer and every waiting task.
    vm.unmount().map_err(fail)?;
    if let Some((sequence, _)) = reference.waiting {
        if vm.resume(sequence, Some(Value::Int(1))).is_ok() {
            return Err(fail(format!("a task survives unmount\n{trace}")));
        }
    }
    if vm.poll() != Ok(None) || vm.has_pending_timers() {
        return Err(fail(format!("timers survive unmount\n{trace}")));
    }
    Ok(false)
}
