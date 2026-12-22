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

func counter(t *testing.T) []byte {
	return compile(t, "../angular/example/Counter.nxsh")
}

// compile translates one source file with NEXAC or the checkout's nexac.
func compile(t *testing.T, source string, options ...string) []byte {
	t.Helper()
	compiler := os.Getenv("NEXAC")
	if compiler == "" {
		compiler = "../../target/release/nexac"
	}
	if _, err := os.Stat(compiler); err != nil {
		t.Skip("set NEXAC to the nexac executable")
	}
	name := "program.nxb"
	if slices.Contains(options, "--library") {
		name = "library.nxdynlb"
	}
	if slices.Contains(options, "--static-library") {
		name = "library.nxa"
	}
	out := filepath.Join(t.TempDir(), name)
	arguments := append(append([]string{"compile"}, options...), "--out", out, source)
	if message, err := exec.Command(compiler, arguments...).CombinedOutput(); err != nil {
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

func buttons(patches []Patch) []uint64 {
	var out []uint64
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

func TestArgumentsAndEnvironment(t *testing.T) {
	vm, err := New()
	check(t, err)
	t.Cleanup(func() { check(t, vm.Close()) })
	check(t, vm.Load(compile(t, "../../tests/fixtures/launch.nxpp")))
	check(t, vm.SetArguments("demo.nxb", "a b", "", "Köln"))
	check(t, vm.SetEnvironment("CITY", "Köln"))
	if vm.SetEnvironment("A=B", "") == nil {
		t.Fatal("an invalid name must be refused")
	}
	check(t, vm.Link())
	if vm.SetArguments("late") == nil {
		t.Fatal("arguments must be refused after Link")
	}
	for _, c := range []struct {
		function string
		args     []any
		want     string
	}{
		{"Arguments", nil, "demo.nxb|a b||Köln"},
		{"Names", nil, "CITY"},
		{"Get", []any{"CITY"}, "Köln"},
	} {
		got, err := vm.Call(c.function, c.args...)
		check(t, err)
		if got != c.want {
			t.Fatal(c.function, got)
		}
	}
}

func TestALibraryInsideTheProgram(t *testing.T) {
	library := compile(t, "../angular/example/Math.nxsh", "--library", "--module", "demo/math")
	archive := compile(t, "../angular/example/Math.nxsh", "--static-library", "--module", "demo/math")
	dir := t.TempDir()
	files := map[string]string{
		"--lib":        filepath.Join(dir, "math.nxdynlb"),
		"--static-lib": filepath.Join(dir, "math.nxa"),
	}
	check(t, os.WriteFile(files["--lib"], library, 0o600))
	check(t, os.WriteFile(files["--static-lib"], archive, 0o600))
	for _, option := range []string{"--lib", "--static-lib"} {
		vm, err := New()
		check(t, err)
		check(t, vm.Load(compile(t, "../angular/example/Linked.nxsh", option, files[option])))
		check(t, vm.ProvideComponent("text"))
		shown := []Patch{}
		check(t, vm.OnPatch(func(p Patch) { shown = append(shown, p) }))
		if option == "--lib" {
			check(t, vm.AddLibrary("demo/math", library))
		}
		check(t, vm.Link())
		check(t, vm.Mount())
		if text := last(shown); text != "Tripled: 0" {
			t.Fatalf("%s: %v", option, text)
		}
		check(t, vm.Close())
	}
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
