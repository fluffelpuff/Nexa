// Command example runs sdk/angular/example/Counter.nxsh from Go.
//
//	cargo build --profile capi -p nexa-capi
//	nexac compile --out app.nxb sdk/angular/example/Counter.nxsh
//	cd sdk/go && go run ./example ../../app.nxb
package main

import (
	"fmt"
	"log"
	"os"
	"time"

	nexa "github.com/fluffelpuff/nexa/sdk/go"
)

func main() {
	if len(os.Args) != 2 {
		log.Fatal("usage: example app.nxb")
	}
	program, err := os.ReadFile(os.Args[1])
	check(err)
	vm, err := nexa.New()
	check(err)
	defer vm.Close()
	check(vm.Load(program))

	for _, component := range []string{"panel", "text", "button"} {
		check(vm.ProvideComponent(component))
	}
	check(vm.ProvideEvent("app::Add"))
	check(vm.ProvideFunction("app::Double", func(args []any) (any, error) {
		return args[0].(int64) * 2, nil
	}))
	var buttons []uint32
	check(vm.OnPatch(func(p nexa.Patch) {
		switch p.Kind {
		case nexa.Create:
			fmt.Println("create", p.Node, p.Component)
			if p.Component == "button" {
				buttons = append(buttons, p.Node)
			}
		case nexa.Set:
			fmt.Println("set", p.Node, p.Name, "=", p.Value)
		}
	}))
	check(vm.Link())
	check(vm.Mount())
	check(vm.AdvanceTime(time.Millisecond))
	for _, button := range buttons {
		check(vm.Dispatch(button, "click"))
	}
	check(vm.Emit("app::Add", 10))
	check(vm.RunPending())
}

func check(err error) {
	if err != nil {
		log.Fatal(err)
	}
}
