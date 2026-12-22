// Package nexa runs compiled Nexa programs through the NexaVM C library.
//
// Build the library once with `cargo build --profile capi -p nexa-capi` in the
// Nexa checkout; this package links the static archive from target/capi.
//
// Values cross as int64, uint8 (byte), bool, float64, string and ErrorValue.
// Arguments may also be int, int32 or float32.
package nexa

// #cgo CFLAGS: -I${SRCDIR}/../../include
// #cgo LDFLAGS: ${SRCDIR}/../../target/capi/libnexa_c.a -lm
// #cgo darwin LDFLAGS: -liconv
// #cgo linux LDFLAGS: -lgcc_s -lutil -lrt -lpthread -ldl
// #include "bridge.h"
import "C"

import (
	"errors"
	"fmt"
	"runtime/cgo"
	"strings"
	"sync"
	"time"
	"unsafe"
)

// Function is a host function. It receives the arguments the program declares
// and returns a value of the declared result type, or nil for none.
type Function func(args []any) (any, error)

// PatchKind says how a Patch changes the view.
type PatchKind int

const (
	Create PatchKind = iota
	Set
	Listen
	Unlisten
	Remove
	Move
	Clear
)

// Patch is one change of the view, see nexa_patch in include/nexa/nexa.h.
type Patch struct {
	Kind      PatchKind
	Node      uint64
	Parent    int64
	Index     uint64
	Sensitive bool
	Component string
	// Name is the property, event or slot.
	Name  string
	Value any
}

// ErrBusy reports a call made while the VM runs another one, also from a
// callback.
var ErrBusy = errors.New("nexa: the VM is busy")

var errClosed = errors.New("nexa: the VM is closed")

// VM is one program instance. Its methods never block on each other: a second
// call returns ErrBusy.
type VM struct {
	lock    sync.Mutex
	raw     *C.nexa_vm
	handles []cgo.Handle
}

// New creates an empty instance. Close releases it.
func New() (*VM, error) {
	if version := C.nexa_api_version(); version != C.NEXA_API_VERSION {
		return nil, fmt.Errorf("nexa: library has API version %d, expected %d", version, C.NEXA_API_VERSION)
	}
	raw := C.nexa_new()
	if raw == nil {
		return nil, errors.New("nexa: cannot create a VM")
	}
	return &VM{raw: raw}, nil
}

// Close releases the instance. It may be called more than once.
func (vm *VM) Close() error {
	if !vm.lock.TryLock() {
		return ErrBusy
	}
	defer vm.lock.Unlock()
	if vm.raw == nil {
		return nil
	}
	if C.nexa_free(vm.raw) == C.NEXA_BUSY {
		return ErrBusy
	}
	vm.raw = nil
	for _, handle := range vm.handles {
		handle.Delete()
	}
	vm.handles = nil
	return nil
}

func (vm *VM) do(call func(raw *C.nexa_vm) C.int) error {
	if !vm.lock.TryLock() {
		return ErrBusy
	}
	defer vm.lock.Unlock()
	if vm.raw == nil {
		return errClosed
	}
	switch call(vm.raw) {
	case C.NEXA_OK:
		return nil
	case C.NEXA_BUSY:
		return ErrBusy
	}
	return errors.New("nexa: " + C.GoString(C.nexa_error(vm.raw)))
}

func (vm *VM) named(name string, call func(raw *C.nexa_vm, name *C.char) C.int) error {
	text := C.CString(name)
	defer C.free(unsafe.Pointer(text))
	return vm.do(func(raw *C.nexa_vm) C.int { return call(raw, text) })
}

// Load takes the compiled program (.nxb).
func (vm *VM) Load(program []byte) error {
	data := C.CBytes(program)
	defer C.free(data)
	return vm.do(func(raw *C.nexa_vm) C.int {
		return C.nexa_load(raw, (*C.uint8_t)(data), C.size_t(len(program)))
	})
}

// AddLibrary takes a compiled library (.nxdynlb) under its import path.
func (vm *VM) AddLibrary(path string, library []byte) error {
	data := C.CBytes(library)
	defer C.free(data)
	return vm.named(path, func(raw *C.nexa_vm, name *C.char) C.int {
		return C.nexa_add_library(raw, name, (*C.uint8_t)(data), C.size_t(len(library)))
	})
}

// Requirements lists what the loaded program needs, as "function alias::name",
// "event alias::name" or "component name".
func (vm *VM) Requirements() ([]string, error) {
	var out []string
	listing := (**C.char)(C.malloc(C.size_t(unsafe.Sizeof(uintptr(0)))))
	defer C.free(unsafe.Pointer(listing))
	err := vm.do(func(raw *C.nexa_vm) C.int {
		status := C.nexa_requirements(raw, listing)
		if status == C.NEXA_OK {
			if text := C.GoString(*listing); text != "" {
				out = strings.Split(text, "\n")
			}
		}
		return status
	})
	return out, err
}

// ProvideFunction implements the host function "alias::name".
func (vm *VM) ProvideFunction(name string, function Function) error {
	if function == nil {
		return errors.New("nexa: missing function")
	}
	return vm.named(name, func(raw *C.nexa_vm, text *C.char) C.int {
		handle := cgo.NewHandle(function)
		vm.handles = append(vm.handles, handle)
		return C.nexaGoProvide(raw, text, C.uintptr_t(handle))
	})
}

// ProvideEvent declares that the host emits the event "alias::name".
func (vm *VM) ProvideEvent(name string) error {
	return vm.named(name, func(raw *C.nexa_vm, text *C.char) C.int {
		return C.nexa_provide_event(raw, text)
	})
}

// ProvideComponent declares that the host shows this component.
func (vm *VM) ProvideComponent(name string) error {
	return vm.named(name, func(raw *C.nexa_vm, text *C.char) C.int {
		return C.nexa_provide_component(raw, text)
	})
}

// Grant lets a library use a host function: "library/path=alias::name".
func (vm *VM) Grant(grant string) error {
	return vm.named(grant, func(raw *C.nexa_vm, text *C.char) C.int {
		return C.nexa_grant(raw, text)
	})
}

// OnOutput receives the text the program writes, instead of standard output.
func (vm *VM) OnOutput(sink func(text string)) error {
	return vm.do(func(raw *C.nexa_vm) C.int {
		handle := cgo.NewHandle(sink)
		vm.handles = append(vm.handles, handle)
		return C.nexaGoOnOutput(raw, C.uintptr_t(handle))
	})
}

// OnPatch receives view changes. Set it before Link to show a view.
func (vm *VM) OnPatch(sink func(Patch)) error {
	return vm.do(func(raw *C.nexa_vm) C.int {
		handle := cgo.NewHandle(sink)
		vm.handles = append(vm.handles, handle)
		return C.nexaGoOnPatch(raw, C.uintptr_t(handle))
	})
}

// SetLimits bounds program state, one task and the instruction quanta of one
// execution. Zero means unlimited. Call it before Link.
func (vm *VM) SetLimits(stateBytes, taskBytes uint, maxQuanta uint32) error {
	return vm.do(func(raw *C.nexa_vm) C.int {
		return C.nexa_set_limits(raw, C.size_t(stateBytes), C.size_t(taskBytes), C.uint32_t(maxQuanta))
	})
}

// SetLoadBudget bounds the logical bytes that Requirements and Link may each use to read
// the program and its libraries. Zero means unlimited. Call it before them.
func (vm *VM) SetLoadBudget(bytes uint64) error {
	return vm.do(func(raw *C.nexa_vm) C.int {
		return C.nexa_set_load_budget(raw, C.uint64_t(bytes))
	})
}

// SetArguments sets what the program reads with the package args: program at
// index 0, then the arguments. Call it before Link.
func (vm *VM) SetArguments(program string, arguments ...string) error {
	size := C.size_t(unsafe.Sizeof(uintptr(0)))
	list := (**C.char)(C.calloc(C.size_t(len(arguments)+1), size))
	defer C.free(unsafe.Pointer(list))
	items := unsafe.Slice(list, len(arguments))
	for i, argument := range arguments {
		items[i] = C.CString(argument)
		defer C.free(unsafe.Pointer(items[i]))
	}
	return vm.named(program, func(raw *C.nexa_vm, name *C.char) C.int {
		return C.nexa_set_arguments(raw, name, list, C.size_t(len(arguments)))
	})
}

// SetEnvironment sets one variable the program reads with the package env. The
// program never sees the environment of the host process. Call it before Link.
func (vm *VM) SetEnvironment(name, value string) error {
	text := C.CString(value)
	defer C.free(unsafe.Pointer(text))
	return vm.named(name, func(raw *C.nexa_vm, name *C.char) C.int {
		return C.nexa_set_environment(raw, name, text)
	})
}

// Link checks the program against what was provided.
func (vm *VM) Link() error {
	return vm.do(func(raw *C.nexa_vm) C.int { return C.nexa_link(raw) })
}

// Call runs an exported function to completion.
func (vm *VM) Call(function string, args ...any) (any, error) {
	values, count, release, err := writeValues(args)
	if err != nil {
		return nil, err
	}
	defer release()
	result := (*C.nexa_value)(C.calloc(1, C.size_t(unsafe.Sizeof(C.nexa_value{}))))
	defer C.free(unsafe.Pointer(result))
	var out any
	err = vm.named(function, func(raw *C.nexa_vm, name *C.char) C.int {
		status := C.nexa_call(raw, name, values, count, result)
		if status == C.NEXA_OK {
			out = readValue(result)
		}
		return status
	})
	return out, err
}

// Emit queues a host event; RunPending runs its handlers.
func (vm *VM) Emit(event string, args ...any) error {
	values, count, release, err := writeValues(args)
	if err != nil {
		return err
	}
	defer release()
	return vm.named(event, func(raw *C.nexa_vm, name *C.char) C.int {
		return C.nexa_emit(raw, name, values, count)
	})
}

// RunPending runs queued handlers, tasks and due timers.
func (vm *VM) RunPending() error {
	return vm.do(func(raw *C.nexa_vm) C.int { return C.nexa_run_pending(raw) })
}

// AdvanceTime tells the VM that time passed and runs what became due. Timers
// exist in NX# programs; this fails unless the program is mounted.
func (vm *VM) AdvanceTime(elapsed time.Duration) error {
	milliseconds := elapsed.Milliseconds()
	if milliseconds < 0 || milliseconds > int64(^uint32(0)) {
		return errors.New("nexa: time out of range")
	}
	return vm.do(func(raw *C.nexa_vm) C.int {
		return C.nexa_advance_time(raw, C.uint32_t(milliseconds))
	})
}

// Mount shows the program's view.
func (vm *VM) Mount() error {
	return vm.do(func(raw *C.nexa_vm) C.int { return C.nexa_mount(raw) })
}

// Unmount removes the view.
func (vm *VM) Unmount() error {
	return vm.do(func(raw *C.nexa_vm) C.int { return C.nexa_unmount(raw) })
}

// Dispatch delivers a component event of a node, such as "click".
func (vm *VM) Dispatch(node uint64, event string, args ...any) error {
	values, count, release, err := writeValues(args)
	if err != nil {
		return err
	}
	defer release()
	return vm.named(event, func(raw *C.nexa_vm, name *C.char) C.int {
		return C.nexa_dispatch(raw, C.uint64_t(node), name, values, count)
	})
}
