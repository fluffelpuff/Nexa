# Components and views (NX#)

An NX# application has a `component Main()`. Main takes no properties, slots or
events, and `fn Main()` is not allowed.

## Where tags come from

A view can use two kinds of tags: components declared in your sources (or exported
by a library), and host components declared in a
[`#registry` block](LANGUAGE.md#host-declarations). Nexa has no built-in widgets; the
application that runs the program draws them. The examples here use
[examples/ui.host.nxsh](../examples/ui.host.nxsh), which declares `column`, `text`,
`button` and `input`:

```bash
nexac compile --out app.nxb Main.nxsh examples/ui.host.nxsh
```

`nxvm ui-preview app.nxb` mounts the view and prints
the UI patches a renderer would receive.

## A component

```nexa
component Main() {
	state int count = 0;
	computed doubled = count * 2;

	fn increment() {
		count++;
	}

	viewnml {
		<column>
			<text>Count: {count}, doubled: {doubled}</text>
			<button on:click={increment}>Add one</button>
		</column>
	}
}
```

A view has exactly one root element.

## Members

| Member | Meaning |
|---|---|
| `state T name = expression;` | Per-instance state. |
| `computed name = expression;` | Derived value. |
| `event name(T a);` | Event the component can `emit`. |
| `slot name;` | Place where the parent can put children. |
| `fn`, `async fn` | Functions of the instance. |
| `timer every 1000 { }`, `timer after 500 { }` | Repeating or one-time timer in milliseconds. The body is asynchronous. |
| `on mount { }`, `unmount`, `suspend`, `resume`, `privacy` | Lifecycle hooks. They are synchronous. |
| `onevent`, `async onevent` | Handler for a module event. |
| `viewnml { }` or `viewnxdart { }` | The view. |

The state of `Main` is module state. It keeps its values across `unmount` and
`mount`, and its initial value must be a literal. Every other component instance
starts again when it is created, and ends when it leaves the view.

Properties are the component's parameters and are read only. Reactive expressions
(`computed`, attribute values, `{...}` in text) cannot call functions or methods.

`virtual component` has no view and no slots. A virtual `Main` gives an application
without a UI.

## Properties, events and slots

```nexa
component Card(string title) {
	event closed(int times);
	slot body;
	state int times = 0;

	fn close() {
		times++;
		emit closed(times);
	}

	viewnml {
		<column>
			<text>{title}</text>
			<slot name="body"/>
			<button on:click={close}>Close</button>
		</column>
	}
}

component Main() {
	state int total = 0;

	fn remember(int times) {
		total = times;
	}

	viewnml {
		<Card title="Notes" on:closed={remember}>
			<text slot="body">Closed {total} times</text>
		</Card>
	}
}
```

## Attributes

| Form | Meaning |
|---|---|
| `name="text"`, `name={expression}` | Property. |
| `on:event={handler}` or `on:event={handler(args)}` | Event handler. `onClick={...}` is the same as `on:click`. |
| `bind:prop={state}` | Two-way binding of a host component property, updated on `change`. |
| `bind:prop:event={state}` | The same, updated on another event. |
| `slot="name"` | Which slot of the parent receives this element. |
| `sensitive` | Marks content the host should protect in privacy mode. |

```nexa
component Main() {
	state string name = "";

	viewnml {
		<column>
			<input bind:value={name}/>
			<text sensitive>{name}</text>
		</column>
	}
}
```

## Conditions and lists

```nexa
component Main() {
	state bool open = true;
	state int[] items = int[]{1, 2, 3};

	fn toggle() {
		open = !open;
	}

	viewnml {
		<column>
			<button on:click={toggle}>Toggle</button>
			<if when={open}>
				<column>
					<for each={items} as="item" key={item}>
						<text>{item}</text>
					</for>
				</column>
				<else><text>Closed</text></else>
			</if>
		</column>
	}
}
```

`<else>` is the last child of `<if>`. `<for>` needs `each`, `as` and `key`; the key
is `int`, `byte`, `bool` or `string`.

## The Dart-like form

`viewnxdart` describes the same tree with calls:

```nexa
component Main() {
	state int count = 0;

	fn increment() {
		count++;
	}

	viewnxdart {
		column(children: [
				text(text: "Counter"),
				button(text: "Add one", onClick: increment),
		]);
	}
}
```

## Rules for tags and properties

- A component you declare needs all of its properties at every use.
- Children without `slot="..."` go into the slot named `content`, or else the first
  slot.
- A host component may be written with a capital letter; `<Button>` finds `button`.
- `bind:` works on host components only, and the event must carry exactly one value
  of the property's type.
- A component from a library is written with its alias, `<widgets::Card/>`.
- In `viewnxdart`, `If`, `Else`, `For` and `Slot` are calls like any component,
  `slot:`, `sensitive:`, `child:` and `children:` are arguments, and a `bind`
  argument is written `bindValue:`.

## Seeing the result

| Way | Command |
|---|---|
| Print the UI patches | `nxvm ui-preview app.nxb` |
| Print the patches after an event | the same with `--event NODE:EVENT_ID` |
| In the browser | the [Web SDK](../sdk/web/README.md) with your own renderer |
| A native window | `nxvm run` with a [display library](TOOLS.md#display-library-for-nx-windows) |

The repository has no renderer of its own.

## Examples

All are built with `bash examples/build.sh PATH_TO_NEXAC OUTPUT_FOLDER [NAME]`.

| Name | Shows |
|---|---|
| `dashboard` | Components, shared state |
| `json-editor` | Two source files, JSON |
| `library-app` | Components from a library |
| `generic-library` | Generic functions from a library |
| `windows` | Timers, lifecycle hooks, `store` |
| `event-arguments`, `conditional-events` | Event handlers |
| `task-cancel` | Cancelling asynchronous tasks |

## Persistent and shared state

`store` state is shared by all components of the application. `persist` state is
also included in the snapshot the host can save and restore.
