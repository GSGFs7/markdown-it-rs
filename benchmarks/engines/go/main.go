package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"github.com/yuin/goldmark"
	"github.com/yuin/goldmark/renderer/html"
	"os"
	"strconv"
	"time"
)

func check(err error) {
	if err != nil {
		panic(err)
	}
}

func main() {
	warmup, err := strconv.Atoi(os.Args[2])
	check(err)
	samples, err := strconv.Atoi(os.Args[3])
	check(err)
	md := goldmark.New(goldmark.WithRendererOptions(html.WithUnsafe()))
	render := func(input []byte) []byte {
		var out bytes.Buffer
		check(md.Convert(input, &out))
		return out.Bytes()
	}
	var inputs [][]byte
	for i, path := range os.Args[4:] {
		input, err := os.ReadFile(path)
		check(err)
		inputs = append(inputs, input)
		output := render(input)
		if len(output) == 0 || !bytes.Equal(output, render(input)) {
			panic(path)
		}
		check(os.WriteFile(fmt.Sprintf("%d.html", i), output, 0600))
	}
	var sink int
	pass := func() {
		for _, input := range inputs {
			sink += len(render(input))
		}
	}
	start := time.Now()
	for time.Since(start) < time.Duration(warmup)*time.Millisecond {
		pass()
	}
	times := make([]int64, samples)
	for i := range times {
		start = time.Now()
		for count := int64(1); ; count++ {
			pass()
			if elapsed := time.Since(start); elapsed >= 30*time.Millisecond {
				times[i] = elapsed.Nanoseconds() / count
				break
			}
		}
	}
	if sink == 0 {
		panic("empty output")
	}
	check(json.NewEncoder(os.Stdout).Encode(times))
}
