package talos

import (
	"errors"
	"io"
	"os"
	"path/filepath"
	"testing"
)

func TestSnapshotPublication(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "snapshot.db")
	for _, run := range []func(io.Writer) error{
		func(io.Writer) error { return nil },
		func(w io.Writer) error { io.WriteString(w, "partial"); return io.ErrUnexpectedEOF },
	} {
		if err := writeSnapshot(path, run); err == nil {
			t.Fatal("incomplete snapshot accepted")
		}
		if files, err := os.ReadDir(dir); err != nil || len(files) > 0 {
			t.Fatal("snapshot left after error", files, err)
		}
	}
	save := func(w io.Writer) error { _, err := io.WriteString(w, "snapshot"); return err }
	if err := writeSnapshot(path, save); err != nil {
		t.Fatal(err)
	}
	if info, err := os.Stat(path); err != nil || info.Mode().Perm() != 0600 {
		t.Fatal("snapshot permissions", err)
	}
	link := filepath.Join(dir, "link")
	if err := os.Symlink(path, link); err != nil {
		t.Fatal(err)
	}
	for _, dst := range []string{link, path} {
		if err := writeSnapshot(dst, save); !errors.Is(err, os.ErrExist) {
			t.Fatal("overwrite", err)
		}
	}
}
