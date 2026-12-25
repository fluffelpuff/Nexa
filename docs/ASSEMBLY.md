# NexaAssembly

`.nxasm` files describe bytecode directly. They are compiled like other sources, pass
the same verifier, and cannot be mixed with `.nxpp` or `.nxsh` files in one module.

**Comments start with `//`.** The `/** ... **/` comments of NX# and NX++ are not
recognised here.

```nxasm
// An application needs fn Main() -> void.
struct Point {
	x int;
	y int;
}

fn Main() -> void {
	Return;
}

export fn Calculate() -> int {
	Const 20;
	Const 22;
	Add int;
	Return;
}

export fn First() -> int locals(Point) {
	Const 3;
	Const 4;
	Make Point, 2;
	StoreLocal 0;
	LoadLocal 0;
	Field 0;
	Return;
}

export fn CountDown(int) -> int {
	LoopEnter;
	LoadLocal 0;
	Const 0;
	Le int;
	Not;
	JumpFalse 11;
	LoadLocal 0;
	Const 1;
	Sub int;
	StoreLocal 0;
	LoopBack 0;
	LoadLocal 0;
	Return;
}

export fn Upper(string) -> string {
	LoadLocal 0;
	CallImport "std/strings", ToUpper;
	Return;
}
```

## Module level

Each file declares its types, imports, contexts, stacks and native services first,
then its module state and functions.

| Declaration | Form |
|---|---|
| Module state | `state name = literal;` or `state name type = expression;`, numbered from 0 for `LoadState` |
| Record type | `type Name struct { field type; }` |
| Function | `[export] [async] fn Name(types) -> type\|void [locals(types)] { instructions }` |
| Struct | `struct Name { field type; }`, generic as `struct Name[T any] { }` |
| Enum | `enum Name: int { A, B = 3, }` |
| Type import | `import alias "library/path";` |
| Data context | `context Name { slot name type public\|private public\|private; member public\|private function; }` |
| Virtual stack | `vstack Name { entry function; member public\|private function; }` |
| Native services | `registry { 0x1:0x2 Name@1.0 (types) -> type = ALIAS }` |

A context member function takes the context as its first argument. A function
belongs to at most one context or virtual stack, is listed there once and is not
exported. `Name@1.0` gives a context, stack or native service a version.

In a library, a `[version ...]` line directly above an exported function sets its
public name and version, as in [NX++](LANGUAGE.md#versions-of-exports):

```
[version 1.0]
export fn Add(int, int) -> int { LoadLocal 0; LoadLocal 1; Add int; Return; }
[version Add@2.0 default]
export fn AddV2(int, int) -> int { LoadLocal 0; LoadLocal 1; Add int; Return; }
```

Only functions take such a line here; `[variants ...]` does not exist in NexaAssembly.

Arguments are the first locals. Every instruction ends with `;`. Jump targets are
instruction numbers, counted from 0. A backward jump is only possible with
`LoopBack` to a `LoopEnter`.

## Instructions

| Group | Instructions |
|---|---|
| Stack and variables | `Const value`, `Pop`, `LoadLocal n`, `StoreLocal n`, `LoadState n`, `StoreState n` |
| Arithmetic and logic | `Add`, `Sub`, `Mul`, `Div`, `Rem`, `Neg`, `Eq`, `Lt`, `Le` (each with a type), `Not`, `And`, `Or` |
| Control | `Jump n`, `JumpFalse n`, `JumpFalseBlock n, n`, `LoopEnter`, `LoopBack n`, `Return` |
| Calls | `Call`, `AwaitCall`, `DeferCall`, `FunctionRef` (function), `CallIndirect`, `AwaitIndirect` |
| Libraries and host | `CallImport`, `AwaitImport`, `DeferImport`, `FunctionRefImport`, `CallHost`, `AwaitHost` (`"path", name`), `CallNSI`, `AwaitNSI` (alias) |
| Text and errors | `ToText`, `Concat`, `Convert type`, `ErrorNew`, `ErrorMessage` |
| Data | `Make type, n`, `Field n`, `SetField n`, `Index`, `Len`, `Append`, `SetIndex`, `TakeLocal n`, `TakeIndex`, `RemoveKey`, `Slice`, `IsSome`, `Unwrap`, `UnwrapOr`, `RangeKey`, `RangeValue`, `RefEqual` |
| Events and tasks | `Emit`, `ScheduleTimer`, `CancelTimer`, `CancelTask`, `SubscribeNSI`, `UnsubscribeNSI`, `SubscribeHost`, `UnsubscribeHost` |
| Contexts | `ContextCreate`, `ContextLoad`, `ContextStore`, `ContextFunctionRef`, `CallContext`, `AwaitContext` |
| Virtual stacks | `VStackCreate`, `VStackSetBudget`, `VStackStart`, `VStackStatus`, `VStackCancel`, `VStackYield`, `VStackSuspend`, `VStackResume`, `VStackJoin`, `VStackFunctionRef` |
| Features | `Feature id, hex`, `RestrictOpcode`, `Info QUERY` |
| Dynamic data | `HasChunk`, `ReadChunk` (chunk ID on the stack) |
| JIT | `JitMark` (start of code for the [JIT](TOOLS.md#jit); empty operand stack), `JitEnd` (its end; without it the code reaches to the end of the function). A module with `JitMark` gets the JIT flag. |

Data contexts and virtual stacks have no syntax in NX# or NX++; they are declared
here. The same instructions can be used inside `#opcode` blocks of NX sources,
where imports must already be declared by the surrounding source.

## Value types

`int`, `byte`, the float types, `bool`, `string`, `error`, `[]T`, `[n]T`,
`map[K]V`, `?T`, tuples, structs, enums, `callable(T) -> R` and
`async callable(T) -> R`. Function references and indirect calls exist only here.

A program is compiled like any other:

```bash
nexac compile --out app.nxb Main.nxasm
```
