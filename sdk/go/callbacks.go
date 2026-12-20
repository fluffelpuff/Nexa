package nexa

// #include "bridge.h"
import "C"

import (
	"fmt"
	"runtime/cgo"
)

//export nexaGoFunction
func nexaGoFunction(user C.uintptr_t, args *C.nexa_value, count C.size_t, reply *C.nexa_reply) (status C.int) {
	// A panic must not travel into the C library.
	defer func() {
		if r := recover(); r != nil {
			returnValue(reply, fmt.Sprintf("panic: %v", r))
			status = 1
		}
	}()
	function := cgo.Handle(user).Value().(Function)
	result, err := function(readValues(args, count))
	if err != nil {
		returnValue(reply, err.Error())
		return 1
	}
	if result != nil {
		if err := returnValue(reply, result); err != nil {
			returnValue(reply, err.Error())
			return 1
		}
	}
	return 0
}

//export nexaGoOutput
func nexaGoOutput(user C.uintptr_t, text *C.char, length C.size_t) {
	defer func() { _ = recover() }()
	cgo.Handle(user).Value().(func(string))(goString(text, length))
}

//export nexaGoPatch
func nexaGoPatch(user C.uintptr_t, patch *C.nexa_patch) {
	defer func() { _ = recover() }()
	change := Patch{
		Kind:      PatchKind(patch.kind),
		Node:      uint32(patch.node),
		Parent:    int32(patch.parent),
		Index:     uint32(patch.index),
		Sensitive: patch.sensitive != 0,
		Value:     readValue(&patch.value),
	}
	if patch.component != nil {
		change.Component = C.GoString(patch.component)
	}
	if patch.name != nil {
		change.Name = C.GoString(patch.name)
	}
	cgo.Handle(user).Value().(func(Patch))(change)
}
