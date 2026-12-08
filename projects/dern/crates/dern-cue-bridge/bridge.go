package main

/*
#include <stdlib.h>
#include <string.h>
*/
import "C"
import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"time"
	"unsafe"

	"cuelang.org/go/cue"
	"cuelang.org/go/cue/build"
	"cuelang.org/go/cue/cuecontext"
	cueerrors "cuelang.org/go/cue/errors"
	"cuelang.org/go/cue/load"
	"cuelang.org/go/mod/modconfig"
	"cuelang.org/go/mod/modfile"
	"cuelang.org/go/mod/module"
)

const BridgeVersion = "dern-cue-bridge/1"

const (
	ErrorCodeInvalidInput  = "INVALID_INPUT"
	ErrorCodeLoadInstance  = "LOAD_INSTANCE"
	ErrorCodeBuildValue    = "BUILD_VALUE"
	ErrorCodeJSONMarshal   = "JSON_MARSHAL_ERROR"
	ErrorCodePanicRecover  = "PANIC_RECOVER"
	ErrorCodeRegistryInit  = "REGISTRY_INIT"
	ErrorCodeRegistryDeny  = "REGISTRY_DISABLED"
	ErrorCodeTimeout       = "TIMEOUT"
	ErrorCodeOutputLimit   = "OUTPUT_LIMIT"
)

const (
	defaultTimeoutMs      = 10_000
	maxTimeoutMs          = 60_000
	defaultMaxOutputBytes = 16 * 1024 * 1024
	maxAllowedOutputBytes = 64 * 1024 * 1024
	maxRequestBytes       = 64 * 1024 * 1024
	maxJSONDepth          = 64
	maxValueNodes         = 250_000
)

// OverlayEvalRequest describes an in-memory CUE module evaluation.
type OverlayEvalRequest struct {
	Files          map[string]string `json:"files"`
	PackageName    string            `json:"packageName"`
	AllowRegistry  bool              `json:"allowRegistry"`
	TimeoutMs      int64             `json:"timeoutMs"`
	MaxOutputBytes int               `json:"maxOutputBytes"`
}

// BridgeError represents a structured error from the Go bridge.
type BridgeError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

// BridgeResponse is the JSON envelope returned from C ABI calls.
type BridgeResponse struct {
	Version string           `json:"version"`
	Ok      *json.RawMessage `json:"ok,omitempty"`
	Error   *BridgeError     `json:"error,omitempty"`
}

// OverlayResult holds evaluated instances.
type OverlayResult struct {
	Instances map[string]json.RawMessage `json:"instances"`
}

//export cue_free_string
func cue_free_string(s *C.char) {
	if s == nil {
		return
	}
	n := C.strlen(s)
	if n > 0 {
		buf := unsafe.Slice((*byte)(unsafe.Pointer(s)), int(n))
		clear(buf)
	}
	C.free(unsafe.Pointer(s))
}

//export cue_bridge_version
func cue_bridge_version() *C.char {
	versionInfo := fmt.Sprintf("%s (Go %s)", BridgeVersion, runtime.Version())
	return C.CString(versionInfo)
}

func makeErrorResponse(code, message string) *C.char {
	resp := BridgeResponse{
		Version: BridgeVersion,
		Error: &BridgeError{
			Code:    code,
			Message: message,
		},
	}
	b, err := json.Marshal(resp)
	if err != nil {
		fallback := fmt.Sprintf(
			`{"version":%q,"error":{"code":%q,"message":"failed to marshal error response"}}`,
			BridgeVersion,
			ErrorCodeJSONMarshal,
		)
		return C.CString(fallback)
	}
	defer clear(b)
	return C.CString(string(b))
}

func makeSuccessResponse(data []byte, maxBytes int) *C.char {
	raw := json.RawMessage(data)
	resp := BridgeResponse{
		Version: BridgeVersion,
		Ok:      &raw,
	}
	b, err := json.Marshal(resp)
	if err != nil {
		return makeErrorResponse(ErrorCodeJSONMarshal, fmt.Sprintf("failed to marshal response: %v", err))
	}
	defer clear(b)
	if len(b) > maxBytes {
		return makeErrorResponse(
			ErrorCodeOutputLimit,
			fmt.Sprintf("CUE evaluation output (%d bytes) exceeds limit (%d bytes)", len(b), maxBytes),
		)
	}
	return C.CString(string(b))
}

// denyRegistry refuses all external CUE registry/network accesses.
type denyRegistry struct{}

func (denyRegistry) Requirements(_ context.Context, m module.Version) ([]module.Version, error) {
	return nil, fmt.Errorf("external CUE registry fetches are disabled by default (requested %s)", m)
}

func (denyRegistry) Fetch(_ context.Context, m module.Version) (module.SourceLoc, error) {
	return module.SourceLoc{}, fmt.Errorf("external CUE registry fetches are disabled by default (requested %s)", m)
}

func (denyRegistry) ModuleVersions(_ context.Context, mpath string) ([]string, error) {
	return nil, fmt.Errorf("external CUE registry fetches are disabled by default (requested %s)", mpath)
}

// pinnedRegistry enforces cue.mod/sum.cue pins around an enabled modconfig.Registry.
type pinnedRegistry struct {
	inner modconfig.Registry
	pins  map[string]string // module.Version.String() -> lowercase sha256 hex
}

func (r pinnedRegistry) Requirements(ctx context.Context, m module.Version) ([]module.Version, error) {
	if _, ok := r.pins[m.String()]; !ok {
		return nil, fmt.Errorf("dependency %s is not pinned in cue.mod/sum.cue", m)
	}
	reqs, err := r.inner.Requirements(ctx, m)
	if err != nil {
		return nil, err
	}
	for _, dep := range reqs {
		if _, ok := r.pins[dep.String()]; !ok {
			return nil, fmt.Errorf("transitive dependency %s is not pinned in cue.mod/sum.cue", dep)
		}
	}
	return reqs, nil
}

func (r pinnedRegistry) Fetch(ctx context.Context, m module.Version) (module.SourceLoc, error) {
	wantHex, ok := r.pins[m.String()]
	if !ok {
		return module.SourceLoc{}, fmt.Errorf("dependency %s is not pinned in cue.mod/sum.cue", m)
	}
	loc, err := r.inner.Fetch(ctx, m)
	if err != nil {
		return module.SourceLoc{}, err
	}
	gotHex, err := hashModuleSourceLoc(loc)
	if err != nil {
		return module.SourceLoc{}, fmt.Errorf("hashing fetched dependency %s: %w", m, err)
	}
	if !strings.EqualFold(gotHex, wantHex) {
		return module.SourceLoc{}, fmt.Errorf(
			"checksum mismatch for %s: expected %s, got %s",
			m, wantHex, gotHex,
		)
	}
	return loc, nil
}

func (r pinnedRegistry) ModuleVersions(_ context.Context, mpath string) ([]string, error) {
	var out []string
	for mvStr := range r.pins {
		mv, err := module.ParseVersion(mvStr)
		if err == nil && mv.Path() == mpath {
			out = append(out, mv.Version())
		}
	}
	if len(out) == 0 {
		return nil, fmt.Errorf("module %s has no pinned versions in cue.mod/sum.cue", mpath)
	}
	slices.Sort(out)
	return out, nil
}

func hashModuleSourceLoc(loc module.SourceLoc) (string, error) {
	var paths []string
	sub, err := fs.Sub(loc.FS, loc.Dir)
	if err != nil {
		return "", err
	}
	err = fs.WalkDir(sub, ".", func(p string, d fs.DirEntry, walkErr error) error {
		if walkErr != nil {
			return walkErr
		}
		if d.IsDir() {
			return nil
		}
		paths = append(paths, p)
		return nil
	})
	if err != nil {
		return "", err
	}
	slices.Sort(paths)
	h := sha256.New()
	for _, p := range paths {
		data, err := fs.ReadFile(sub, p)
		if err != nil {
			return "", err
		}
		_, _ = fmt.Fprintf(h, "%s\x00%d\x00", p, len(data))
		_, _ = h.Write(data)
	}
	return hex.EncodeToString(h.Sum(nil)), nil
}

func parseSumPins(sumBytes []byte) (map[string]string, error) {
	ctx := cuecontext.New()
	v := ctx.CompileBytes(sumBytes)
	if v.Err() != nil {
		return nil, fmt.Errorf("invalid cue.mod/sum.cue: %w", v.Err())
	}
	var raw map[string]string
	if pinsField := v.LookupPath(cue.MakePath(cue.Str("pins"))); pinsField.Exists() {
		if err := pinsField.Decode(&raw); err != nil {
			return nil, fmt.Errorf("invalid pins in cue.mod/sum.cue: %w", err)
		}
	} else {
		if err := v.Decode(&raw); err != nil {
			return nil, fmt.Errorf("invalid cue.mod/sum.cue map: %w", err)
		}
	}
	if len(raw) == 0 {
		return nil, errors.New("cue.mod/sum.cue contains no pinned modules")
	}
	pins := make(map[string]string, len(raw))
	for modVer, digest := range raw {
		mv, err := module.ParseVersion(modVer)
		if err != nil || !mv.IsCanonical() {
			return nil, fmt.Errorf("cue.mod/sum.cue entry %q must be a canonical module@version", modVer)
		}
		hexStr := strings.TrimPrefix(strings.ToLower(strings.TrimSpace(digest)), "sha256:")
		if len(hexStr) != 64 {
			return nil, fmt.Errorf("cue.mod/sum.cue digest for %s must be 64 hex chars", modVer)
		}
		if _, err := hex.DecodeString(hexStr); err != nil {
			return nil, fmt.Errorf("cue.mod/sum.cue digest for %s is not valid hex", modVer)
		}
		pins[mv.String()] = hexStr
	}
	return pins, nil
}

func virtualOverlayRoot() (string, error) {
	prefix := "/__dern_inmem_overlay__"
	if runtime.GOOS == "windows" {
		prefix = `Z:\__dern_inmem_overlay__`
	}
	for i := 0; i < 64; i++ {
		cand := fmt.Sprintf("%s_%d", prefix, i)
		if _, err := os.Lstat(cand); os.IsNotExist(err) {
			return cand, nil
		}
	}
	return "", errors.New("could not find non-existent virtual overlay root")
}

func validateOverlayRelPath(rel string) error {
	if rel == "" || strings.HasPrefix(rel, "/") || strings.ContainsAny(rel, "\\:\x00") {
		return fmt.Errorf("invalid overlay path %q", rel)
	}
	parts := strings.Split(rel, "/")
	for _, p := range parts {
		if p == "" || p == "." || p == ".." {
			return fmt.Errorf("invalid overlay path component in %q", rel)
		}
	}
	return nil
}

type exportBudget struct {
	maxBytes int
	bytes    int
	nodes    int
}

func (b *exportBudget) account(n int) error {
	b.nodes++
	if b.nodes > maxValueNodes {
		return fmt.Errorf("CUE value exceeds node limit (%d)", maxValueNodes)
	}
	b.bytes += n
	if b.bytes > b.maxBytes {
		return fmt.Errorf("CUE value exceeds output limit (%d bytes)", b.maxBytes)
	}
	return nil
}

func unquoteSelector(s string) string {
	if len(s) >= 2 && s[0] == '"' && s[len(s)-1] == '"' {
		return s[1 : len(s)-1]
	}
	return s
}

func buildValueClean(v cue.Value, depth int, budget *exportBudget) (interface{}, error) {
	if depth > maxJSONDepth {
		return nil, fmt.Errorf("CUE structure exceeds max depth (%d)", maxJSONDepth)
	}
	switch v.Kind() {
	case cue.StructKind:
		result := make(map[string]interface{})
		iter, _ := v.Fields(cue.Definitions(false))
		for iter.Next() {
			sel := iter.Selector()
			fieldName := unquoteSelector(sel.String())
			if err := budget.account(len(fieldName) + 4); err != nil {
				return nil, err
			}
			child, err := buildValueClean(iter.Value(), depth+1, budget)
			if err != nil {
				return nil, err
			}
			result[fieldName] = child
		}
		return result, nil
	case cue.ListKind:
		items := make([]interface{}, 0)
		iter, _ := v.List()
		for iter.Next() {
			if err := budget.account(2); err != nil {
				return nil, err
			}
			child, err := buildValueClean(iter.Value(), depth+1, budget)
			if err != nil {
				return nil, err
			}
			items = append(items, child)
		}
		return items, nil
	default:
		var val interface{}
		_ = v.Decode(&val)
		if s, ok := val.(string); ok {
			if err := budget.account(len(s) + 2); err != nil {
				return nil, err
			}
		} else if err := budget.account(16); err != nil {
			return nil, err
		}
		return val, nil
	}
}

type evalOutcome struct {
	data    []byte
	errCode string
	errMsg  string
}

func evaluateOverlayOnce(req OverlayEvalRequest) evalOutcome {
	if len(req.Files) == 0 {
		return evalOutcome{errCode: ErrorCodeInvalidInput, errMsg: "overlay files map cannot be empty"}
	}
	modContent, hasModule := req.Files["cue.mod/module.cue"]
	if !hasModule {
		return evalOutcome{errCode: ErrorCodeInvalidInput, errMsg: "missing cue.mod/module.cue"}
	}

	seenLower := make(map[string]string, len(req.Files))
	for rel := range req.Files {
		if err := validateOverlayRelPath(rel); err != nil {
			return evalOutcome{errCode: ErrorCodeInvalidInput, errMsg: err.Error()}
		}
		lower := strings.ToLower(rel)
		if prev, dup := seenLower[lower]; dup {
			return evalOutcome{
				errCode: ErrorCodeInvalidInput,
				errMsg:  fmt.Sprintf("case-insensitive file collision: %q and %q", prev, rel),
			}
		}
		seenLower[lower] = rel
	}

	mf, err := modfile.Parse([]byte(modContent), "cue.mod/module.cue")
	if err != nil {
		return evalOutcome{
			errCode: ErrorCodeInvalidInput,
			errMsg:  fmt.Sprintf("invalid cue.mod/module.cue: %v", err),
		}
	}

	var registry modconfig.Registry = denyRegistry{}
	if !req.AllowRegistry {
		if len(mf.Deps) > 0 {
			return evalOutcome{
				errCode: ErrorCodeRegistryDeny,
				errMsg:  "external CUE registry dependencies are disabled by default",
			}
		}
	} else {
		sumContent, hasSum := req.Files["cue.mod/sum.cue"]
		if !hasSum || strings.TrimSpace(sumContent) == "" {
			return evalOutcome{
				errCode: ErrorCodeRegistryInit,
				errMsg:  "cue.mod/sum.cue pinning is required when CUE registry fetches are enabled",
			}
		}
		pins, err := parseSumPins([]byte(sumContent))
		if err != nil {
			return evalOutcome{errCode: ErrorCodeRegistryInit, errMsg: err.Error()}
		}
		for _, dep := range mf.DepVersions() {
			if _, ok := pins[dep.String()]; !ok {
				return evalOutcome{
					errCode: ErrorCodeRegistryInit,
					errMsg:  fmt.Sprintf("dependency %s in cue.mod/module.cue is not pinned in cue.mod/sum.cue", dep),
				}
			}
		}
		baseReg, err := modconfig.NewRegistry(&modconfig.Config{
			Transport:  http.DefaultTransport,
			ClientType: "dern",
		})
		if err != nil {
			return evalOutcome{
				errCode: ErrorCodeRegistryInit,
				errMsg:  fmt.Sprintf("failed to initialize CUE registry: %v", err),
			}
		}
		registry = pinnedRegistry{inner: baseReg, pins: pins}
	}

	virtualRoot, err := virtualOverlayRoot()
	if err != nil {
		return evalOutcome{errCode: ErrorCodeLoadInstance, errMsg: err.Error()}
	}

	overlay := make(map[string]load.Source, len(req.Files))
	buffers := make([][]byte, 0, len(req.Files))
	defer func() {
		for _, buf := range buffers {
			clear(buf)
		}
	}()
	for rel, content := range req.Files {
		absPath := filepath.Join(virtualRoot, filepath.FromSlash(rel))
		buf := []byte(content)
		buffers = append(buffers, buf)
		overlay[absPath] = load.FromBytes(buf)
	}

	cfg := &load.Config{
		Dir:        virtualRoot,
		ModuleRoot: virtualRoot,
		Overlay:    overlay,
		Registry:   registry,
		Package:    req.PackageName,
		Env:        []string{},
	}

	loaded := load.Instances([]string{"."}, cfg)
	if len(loaded) == 0 {
		return evalOutcome{errCode: ErrorCodeLoadInstance, errMsg: "no CUE instances found"}
	}

	var target *build.Instance
	for _, inst := range loaded {
		if inst.Err != nil {
			msg := strings.ReplaceAll(cueerrors.Details(inst.Err, nil), virtualRoot, "<vault>")
			return evalOutcome{errCode: ErrorCodeLoadInstance, errMsg: strings.TrimSpace(msg)}
		}
		if req.PackageName != "" && inst.PkgName != req.PackageName {
			continue
		}
		target = inst
		break
	}
	if target == nil {
		return evalOutcome{
			errCode: ErrorCodeLoadInstance,
			errMsg:  fmt.Sprintf("no CUE instance matching package %q", req.PackageName),
		}
	}

	ctx := cuecontext.New()
	v := ctx.BuildInstance(target)
	if err := v.Err(); err != nil {
		msg := strings.ReplaceAll(cueerrors.Details(err, nil), virtualRoot, "<vault>")
		return evalOutcome{errCode: ErrorCodeBuildValue, errMsg: strings.TrimSpace(msg)}
	}
	if err := v.Validate(cue.Final()); err != nil {
		msg := strings.ReplaceAll(cueerrors.Details(err, nil), virtualRoot, "<vault>")
		return evalOutcome{errCode: ErrorCodeBuildValue, errMsg: strings.TrimSpace(msg)}
	}

	budget := &exportBudget{maxBytes: req.MaxOutputBytes}
	clean, err := buildValueClean(v, 0, budget)
	if err != nil {
		return evalOutcome{errCode: ErrorCodeOutputLimit, errMsg: err.Error()}
	}
	rawJSON, err := json.Marshal(clean)
	if err != nil {
		return evalOutcome{errCode: ErrorCodeJSONMarshal, errMsg: fmt.Sprintf("failed to marshal value: %v", err)}
	}
	defer clear(rawJSON)

	out := OverlayResult{
		Instances: map[string]json.RawMessage{
			".": json.RawMessage(rawJSON),
		},
	}
	outBytes, err := json.Marshal(out)
	if err != nil {
		return evalOutcome{errCode: ErrorCodeJSONMarshal, errMsg: fmt.Sprintf("failed to marshal result: %v", err)}
	}
	if len(outBytes) > req.MaxOutputBytes {
		clear(outBytes)
		return evalOutcome{
			errCode: ErrorCodeOutputLimit,
			errMsg:  fmt.Sprintf("CUE output exceeds limit (%d bytes)", req.MaxOutputBytes),
		}
	}
	return evalOutcome{data: outBytes}
}

//export cue_eval_overlay
func cue_eval_overlay(requestJSON *C.char) *C.char {
	var result *C.char
	defer func() {
		if r := recover(); r != nil {
			result = makeErrorResponse(ErrorCodePanicRecover, fmt.Sprintf("internal panic: %v", r))
		}
	}()

	if requestJSON == nil {
		return makeErrorResponse(ErrorCodeInvalidInput, "request cannot be null")
	}
	n := C.strlen(requestJSON)
	if n > maxRequestBytes {
		return makeErrorResponse(ErrorCodeInvalidInput, "request exceeds maximum size")
	}
	reqBytes := C.GoBytes(unsafe.Pointer(requestJSON), C.int(n))
	var req OverlayEvalRequest
	err := json.Unmarshal(reqBytes, &req)
	clear(reqBytes)
	if err != nil {
		return makeErrorResponse(ErrorCodeInvalidInput, fmt.Sprintf("invalid overlay request JSON: %v", err))
	}

	if req.TimeoutMs <= 0 {
		req.TimeoutMs = defaultTimeoutMs
	} else if req.TimeoutMs > maxTimeoutMs {
		req.TimeoutMs = maxTimeoutMs
	}
	if req.MaxOutputBytes <= 0 {
		req.MaxOutputBytes = defaultMaxOutputBytes
	} else if req.MaxOutputBytes > maxAllowedOutputBytes {
		req.MaxOutputBytes = maxAllowedOutputBytes
	}

	done := make(chan evalOutcome, 1)
	go func(r OverlayEvalRequest) {
		defer func() {
			if rec := recover(); rec != nil {
				done <- evalOutcome{
					errCode: ErrorCodePanicRecover,
					errMsg:  fmt.Sprintf("internal panic: %v", rec),
				}
			}
		}()
		done <- evaluateOverlayOnce(r)
	}(req)

	timer := time.NewTimer(time.Duration(req.TimeoutMs) * time.Millisecond)
	defer timer.Stop()

	select {
	case outcome := <-done:
		if outcome.errCode != "" {
			return makeErrorResponse(outcome.errCode, outcome.errMsg)
		}
		defer clear(outcome.data)
		result = makeSuccessResponse(outcome.data, req.MaxOutputBytes)
		return result
	case <-timer.C:
		return makeErrorResponse(
			ErrorCodeTimeout,
			fmt.Sprintf("CUE evaluation timed out after %dms", req.TimeoutMs),
		)
	}
}

func evalOverlayRoundTripForTest(reqJSON string) string {
	cReq := C.CString(reqJSON)
	defer C.free(unsafe.Pointer(cReq))
	cResp := cue_eval_overlay(cReq)
	if cResp == nil {
		return ""
	}
	defer cue_free_string(cResp)
	return C.GoString(cResp)
}

func main() {}
