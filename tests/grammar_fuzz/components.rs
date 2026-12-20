//! Components: keyed lists, conditions, clicks, events to the parent, row timers,
//! unmounting and remounting.
//!
//! The reference holds the component state and renders the tree it expects. The
//! VM's patches are applied to a shadow tree, which must always equal it.
use super::*;
use nexa::contracts::Id;
use nexa::ui::{Batch, Patch};
use nexa::vm::HostCapabilities;

const SOURCE: &str = r#"#registry
	component column() {
		slot content;
	}
	component text(string text) {
	}
	component button(string text) {
		event click();
	}
	component input(string value) {
		event change(string value);
	}
#end

component Row(int id, int base, int[] peers) {
	state int hits = base;
	event picked(int value);

	on mount {
		hits = hits + 100;
	}

	timer every 10 {
		hits++;
		emit picked(1);
	}

	fn pick() {
		hits++;
		emit picked(hits);
	}

	fn quiet() {
		hits = hits + 10;
	}

	viewnml {
		<column>
			<text>{id}:{hits}:{base}</text>
			<button text="pick" on:click={pick}/>
			<button text="quiet" on:click={quiet}/>
			<if when={hits % 2 == 0}>
				<text>even</text>
				<else><text>odd</text></else>
			</if>
			<if when={hits % 3 == 0}>
				<column>
					<for each={peers} as="peer" key={peer}>
						<text>{id}-{peer}</text>
					</for>
				</column>
			</if>
		</column>
	}
}

component Main() {
	state int[] items = int[]{1, 2, 3};
	state int next = 10;
	state int last = 0;
	state bool open = true;
	state string name = "";
	computed twice = last * 2;

	timer every 10 {
		last = (last + 1) % 1000;
	}

	fn got(int value) {
		last = (last + value) % 1000;
	}

	fn flip() {
		open = !open;
	}

	fn push() {
		if len(items) < 6 {
			items = append(items, next);
			next++;
		}
	}

	fn insert() {
		if len(items) < 6 {
			int middle = len(items) / 2;
			int[] front = append(items[: middle], next);
			items = append(front, items[middle:]...);
			next++;
		}
	}

	fn dropFirst() {
		if len(items) > 0 {
			items = items[1:];
		}
	}

	fn dropLast() {
		if len(items) > 0 {
			items = items[: len(items) - 1];
		}
	}

	fn rotate() {
		if len(items) > 1 {
			items = append(items[1:], items[0]);
		}
	}

	fn swap() {
		if len(items) > 1 {
			int first = items[0];
			items[0] = items[len(items) - 1];
			items[len(items) - 1] = first;
		}
	}

	/** Brings an old key back, which may be there already. **/
	fn again() {
		if len(items) < 6 {
			items = append(items, 1);
		}
	}

	fn crash() {
		last = last + 1;
		items = items[: 0];
		int zero = len(items);
		last = 1 / zero;
	}

	viewnml {
		<column>
			<button text="flip" on:click={flip}/>
			<button text="push" on:click={push}/>
			<button text="insert" on:click={insert}/>
			<button text="dropFirst" on:click={dropFirst}/>
			<button text="dropLast" on:click={dropLast}/>
			<button text="rotate" on:click={rotate}/>
			<button text="swap" on:click={swap}/>
			<button text="again" on:click={again}/>
			<button text="crash" on:click={crash}/>
			<input bind:value={name}/>
			<text>hello {name}</text>
			<if when={open}>
				<column>
					<for each={items} as="item" key={item}>
						<Row id={item} base={last} peers={items} on:picked={got}/>
					</for>
				</column>
				<else><text>closed</text></else>
			</if>
			<text>{last}/{twice}</text>
		</column>
	}
}
"#;

const BUTTONS: [&str; 9] = [
    "flip",
    "push",
    "insert",
    "dropFirst",
    "dropLast",
    "rotate",
    "swap",
    "again",
    "crash",
];

/// One expected element: depth, text and what a user can do with it.
type Shown = (usize, Option<String>, Option<Action>);

#[derive(Clone, Copy)]
enum Action {
    Button(usize),
    Input,
    Pick(u64),
    Quiet(u64),
}

#[derive(Clone, Copy, PartialEq)]
enum Job {
    MainTimer,
    RowTimer(u64),
    Picked(u64, i64),
}

#[derive(Clone)]
struct Row {
    id: i64,
    /// Tells one instance from a later one with the same key.
    serial: u64,
    hits: i64,
}

#[derive(Clone)]
struct State {
    items: Vec<i64>,
    next: i64,
    last: i64,
    open: bool,
    name: String,
    rows: Vec<Row>,
    serials: u64,
}

impl State {
    fn new() -> State {
        let mut state = State {
            items: vec![1, 2, 3],
            next: 10,
            last: 0,
            open: true,
            name: String::new(),
            rows: vec![],
            serials: 0,
        };
        state.reconcile();
        state
    }

    /// Creates and removes row instances; a kept key keeps its instance.
    fn reconcile(&mut self) {
        let shown: &[i64] = if self.open { &self.items } else { &[] };
        let mut rows = vec![];
        for &id in shown {
            match self.rows.iter().find(|row| row.id == id) {
                Some(row) => rows.push(row.clone()),
                None => {
                    self.serials += 1;
                    rows.push(Row {
                        id,
                        serial: self.serials,
                        hits: self.last + 100,
                    });
                }
            }
        }
        self.rows = rows;
    }

    /// The expected elements in document order: depth, text and what a user can do.
    fn render(&self) -> Result<Vec<Shown>, ()> {
        let text = |s: String| Some(s);
        let mut out = vec![(0, None, None)];
        for (i, label) in BUTTONS.iter().enumerate() {
            out.push((1, text((*label).into()), Some(Action::Button(i))));
        }
        out.push((1, text(self.name.clone()), Some(Action::Input)));
        out.push((1, text(format!("hello {}", self.name)), None));
        if self.open {
            // Two equal keys in one list are an error.
            if (0..self.items.len()).any(|i| self.items[..i].contains(&self.items[i])) {
                return Err(());
            }
            out.push((1, None, None));
            for row in &self.rows {
                out.push((2, None, None));
                out.push((
                    3,
                    text(format!("{}:{}:{}", row.id, row.hits, self.last)),
                    None,
                ));
                out.push((3, text("pick".into()), Some(Action::Pick(row.serial))));
                out.push((3, text("quiet".into()), Some(Action::Quiet(row.serial))));
                let parity = if row.hits % 2 == 0 { "even" } else { "odd" };
                out.push((3, text(parity.into()), None));
                if row.hits % 3 == 0 {
                    out.push((3, None, None));
                    for peer in &self.items {
                        out.push((4, text(format!("{}-{peer}", row.id)), None));
                    }
                }
            }
        } else {
            out.push((1, text("closed".into()), None));
        }
        out.push((1, text(format!("{}/{}", self.last, self.last * 2)), None));
        Ok(out)
    }

    fn press(&mut self, button: usize) -> Result<(), ()> {
        let n = self.items.len();
        match BUTTONS[button] {
            "flip" => self.open = !self.open,
            "push" | "insert" if n < 6 => {
                let at = if BUTTONS[button] == "push" { n } else { n / 2 };
                self.items.insert(at, self.next);
                self.next += 1;
            }
            "dropFirst" if n > 0 => {
                self.items.remove(0);
            }
            "dropLast" if n > 0 => {
                self.items.pop();
            }
            "rotate" if n > 1 => self.items.rotate_left(1),
            "swap" if n > 1 => self.items.swap(0, n - 1),
            "again" if n < 6 => self.items.push(1),
            "crash" => return Err(()),
            _ => {}
        }
        Ok(())
    }

    /// Applies a change and renders it; an error leaves the state as it was.
    fn turn(&mut self, change: impl FnOnce(&mut State) -> Result<(), ()>) -> Result<(), ()> {
        let mut next = self.clone();
        change(&mut next)?;
        next.reconcile();
        next.render()?;
        *self = next;
        Ok(())
    }

    fn row(&mut self, serial: u64) -> Option<&mut Row> {
        self.rows.iter_mut().find(|row| row.serial == serial)
    }
}

struct Element {
    parent: Option<u16>,
    text: Option<String>,
    event: Option<Id>,
}

/// What a renderer would show after all patches.
#[derive(Default)]
struct Shadow {
    generation: u64,
    order: Vec<u16>,
    elements: BTreeMap<u16, Element>,
}

impl Shadow {
    fn apply(&mut self, batch: Batch) -> Result<(), String> {
        self.generation = batch.generation;
        for patch in batch.patches {
            let what = format!("{patch:?}");
            let bad = |why: &str| format!("{why}: {what}");
            match patch {
                Patch::Clear => {
                    self.order.clear();
                    self.elements.clear();
                }
                Patch::Create { node, parent, .. } => {
                    if parent.is_some_and(|p| !self.elements.contains_key(&p)) {
                        return Err(bad("parent is missing"));
                    }
                    let element = Element {
                        parent,
                        text: None,
                        event: None,
                    };
                    if self.elements.insert(node, element).is_some() {
                        return Err(bad("node exists"));
                    }
                    self.order.push(node);
                }
                Patch::Set { node, value, .. } => {
                    let Value::String(text) = value else {
                        return Err(bad("not a string"));
                    };
                    let element = self.elements.get_mut(&node).ok_or_else(|| bad("no node"))?;
                    element.text = Some(text.to_string());
                }
                Patch::Listen { node, event } => {
                    let element = self.elements.get_mut(&node).ok_or_else(|| bad("no node"))?;
                    if element.event.replace(event).is_some() {
                        return Err(bad("second listener"));
                    }
                }
                Patch::Unlisten { node, event } => {
                    let element = self.elements.get_mut(&node).ok_or_else(|| bad("no node"))?;
                    if element.event.take() != Some(event) {
                        return Err(bad("unknown listener"));
                    }
                }
                Patch::Remove { node } => {
                    if self.elements.values().any(|e| e.parent == Some(node)) {
                        return Err(bad("children are left"));
                    }
                    self.elements.remove(&node).ok_or_else(|| bad("no node"))?;
                    self.order.retain(|&n| n != node);
                }
                Patch::Move { node, index } => {
                    let from = self
                        .order
                        .iter()
                        .position(|&n| n == node)
                        .ok_or_else(|| bad("no node"))?;
                    self.order.remove(from);
                    if usize::from(index) > self.order.len() {
                        return Err(bad("index out of range"));
                    }
                    self.order.insert(usize::from(index), node);
                }
            }
        }
        Ok(())
    }

    /// Compares with the expected tree; parents must come before their children.
    fn matches(&self, expected: &[Shown]) -> Result<(), String> {
        let mut ancestors: Vec<u16> = vec![];
        let mut shown = vec![];
        for &node in &self.order {
            let element = &self.elements[&node];
            match element.parent {
                None => ancestors.clear(),
                Some(parent) => {
                    while ancestors.last().is_some_and(|&a| a != parent) {
                        ancestors.pop();
                    }
                    if ancestors.is_empty() {
                        return Err(format!("node {node} is not below its parent"));
                    }
                }
            }
            shown.push((
                ancestors.len(),
                element.text.clone(),
                element.event.is_some(),
            ));
            ancestors.push(node);
        }
        let wanted: Vec<_> = expected
            .iter()
            .map(|(depth, text, action)| (*depth, text.clone(), action.is_some()))
            .collect();
        if shown != wanted {
            let at = (0..shown.len().max(wanted.len()))
                .find(|&i| shown.get(i) != wanted.get(i))
                .unwrap_or(0);
            return Err(format!(
                "tree differs at element {at}: VM {:?}, reference {:?}",
                shown.get(at),
                wanted.get(at)
            ));
        }
        Ok(())
    }
}

pub(super) fn case(seed: u64) -> Result<bool, String> {
    let mut rng = Rng(seed ^ 0xc0a1);
    let fail = |message: String| format!("{message}\n{SOURCE}");
    // One program for all cases: only the actions differ.
    static BYTES: std::sync::OnceLock<Result<Vec<u8>, String>> = std::sync::OnceLock::new();
    let bytes = BYTES
        .get_or_init(|| valid_as(SOURCE, Language::Sharp))
        .clone()
        .map_err(fail)?;
    let registry = components_registry().map_err(fail)?;
    let program = linker::Program::link_with_registry(&bytes, &[], &registry).map_err(fail)?;
    let host = HostCapabilities {
        ui_enabled: true,
        ..HostCapabilities::default()
    };
    let mut vm = Vm::new_with_capabilities(program, Limits::default(), host).map_err(fail)?;
    vm.mount().map_err(fail)?;
    let mut shadow = Shadow::default();
    shadow.apply(vm.take_patches()).map_err(fail)?;
    let mut state = State::new();
    let mut queue: Vec<Job> = vec![];
    let mut trace = String::new();
    for number in 0..60 {
        let expected = state.render().map_err(|()| "reference cannot render")?;
        shadow
            .matches(&expected)
            .map_err(|e| fail(format!("{e}\n{trace}")))?;
        let actions: Vec<usize> = (0..expected.len())
            .filter(|&i| expected[i].2.is_some())
            .collect();
        let step: Result<(), String> = match rng.below(16) {
            0..=8 => {
                // Rows get more clicks than their share of the elements.
                let rows: Vec<usize> = actions
                    .iter()
                    .copied()
                    .filter(|&i| matches!(expected[i].2, Some(Action::Pick(_) | Action::Quiet(_))))
                    .collect();
                let at = if !rows.is_empty() && rng.chance(40) {
                    rng.pick(&rows)
                } else {
                    rng.pick(&actions)
                };
                let node = shadow.order[at];
                let event = shadow.elements[&node].event.ok_or("no listener")?;
                let mut arguments = vec![];
                let outcome = match expected[at].2 {
                    Some(Action::Button(button)) => {
                        trace.push_str(&format!("{number}: press {}\n", BUTTONS[button]));
                        state.turn(|s| s.press(button))
                    }
                    Some(Action::Input) => {
                        let name = rng.pick(&STRINGS);
                        trace.push_str(&format!("{number}: type {name:?}\n"));
                        arguments.push(Value::text(name)?);
                        state.turn(|s| {
                            s.name = name.into();
                            Ok(())
                        })
                    }
                    Some(Action::Pick(serial)) => {
                        trace.push_str(&format!("{number}: pick in element {at}\n"));
                        let outcome = state.turn(|s| {
                            s.row(serial).ok_or(())?.hits += 1;
                            Ok(())
                        });
                        if let Some(row) = state.row(serial) {
                            queue.push(Job::Picked(serial, row.hits));
                        }
                        outcome
                    }
                    Some(Action::Quiet(serial)) => {
                        trace.push_str(&format!("{number}: quiet in element {at}\n"));
                        state.turn(|s| {
                            s.row(serial).ok_or(())?.hits += 10;
                            Ok(())
                        })
                    }
                    None => return Err("chose an element without an action".into()),
                };
                match (
                    vm.dispatch(shadow.generation, node, event, &arguments),
                    outcome,
                ) {
                    (Ok(_), Ok(())) | (Err(_), Err(())) => Ok(()),
                    (actual, expected) => {
                        Err(format!("dispatch gives {actual:?}, reference {expected:?}"))
                    }
                }
            }
            9 => {
                trace.push_str(&format!("{number}: advance\n"));
                let timers = std::iter::once(Job::MainTimer)
                    .chain(state.rows.iter().map(|row| Job::RowTimer(row.serial)));
                for job in timers {
                    if !queue.contains(&job) {
                        queue.push(job);
                    }
                }
                vm.advance_time(10)
            }
            10..=12 => {
                trace.push_str(&format!("{number}: deliver\n"));
                // The effects of the queued jobs do not depend on their order.
                let mut at = 0;
                while at < queue.len() {
                    match queue[at] {
                        Job::MainTimer => state.last = (state.last + 1) % 1000,
                        Job::RowTimer(serial) => {
                            if let Some(row) = state.row(serial) {
                                row.hits += 1;
                                queue.push(Job::Picked(serial, 1));
                            }
                        }
                        Job::Picked(serial, value) => {
                            if state.row(serial).is_some() {
                                state.last = (state.last + value) % 1000;
                            }
                        }
                    }
                    at += 1;
                }
                queue.clear();
                let mut result = Ok(());
                loop {
                    match vm.poll() {
                        Ok(None) => break,
                        Ok(Some(_)) => shadow.apply(vm.take_patches())?,
                        Err(e) => {
                            result = Err(e);
                            break;
                        }
                    }
                }
                result
            }
            13 if shadow.generation > 1 && !actions.is_empty() => {
                // A click on a picture of the past is refused.
                trace.push_str(&format!("{number}: stale click\n"));
                let node = shadow.order[actions[0]];
                let event = shadow.elements[&node].event.ok_or("no listener")?;
                match vm.dispatch(shadow.generation - 1, node, event, &[]) {
                    Err(_) => Ok(()),
                    Ok(other) => Err(format!("a stale click was accepted: {other:?}")),
                }
            }
            14 if rng.chance(30) => {
                trace.push_str(&format!("{number}: unmount and mount\n"));
                vm.unmount()?;
                shadow.apply(vm.take_patches())?;
                if !shadow.order.is_empty() {
                    return Err(fail(format!("elements survive unmount\n{trace}")));
                }
                queue.clear();
                if vm.poll() != Ok(None) {
                    return Err(fail(format!("work survives unmount\n{trace}")));
                }
                // `Main` keeps its state; the rows are new instances.
                state.rows.clear();
                state.reconcile();
                vm.mount()
            }
            _ => Ok(()),
        };
        step.map_err(|e| fail(format!("{e}\n{trace}")))?;
        shadow
            .apply(vm.take_patches())
            .map_err(|e| fail(format!("{e}\n{trace}")))?;
    }
    Ok(false)
}
