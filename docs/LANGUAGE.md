# The Nexa language

This describes what `nexac` accepts.

- [Source files](#source-files) · [Comments](#comments) · [Imports](#imports)
- [Types](#types) · [Literals and operators](#literals-and-operators)
- [Declarations](#declarations) · [Variables](#variables) · [Statements](#statements)
- [Functions](#functions) · [Methods](#methods) · [Errors and optionals](#errors-and-optionals)
- [Collections](#collections) · [Enums](#enums) · [Generics](#generics) · [Interfaces](#interfaces)
- [Events](#events) · [Asynchronous code, tasks and timers](#asynchronous-code-tasks-and-timers)
- [Directives](#directives) · [Libraries loaded while running](#libraries-loaded-while-running) · [System functions](#system-functions)
- [Not in this language](#not-in-this-language) · [Limits](#limits)

UI syntax is in [UI.md](UI.md), standard packages in [STDLIB.md](STDLIB.md),
NexaAssembly in [ASSEMBLY.md](ASSEMBLY.md).

## Source files

| Extension | Language | Entry point | UI |
|---|---|---|---|
| `.nxpp` | NX++ | `fn Main()`, no parameters, no result | not allowed |
| `.nxsh` | NX# | `component Main()` | components and views |
| `.nxasm` | NexaAssembly | `fn Main() -> void` | none |

One module is compiled from one or more files of one language. All its files share
one set of names. An NX++ module can only depend on NX++ libraries.

The compiler only accepts `.nxpp` and `.nxsh` files in the layout that
`nexac fmt` produces: indentation with tabs, `case` bodies at the depth of their
`case`, and the token spacing shown here.

## Comments

In NX# and NX++ the only comment form is `/** ... **/`. `//` and `/* */` are errors,
and `nexac fmt` refuses such a file without changing it. NexaAssembly differs, see
[ASSEMBLY.md](ASSEMBLY.md).

```nexa
/** One line. **/

/**
	Several lines.
**/
fn Main() {
}
```

## Imports

```nexa
@use(
	text,
	strings,
	std::encoding,
)

fn Main() {
	text::PrintLine(strings::ToUpper("ok"));
}
```

| Form | Imports |
|---|---|
| `@use name` | The standard package `name`, else a host interface such as `text` or a library of that name. |
| `@use a::b` | The library `a/b`. |
| `@use std::crypto::hash` | A nested standard package. The alias is `hash`. |
| `@use alias "a/b"` | A library or package under a chosen alias. |

Calls are written `alias::Name(...)`. `::` always means the import, even when a
variable has the same name. The exception is `json::Encode` and `json::Decode`: if
a value is named like the alias, they are rejected with `standard import shadowed`.

## Types

| Type | Values | Value when declared without one |
|---|---|---|
| `int` | 64-bit signed integer | `0` |
| `byte` | 0 to 255 | `0` |
| `float64` | 64-bit binary float | `0` |
| `float8`, `float16`, `float32`, `float128`, `float256`, `float512` | Binary floats of that width | `0` |
| `bool` | `true`, `false` | `false` |
| `string` | UTF-8 text | `""` |
| `error` | An error message or `nil` | `nil` |
| `T[]` | Slice of `T` | empty |
| `T[n]` | Array of exactly `n` values | `n` default values |
| `map[K, V]` | Map with keys `int`, `byte`, `bool` or `string` | empty |
| `?T` | Optional `T` | empty |
| `(A, B)` | Tuple | |
| `struct`, `enum`, `interface` | Declared types | |
| `HostSubscription`, `NsiSubscription` | Returned by event subscriptions; need an initial value | |
| `tcp::Connection`, `udp::Socket`, `tls::Connection`, `websocket::Connection`, `ssh::Connection`, `ssh::Channel`, `webrtc::PeerConnection`, `webrtc::DataChannel` | Network handles | |
| `process::Process` | A started program, see [STDLIB.md](STDLIB.md#process-starting-programs) | |

**All values are copied.** Assigning a slice, map or struct, or passing it to a
function, gives the receiver its own value. A function that changes a parameter
does not change the caller's variable. To keep a change, return the new value.
(Methods on local struct variables and struct events are described below.)

A struct cannot contain itself.

## Literals and operators

```nexa
fn Main() {
	int a = 42;
	float64 b = 1.5e3;
	bool c = true;
	string d = "tab\t quote\" backslash\\ newline\n";
	error e = nil;
}
```

String escapes are `\n`, `\r`, `\t`, `\\` and `\"`. Integer literals are decimal.
An integer literal can be used where `byte` or a float is expected.

Operators, from weakest to strongest binding:

| Operators | Operands |
|---|---|
| `\|\|` | `bool`, second side only evaluated if needed |
| `&&` | `bool`, second side only evaluated if needed |
| `==` `!=` | two values of the same type |
| `<` `<=` `>` `>=` | two numbers of the same type |
| `+` `-` | numbers of the same type |
| `*` `/` `%` | numbers of the same type |
| `-` `!` (one operand) | number, `bool` |

Text is not joined with `+`: use `strings::Join(string[]{a, b}, "")`. There are no
bit operators (the `binary` [package](STDLIB.md) has functions for them)
and no operators that assign, such as `+=`. `x++` and `x--` are statements for a
variable of any number type.

Integer overflow, division by zero and a float result that is not finite stop the
execution with an error.

### Conversions

Numbers convert with the type name: `int(b)`, `float64(n)`, `byte(n)`,
`float32(x)`. A conversion that does not fit stops with an error; a float becomes an
integer by cutting off the fraction. Text is converted with the `convert` package.

## Declarations

A file contains imports, constants, module state, types, events, functions and, in
NX#, components.

```nexa
const int Answer = 6 * 7;
state int visits = 0;

enum Color: byte {
	Red,
	Green = 5,
}

struct Point {
	int x;
	int y;
}

export fn Visit() int {
	visits++;
	return visits;
}

fn Main() {
}
```

### Constants

`const T name = expression;` needs a type. The expression may use literals,
operators, earlier constants, enum members and value construction. It is computed
while compiling. Constants can also be declared inside a function.

### Module state

| Keyword | Meaning |
|---|---|
| `state` | State of the module, kept between calls. |
| `store` | State shared by the application. Not allowed in libraries. |
| `persist` | Like `store`, and included in the snapshot a host can save and restore. Not allowed in libraries. |

The initial value must be a constant expression.

### export

`export` makes a function, struct, enum, interface, component or event visible to
programs that link the library, and functions of an application callable by the
host.

### Versions of exports

A library publishes each export as `Name@MAJOR.MINOR`. Without anything else, that
is its own name at version 1.0. A `[version ...]` line directly above the
declaration chooses another version, and also another public name:

```nexa
[version Add@1.0]
export fn AddV1(int a, int b) int {
	return a + b;
}

[version Add@2.0 default]
export fn AddV2(int a, int b, int c) int {
	return a + b + c;
}

[version 2.0]
export fn Sub(int a, int b) int {
	return a - b;
}
```

The library offers `Add@1.0`, `Add@2.0` and `Sub@2.0`. A program compiled against it
calls `math::Add(1, 2, 3)` and gets the version marked `default`. A program compiled
against an older file that had only `Add@1.0` keeps calling `Add@1.0`, so it still
works with the new file. A [library loaded while running](#libraries-loaded-while-running)
names the version it wants, such as `Add@1.0 (int, int) -> int = ADD`.

- `[version MAJOR.MINOR]` keeps the name of the declaration;
  `[version Name@MAJOR.MINOR]` publishes it under `Name`.
- With several versions of one public name, exactly one has `default`. With a single
  version, it is the default anyway.
- Each version of a name exists once. A name cannot be published with a
  `[version]` line and also by a declaration without one.
- The line stands directly above an exported `fn`, `struct`, `enum`, `interface` or
  `component` of a library; anywhere else it is an error. It does not apply to
  methods and events.
- `[variants Type ...]` above an exported interface lists the structs it accepts
  from programs, for an interface with versions (see [Interfaces](#interfaces)).

## Variables

```nexa
fn Pair() (int, int) {
	return 1, 2;
}

fn Main() {
	int a = 1;
	int b;
	int c, int d = Pair();
	a, b = b, a;
	c, d = Pair();
	a++;
	b--;
}
```

A variable may not have the name of another variable, constant or module state that
is visible at that point. A variable is visible to the end of its block.

## Statements

```nexa
fn Release() {
}

fn Main() {
	defer Release();

	int total = 0;
	if total == 0 {
		total = 1;
	} else if total < 10 {
		total = 2;
	} else {
		total = 3;
	}

	/** Three-part loop. Each part may be empty. **/
	for int i = 0; i < 10; i++ {
		if i == 2 {
			continue;
		}
		total = total + i;
	}

	/** Condition loop. **/
	for total > 30 {
		total--;
	}

	/** Endless loop. **/
	for {
		break;
	}

	for string key, int value = range map[string, int]{"a": 1} {
		total = total + value;
	}

	switch total {
		case 1, 2:
		total = 0;
		default:
		total = 1;
	}
}
```

| Statement | Rules |
|---|---|
| `if` / `else` | The condition is `bool`, without parentheses. `else if` adds further conditions; the first one that is true decides. `elseif` means the same; `nexac fmt` writes it as `else if`. |
| `for T i, U v = range x` | `x` is a slice, array or map. With one variable you get the index or key. `_` discards a name. The variables may not shadow other names. |
| `break` | Leaves the innermost loop or `switch`. |
| `continue` | Next round of the innermost loop. |
| `switch` | Compares one value with each `case` label of the same type. A case does not fall through. `default` comes last. |
| `return` | Required on every path of a function with a result. Code after it is an error. |
| `defer f(x);` | Calls a synchronous Nexa function or method without result when the current function ends. |

## Functions

```nexa
fn Divide(int a, int b) (int, error) {
	if b == 0 {
		return 0, error("division by zero");
	}
	return a / b, nil;
}

fn Main() {
	int q, error err = Divide(7, 0);
	if err != nil {
		string why = errorMessage(err);
	}
}
```

Parameters are written `type name`. The result type follows the parameter list;
several results are a tuple. Recursion is allowed up to the call depth limit of the
VM. Functions cannot be overloaded.

A function itself is not a value: there are no function variables or closures in
NX# and NX++. Function references exist in [NexaAssembly](ASSEMBLY.md).

## Methods

```nexa
struct Meter {
	int count;
}

fn Meter::Read(self) int {
	return self.count;
}

fn Meter::Add(self, int n) int {
	return self.count + n;
}

fn Main() {
	Meter m = Meter{count: 1};
	int n = m.Read() + m.Add(2);
}
```

The first parameter of a method is `self`. A struct literal names all fields:
`Meter{count: 1}`. The positional form `Meter(1)` takes them in declaration order.
Fields are read and written with `.`: `m.count = 2;`.

A method gets a copy of the struct: writing to `self` does not change the
caller's variable, so return the new value. The exception is a method that raises
or handles an [event of `self`](#events-of-a-struct-value). It works on the
caller's variable itself, so its writes stay. Such a method can be called on a
local variable or on a field of one, not on module state or on an element of a
slice, array or map.

## Errors and optionals

| Function | Result |
|---|---|
| `error("text")` | A new error. |
| `errorMessage(e)` | Its text. |
| `some(v)` | An optional holding `v`. |
| `none(T)` | An empty `?T`. |
| `isSome(o)` | Whether it holds a value. |
| `unwrap(o)` | The value; stops with an error if empty. |
| `unwrapOr(o, fallback)` | The value or the fallback. |

```nexa
fn Main() {
	?int maybe = some(3);
	?int nothing = none(int);
	int n = 0;
	if isSome(maybe) {
		n = unwrap(maybe) + unwrapOr(nothing, 10);
	}
}
```

## Collections

```nexa
fn Main() {
	int[] values = int[]{1, 2, 3};
	int[2] pair = int[2]{4, 5};
	byte[] empty = byte[]{};
	map[string, int] ages = map[string, int]{"a": 1};

	int first = values[0];
	int[] tail = values[1:];
	int[] head = values[: 2];
	int[] middle = slice(values, 1, 2);

	values[0] = 10;
	values = append(values, 4);
	values = append(values, tail...);
	values = set(values, 1, 20);

	ages["b"] = 2;
	?int age = ages["b"];
	ages = remove(ages, "a");

	int n = len(values) + len(ages);
}
```

| Operation | Slice | Array | Map |
|---|---|---|---|
| `x[i]` | value | value | `?V`, empty if the key is missing |
| `x[i] = v` | yes | yes | yes |
| `set(x, k, v)` returns a changed copy | yes | yes | yes |
| `append(x, v)`, `append(x, other...)` | yes | no | no |
| `x[a:b]`, `x[a:]`, `x[: b]`, `slice(x, a, b)` returns a slice | yes | yes | no |
| `remove(x, k)` returns a copy without the key | no | no | yes |
| `len(x)` | yes | yes | yes |

An index outside the range stops with an error.

In `x[i] = v`, `x[i][j] = v`, `x = append(x, v)` and `x[i] = append(x[i], v)`
the indices and `v` are evaluated first, from left to right, and then the
variable `x` is changed. The VM changes the collection in place, without
copying it, as long as no other value holds it; after `y = x` the first change
copies it, so `y` keeps its values. `append` grows a slice with room to spare,
so adding to the end in a loop takes time in proportion to the number of
values. A map finds its keys by binary search.

## Enums

```nexa
enum Color: byte {
	Red,
	Green = 5,
	Blue,
}

fn Main() {
	Color c = Color::Green;
	int n = int(c);
	Color d = Color(n);
}
```

The base is `int` (default, also written `int64`) or `byte` (`uint8`). Without `=`
a member is one more than the previous one, starting at 0. Converting a number that
is not a member stops with an error.

## Generics

```nexa
struct Box[T any] {
	T value;
}

fn Add[T numeric](T a, T b) T {
	return a + b;
}

fn Main() {
	int sum = Add[int](1, 2);
	Box[string] b = Box[string]{value: "x"};
}
```

| Constraint | Allows |
|---|---|
| `any` or none | Every type. |
| `numeric` | Number types. |
| `comparable` | Types usable as map keys: `int`, `byte`, `bool`, `string`. |
| interface name | Structs that have its methods. |

- Type arguments are always written out; they are not inferred.
- A generic function must not call itself with ever larger types, such as `F[T[]]`
  inside `F[T]`. The compiler reports this.
- A value of a generic struct names all fields, `Box[string]{value: "x"}`, or takes
  them in declaration order, `Box[string]("x")` or `Box[string]{"x"}`.
- A generic struct from a library takes the same forms with its alias:
  `lib::Box[string]{value: "x"}`.
- Functions and structs can be generic. Interfaces cannot, and a method has no type
  parameters of its own.
- A library publishes generic functions per type with
  `export specialize Add[int];`.

## Interfaces

```nexa
interface Reading {
	Read() int;
}

struct Meter {
	int count;
}

fn Meter::Read(self) int {
	return self.count;
}

fn Show(Reading r) int {
	return r.Read();
}

fn ReadAll[T Reading](T value) int {
	return value.Read();
}

fn Main() {
	Reading r = Reading(Meter(20));
	int n = Show(r) + ReadAll[Meter](Meter(2));
}
```

A struct becomes an interface value by explicit conversion, `Reading(m)`. The set of
structs an exported interface accepts can be fixed with a
[`[variants ...]` line](#versions-of-exports) above it.

## Events

### Module events

```nexa
@use text

event Saved(string name);

onevent Saved(string name) {
	text::PrintLine(name);
}

fn Main() {
	emit Saved("draft");
}
```

`event Name(T a);` declares, `emit Name(value);` raises and
`onevent Name(T a) { }` handles an event. A declaration with a handler alone is
enough. `async onevent` handles it asynchronously. A library exports an event with
`export event`; a program handles it with `onevent alias::Name(T a) { }`.

### Events of a struct value

A struct can declare events. Each local variable of that struct has its own
handlers, and copies do not inherit them.

```nexa
state int seen = 0;

struct Connection {
	int value;
	event Changed(int value);
}

fn Connection::Notify(self, int value) {
	self.value = value;
	emit self.Changed(self.value);
}

fn Main() {
	Connection a;
	onevent a.Changed(int value) {
		seen = value;
	}
	a.Notify(5);
}
```

A struct event declared with `export event` can be handled by programs that use the
library.

## Asynchronous code, tasks and timers

```nexa
state int result = 0;

fn Main() {
}

export async fn Refresh() {
	result = await Load();
}

async fn Load() int {
	return 1;
}
```

- `async fn` declares an asynchronous function. Calling it needs `await`.
- Inside an `async` function, host calls and network calls also need `await`.
- A synchronous function cannot use `await`. Asynchronous work therefore starts
  from event handlers, timers, UI handlers or an exported function the host calls.
- `await` itself does not start anything in parallel; it waits for the result.

### Timers and cancelling (NX# only)

| Function | Meaning |
|---|---|
| `scheduleTimer(handler, ms, repeat)` | Run the `async` function `handler` after `ms` milliseconds, once or repeatedly. It takes no parameters and returns nothing. |
| `cancelTimer(handler)` | Stop that timer. |
| `cancelTask(handler)` | Cancel the running task of that `async` function. |

The handler must be declared at the same level as the caller: both at module level,
or both in the same component. Lifecycle hooks such as `on mount` cannot call these.

```nexa
async fn Tick() {
}

export fn Start() {
	scheduleTimer(Tick, 1000, true);
}

export fn Stop() {
	cancelTimer(Tick);
}

virtual component Main() {
}
```

Components can also declare fixed [timers](UI.md#members):

```nexa
virtual component Main() {
	state int ticks = 0;

	timer every 1000 {
		ticks++;
	}
}
```

Time only advances when the host advances it; in `nxvm console` with `tick MS`.

## Directives

Directives are lines starting with `#`. Most are handled while compiling.

```nexa
#define LEVEL 2

fn Main() {
	int n = 0;
	#if LEVEL == 2
		n = 2;
	#else
		n = 1;
	#end
}
```

| Directive | Effect |
|---|---|
| `#define NAME value`, `#undef NAME` | Compile-time symbol. `-D NAME=VALUE` defines it from the command line. |
| `#if`, `#elif`, `#else`, `#end` | Conditional code. The condition is a constant `bool`; `defined(NAME)` tests a symbol. |
| `#ifdef NAME`, `#ifndef NAME` | Conditional on whether a symbol exists. |
| `#switch value`, `#case value`, `#default`, `#end` | Selection by value. |
| `#assert condition` | Fail if false. |
| `#error "text"`, `#warning "text"`, `#message "text"` | Diagnostics. |
| `#diagnostic push`, `pop`, `warning`, `error`, `ignore` | How `#warning` is treated. |
| `#dynlib ... #end`, `#dynlibl` | Functions of a library the program loads while it runs, see [below](#libraries-loaded-while-running). |
| `#jit ... #end` | Everything in the block becomes machine code, whole functions or statements in a body, see [JIT](TOOLS.md#jit). Code that cannot be translated is a compile error. |
| `#aot` | Accepted and ignored; ordinary bytecode is generated. |

### Embedding files

```text
#embedl string help = "help.txt"
#embedl byte[] icon = "icon.bin"

#embed
	string license = "LICENSE"
	byte[] logo = "logo.bin"
#end
```

Each line becomes a constant with the file's content. The path counts from the
folder of the source file. A `string` file must be UTF-8. A host can also mount the
embedded files with `--share-resources`.

### Inline bytecode

`#opcodel Instruction` inserts one [NexaAssembly](ASSEMBLY.md) instruction into a
function; `#opcode ... #end` inserts several.

### Host declarations

A program says in its source what it needs from the application that runs it. The
declarations go into `#registry ... #end`, or one per `#registryl` line:

```nexa
#registry
	component button(string text, bool disabled) {
		event click();
		slot content;
	}
	function demo::Double(int) -> int
	function demo::Log(string text) -> void
	event demo::Ready(int)
#end

fn Main() {
}
```

| Declaration | Gives the program |
|---|---|
| `component name(type prop, ...) { ... }` | A tag for NX# views. Inside, each `event name(types);` and `slot name;` ends with `;`. |
| `function alias::name(types) -> type` | A function called as `alias::name(...)` after `@use alias`. `void` means no result. |
| `event alias::name(types)` | A host event for `subscribeHost(alias::name, handler)`. |

A parameter name after a type is optional. A declaration grants nothing and
implements nothing: the host has to provide each name when the program is loaded,
see [HOSTING.md](HOSTING.md). A library carries its declarations with it.

### Native service declarations

The same block declares functions and events of a native service module, see
[HOSTING.md](HOSTING.md#native-service-functions).

`#scriptrun`, `#vmrun` and `#anlang` are rejected: this version has no foreign
language integration.

## Libraries loaded while running

A program can load a library (`.nxdynlb`) while it runs, without knowing it when it
is compiled. It declares the functions it wants to use in `#dynlib ... #end`, or one
per `#dynlibl` line, in the style of [native service declarations](#native-service-declarations):

```nexa
#dynlib
	Add@1.0 (int, int) -> int = ADD
	Name () -> string = NAME
#end

fn Main() {
	string lib, error err = LoadLib("libs/math.nxdynlb");
	if err != nil {
		return;
	}
	err = ResolveFromLib(lib, ADD);
	if err != nil {
		return;
	}
	int sum = ADD(2, 3);
}
```

A declaration is `Name@major.minor (types) -> type = ALIAS`. `Name` is the exported
function, `@1.0` its version; without a version the library's default version of
the function is meant. `void` means no result. The alias is called like a function.

| Function | Result | |
|---|---|---|
| `LoadLib(string path)` | `(string, error)` | Loads the library file and the libraries it needs. The result is the library's module path, such as `demo/math`. |
| `ResolveFromLib(string library, ALIAS)` | `error` | Finds the function of `ALIAS` in the loaded library `library`. From then on, `ALIAS(...)` calls it. |

- `LoadLib` reads through the [file system of the VM](HOSTING.md#files), with its
  mode, shares and rights. A library it needs that the program does not have yet is
  read from the folder of the first file: `demo/base` from `libs/demo/base.nxdynlb`
  above.
- A file that is missing, no library, damaged or does not fit is an `error`. Nothing
  of a failed load becomes visible. A file access that the file system refuses is an
  `error` too.
- Loading the same library again gives its module path again; it is not loaded a
  second time and keeps its state. A library the program already has in another
  version is an `error`, and so is a library that needs a library the program
  [contains](COMPILING.md#static-libraries-nxa).
- A loaded library stays until the program ends, also when the code that loaded it
  fails afterwards.
- `ResolveFromLib` gives an `error` if the library is not loaded, has no public
  function of that name and version, or the function has other parameter or result
  types or is `async`.
- Calling an alias before `ResolveFromLib` found its function stops with an error.
- `LoadLib`, `ResolveFromLib` and aliases are not available in views and cannot be
  used with `await` or `defer`.
- With the feature `dynlibs` switched off, the program does not compile, and in the
  VM `LoadLib` gives an `error`.

## Dynamic data

A program can keep a little data in its own file: the dynamic data section. It is
switched on when compiling, with `nexac compile --dynamic-data BYTES` or
`dynamic-data = BYTES` in [nexa.toml](COMPILING.md#projects-with-nexatoml), at most
65536 bytes. A program without it, and every library, has none. The size is part of
the program; only the content can change later.

The content is a set of chunks. A chunk is a `byte[]` with a number from 0 to 65535,
its ID. There are no names.

```nexa
fn Main() {
	if HasChunk(1) {
		byte[] settings, error err = ReadChunk(1);
		if err != nil {
			return;
		}
	}
}
```

| Function | Result | |
|---|---|---|
| `HasChunk(int id)` | `bool` | Whether the chunk exists. `false` for an ID outside 0–65535, without the section, and if the section is damaged. |
| `ReadChunk(int id)` | `(byte[], error)` | The bytes of the chunk. Different errors for an ID outside 0–65535, a missing chunk, a damaged section and a program without the section. |

- Reading works everywhere, also in the browser. Both are not available in views
  and cannot be used with `await` or `defer`.
- The data is read when the program starts. A damaged section does not stop the
  start: `HasChunk` is `false` and `ReadChunk` reports the damage.
- Changing chunks is a service of the host, not of the language, see
  [HOSTING.md](HOSTING.md#dynamic-data). The data goes back into the program file.
- The section is for small settings and states of a program, written by developers
  who know that their program file changes. It is no general storage. Do not put API
  keys, tokens or passwords into it: anyone with the file can read it.
- The size counts the stored form: 10 to 13 bytes for the section, and per chunk 4 to 11
  bytes besides its data (3 bytes of data take 7 bytes).

## System functions

These are available without an import.

| Function | Result | Purpose |
|---|---|---|
| `featureAvailable(id)` | `bool` | Whether the VM has the feature with this number. |
| `vm_feature_available(name)` | `bool` | The same by capability name (`"fs"`, `"network"`, a type name), by module path, or by module path and function name. |
| `nsi_fn_available(alias)` | `bool` | Whether a native service function is present. |
| `feature(id, "hex")` | | Invoke a VM feature with a payload. |
| `restrictFeature(id, TRAP)`, `restrictFeature(id, SKIP)` | | Give up a feature for the rest of the run. |
| `restrictOpcode(tag, TRAP)`, `restrictOpcode(tag, SKIP)` | | Give up an instruction. `TRAP` stops at its next use, `SKIP` ignores it. |
| `LoadLib(path)` | `(string, error)` | Load a library, see [above](#libraries-loaded-while-running). |
| `ResolveFromLib(library, ALIAS)` | `error` | Find a function of a loaded library. |
| `HasChunk(id)` | `bool` | Whether the [dynamic data](#dynamic-data) has the chunk. |
| `ReadChunk(id)` | `(byte[], error)` | Read a chunk of the [dynamic data](#dynamic-data). |
| `subscribeHost(alias::Event, handler)` | `HostSubscription` | Handle a host event. |
| `subscribeNSI(Alias, handler)` | `NsiSubscription` | Handle a native service event. |
| `unsubscribeHost(s)`, `unsubscribeNSI(s)` | | End a subscription. |

A restriction cannot be lifted again.

Questions about the running program and VM are answered by the
[`info` package](STDLIB.md).

## Not in this language

`while`, `+=` and similar, bit operators, function values and closures,
type inference for variables or generic calls, inheritance, function overloading,
`//` and `/* */` comments.

## Limits

Locals, instructions, functions, texts and collections have no fixed maximum. Memory
and the budgets of the host limit them, see [Limits in HOSTING.md](HOSTING.md#limits).

A struct type may expand to at most 1,000,000 parts. Every field is a part, and a
field that holds another struct, array element, tuple or optional adds the parts
of that type.
