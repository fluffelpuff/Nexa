package nexa

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// counter compiles the Angular example program with NEXAC or the checkout's nexac.
func counter(t *testing.T) []byte {
	t.Helper()
	compiler := os.Getenv("NEXAC")
	if compiler == "" {
		compiler = "../../target/release/nexac"
	}
	if _, err := os.Stat(compiler); err != nil {
		t.Skip("set NEXAC to the nexac executable")
	}
	out := filepath.Join(t.TempDir(), "counter.nxb")
	source := "../angular/example/Counter.nxsh"
	if message, err := exec.Command(compiler, "compile", "--out", out, source).CombinedOutput(); err != nil {
		t.Fatalf("%v: %s", err, message)
	}
	program, err := os.ReadFile(out)
	if err != nil {
		t.Fatal(err)
	}
	return program
}

func check(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func prepare(t *testing.T, double Function) (*VM, *[]Patch) {
	t.Helper()
	vm, err := New()
	check(t, err)
	t.Cleanup(func() { check(t, vm.Close()) })
	check(t, vm.Load(counter(t)))
	for _, component := range []string{"panel", "text", "button"} {
		check(t, vm.ProvideComponent(component))
	}
	check(t, vm.ProvideEvent("app::Add"))
	patches := &[]Patch{}
	check(t, vm.OnPatch(func(p Patch) { *patches = append(*patches, p) }))
	if double != nil {
		check(t, vm.ProvideFunction("app::Double", double))
	}
	return vm, patches
}

func buttons(patches []Patch) []uint32 {
	var out []uint32
	for _, p := range patches {
		if p.Kind == Create && p.Component == "button" {
			out = append(out, p.Node)
		}
	}
	return out
}

func last(patches []Patch) any {
	for i := len(patches) - 1; i >= 0; i-- {
		if patches[i].Kind == Set {
			return patches[i].Value
		}
	}
	return nil
}

func TestViewFunctionsAndEvents(t *testing.T) {
	var inner error
	var vm *VM
	vm, patches := prepare(t, func(args []any) (any, error) {
		inner = vm.RunPending()
		return args[0].(int64) * 2, nil
	})
	required, err := vm.Requirements()
	check(t, err)
	if !slices.Contains(required, "function app::Double") {
		t.Fatal(required)
	}
	check(t, vm.Link())
	check(t, vm.Mount())
	check(t, vm.AdvanceTime(time.Millisecond))
	found := buttons(*patches)
	if len(found) != 2 {
		t.Fatal(*patches)
	}
	check(t, vm.Dispatch(found[0], "click"))
	check(t, vm.Dispatch(found[1], "click"))
	if !errors.Is(inner, ErrBusy) {
		t.Fatal("a call from a callback must be refused:", inner)
	}
	if last(*patches) != "Count: 4" {
		t.Fatal(last(*patches))
	}
	check(t, vm.Emit("app::Add", 10))
	check(t, vm.RunPending())
	if last(*patches) != "More than ten" {
		t.Fatal(last(*patches))
	}
	check(t, vm.Unmount())
}

func TestFailures(t *testing.T) {
	vm, _ := prepare(t, nil)
	if err := vm.Link(); err == nil || !strings.Contains(err.Error(), "does not provide function app::Double") {
		t.Fatal(err)
	}
	check(t, vm.ProvideFunction("app::Double", func([]any) (any, error) { panic("boom") }))
	check(t, vm.Link())
	check(t, vm.Mount())
	if err := vm.Emit("app::Add", struct{}{}); err == nil {
		t.Fatal("an unsupported argument type must be refused")
	}
	_, err := vm.Call("Missing")
	if err == nil {
		t.Fatal("a missing function must fail")
	}
}

func TestAPanicInAHostFunctionFailsTheCall(t *testing.T) {
	vm, patches := prepare(t, func([]any) (any, error) { panic("boom") })
	check(t, vm.Link())
	check(t, vm.Mount())
	err := vm.Dispatch(buttons(*patches)[1], "click")
	if err == nil || !strings.Contains(err.Error(), "panic: boom") {
		t.Fatal(err)
	}
}

func TestClosed(t *testing.T) {
	vm, err := New()
	check(t, err)
	check(t, vm.Close())
	check(t, vm.Close())
	if err := vm.Link(); err == nil {
		t.Fatal("a closed VM must refuse calls")
	}
}
