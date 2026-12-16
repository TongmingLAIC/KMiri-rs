// Copyright 2026 The KMiri Authors.

package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// TestGolden converts each testdata/*.syz and compares the steps with the
// .steps.toml file next to it (update with SYZ2KMIRI_UPDATE=1).
func TestGolden(t *testing.T) {
	files, err := filepath.Glob("testdata/*.syz")
	if err != nil || len(files) == 0 {
		t.Fatalf("no testdata: %v", err)
	}
	for _, file := range files {
		data, err := os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
		got, err := Convert(data, false)
		if err != nil {
			t.Errorf("%v: %v", file, err)
			continue
		}
		golden := strings.TrimSuffix(file, ".syz") + ".steps.toml"
		if os.Getenv("SYZ2KMIRI_UPDATE") != "" {
			os.WriteFile(golden, got, 0o644)
			continue
		}
		want, err := os.ReadFile(golden)
		if err != nil {
			t.Fatal(err)
		}
		if string(got) != string(want) {
			t.Errorf("%v: the steps differ from %v:\n%s", file, golden, got)
		}
	}
}

// TestUnsupported: what syz-executor alone can do fails with a clear error.
// (The checksums of syzkaller's descriptions are all in packets of vnet.txt,
// which only its pseudo-calls send.)
func TestUnsupported(t *testing.T) {
	for prog, want := range map[string]string{
		"syz_open_dev$tty1(0xc, 0x4, 0x1)\n":            "unsupported: the pseudo-call",
		"close(0xffffffffffffffff) (fail_nth: 1)\n":     "unsupported: the call properties",
		"close(0xffffffffffffffff) (async)\n":           "unsupported: the call properties",
	} {
		_, err := Convert([]byte(prog), false)
		if err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("%q: got %v, want an error with %q", prog, err, want)
		}
	}
}
