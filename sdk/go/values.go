package nexa

// #include "bridge.h"
import "C"

import (
	"fmt"
	"unsafe"
)

// ErrorValue is a Nexa value of the type error. It is a value the program passes
// around, not a failure of the call. Nil marks the nil error.
type ErrorValue struct {
	Message string
	Nil     bool
}

func goString(text *C.char, length C.size_t) string {
	if text == nil || length == 0 {
		return ""
	}
	return string(unsafe.Slice((*byte)(unsafe.Pointer(text)), int(length)))
}

func readValue(value *C.nexa_value) any {
	switch value.kind {
	case C.NEXA_INT:
		return int64(value.integer)
	case C.NEXA_BYTE:
		return uint8(value.integer)
	case C.NEXA_BOOL:
		return value.integer != 0
	case C.NEXA_FLOAT:
		return float64(value.number)
	case C.NEXA_STRING:
		return goString(value.text, value.length)
	case C.NEXA_ERROR:
		return ErrorValue{Message: goString(value.text, value.length), Nil: value.text == nil}
	}
	return nil
}

func readValues(values *C.nexa_value, count C.size_t) []any {
	out := make([]any, int(count))
	if count == 0 {
		return out
	}
	for i, value := range unsafe.Slice(values, int(count)) {
		out[i] = readValue(&value)
	}
	return out
}

// writeValue fills a C value. The returned function frees the string it holds.
func writeValue(out *C.nexa_value, value any) (func(), error) {
	free := func() {}
	text := func(kind C.int, s string) {
		pointer := C.CString(s)
		out.kind, out.text, out.length = kind, pointer, C.size_t(len(s))
		free = func() { C.free(unsafe.Pointer(pointer)) }
	}
	integer := func(kind C.int, n int64) { out.kind, out.integer = kind, C.int64_t(n) }
	switch v := value.(type) {
	case nil:
		out.kind = C.NEXA_VOID
	case int:
		integer(C.NEXA_INT, int64(v))
	case int32:
		integer(C.NEXA_INT, int64(v))
	case int64:
		integer(C.NEXA_INT, v)
	case uint8:
		integer(C.NEXA_BYTE, int64(v))
	case bool:
		n := int64(0)
		if v {
			n = 1
		}
		integer(C.NEXA_BOOL, n)
	case float32:
		out.kind, out.number = C.NEXA_FLOAT, C.double(v)
	case float64:
		out.kind, out.number = C.NEXA_FLOAT, C.double(v)
	case string:
		text(C.NEXA_STRING, v)
	case ErrorValue:
		if v.Nil {
			out.kind = C.NEXA_ERROR
		} else {
			text(C.NEXA_ERROR, v.Message)
		}
	default:
		return free, fmt.Errorf("nexa: a %T cannot be passed to the program", value)
	}
	return free, nil
}

// writeValues copies the arguments into C memory, as cgo requires for values
// that hold pointers.
func writeValues(args []any) (*C.nexa_value, C.size_t, func(), error) {
	if len(args) == 0 {
		return nil, 0, func() {}, nil
	}
	memory := (*C.nexa_value)(C.calloc(C.size_t(len(args)), C.size_t(unsafe.Sizeof(C.nexa_value{}))))
	values := unsafe.Slice(memory, len(args))
	frees := []func(){func() { C.free(unsafe.Pointer(memory)) }}
	release := func() {
		for i := len(frees) - 1; i >= 0; i-- {
			frees[i]()
		}
	}
	for i, arg := range args {
		free, err := writeValue(&values[i], arg)
		if err != nil {
			release()
			return nil, 0, func() {}, err
		}
		frees = append(frees, free)
	}
	return memory, C.size_t(len(args)), release, nil
}

func returnValue(reply *C.nexa_reply, value any) error {
	var out C.nexa_value
	free, err := writeValue(&out, value)
	if err != nil {
		return err
	}
	defer free()
	C.nexa_return(reply, &out)
	return nil
}
