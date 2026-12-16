// Package rpc is the client side of `rustorm rpc` (docs/cli.md, rpc; D38):
// one child process speaking JSON lines on its stdin and stdout. Every
// rustorm-core operation the TUI runs goes through it.
package rpc

import (
	"bufio"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"time"
)

// Protocol is the rpc protocol version this client speaks.
const Protocol = 1

// Error is a structured error line: the operation refused, a parameter was
// wrong, or the handshake failed.
type Error struct {
	Code    int    `json:"code"`
	Kind    string `json:"kind"`
	Message string `json:"message"`
}

func (e *Error) Error() string { return e.Message }

// IsKind reports whether err is an rpc error of kind.
func IsKind(err error, kind string) bool {
	var e *Error
	return errors.As(err, &e) && e.Kind == kind
}

// Event is one streamed line before a probing request's response.
type Event struct {
	Kind string
	Data json.RawMessage
}

type line struct {
	ID     json.RawMessage `json:"id"`
	Result json.RawMessage `json:"result"`
	Error  *Error          `json:"error"`
	Event  string          `json:"event"`
	Data   json.RawMessage `json:"data"`
}

// Response is the result or the error of one request.
type Response struct {
	Result json.RawMessage
	Err    error
}

type pending struct {
	done   chan Response
	events func(Event)
}

// Client is one running `rustorm rpc`.
type Client struct {
	cmd     *exec.Cmd
	in      io.WriteCloser
	mu      sync.Mutex
	next    int
	waiting map[int]*pending
	closed  bool
	exitErr error
	exited  chan struct{}
	stderr  *strings.Builder
}

// Options name the child: the rustorm binary, the root config and the
// write options.
type Options struct {
	Bin      string
	Config   string
	NoBackup bool
	// Version is the client's version; the handshake refuses another.
	Version string
	// Env is added to the child's environment (KEY=VALUE).
	Env []string
}

// Start runs `rustorm rpc` and greets it. A refused greeting (another
// protocol or version) is returned as an *Error of kind "version".
func Start(o Options) (*Client, error) {
	args := []string{"rpc"}
	if o.Config != "" {
		args = append(args, "--config", o.Config)
	}
	if o.NoBackup {
		args = append(args, "--no-backup")
	}
	cmd := exec.Command(o.Bin, args...)
	cmd.Env = append(os.Environ(), o.Env...)
	in, err := cmd.StdinPipe()
	if err != nil {
		return nil, err
	}
	out, err := cmd.StdoutPipe()
	if err != nil {
		return nil, err
	}
	stderr := &strings.Builder{}
	cmd.Stderr = &lockedWriter{w: stderr}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	c := &Client{cmd: cmd, in: in, waiting: map[int]*pending{}, exited: make(chan struct{}), stderr: stderr}
	go c.read(out)
	params := map[string]any{"protocol": Protocol}
	if o.Version != "" {
		params["version"] = o.Version
	}
	if _, err := c.Call("hello", params); err != nil {
		c.Close()
		return nil, err
	}
	return c, nil
}

type lockedWriter struct {
	mu sync.Mutex
	w  *strings.Builder
}

func (l *lockedWriter) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.w.Write(p)
}

func (c *Client) read(out io.Reader) {
	sc := bufio.NewScanner(out)
	sc.Buffer(make([]byte, 1<<20), 1<<30)
	for sc.Scan() {
		var l line
		if err := json.Unmarshal(sc.Bytes(), &l); err != nil {
			continue
		}
		var id int
		if err := json.Unmarshal(l.ID, &id); err != nil {
			continue
		}
		c.mu.Lock()
		p := c.waiting[id]
		if p != nil && l.Event == "" {
			delete(c.waiting, id)
		}
		c.mu.Unlock()
		if p == nil {
			continue
		}
		if l.Event != "" {
			if p.events != nil {
				p.events(Event{Kind: l.Event, Data: l.Data})
			}
			continue
		}
		if l.Error != nil {
			p.done <- Response{Err: l.Error}
		} else {
			p.done <- Response{Result: l.Result}
		}
	}
	err := c.cmd.Wait()
	c.mu.Lock()
	c.closed = true
	c.exitErr = err
	waiting := c.waiting
	c.waiting = map[int]*pending{}
	c.mu.Unlock()
	msg := strings.TrimSpace(c.stderr.String())
	if msg == "" {
		msg = "rustorm rpc exited"
	}
	for _, p := range waiting {
		p.done <- Response{Err: fmt.Errorf("%s", msg)}
	}
	close(c.exited)
}

// Send writes one request and returns its id and the channel its response
// arrives on. Events streamed for it go to onEvent, on the reader's
// goroutine.
func (c *Client) Send(method string, params any, onEvent func(Event)) (int, <-chan Response) {
	done := make(chan Response, 1)
	c.mu.Lock()
	if c.closed {
		c.mu.Unlock()
		done <- Response{Err: fmt.Errorf("rustorm rpc is not running")}
		return 0, done
	}
	c.next++
	id := c.next
	c.waiting[id] = &pending{done: done, events: onEvent}
	req := map[string]any{"id": id, "method": method}
	if params != nil {
		req["params"] = params
	}
	b, err := json.Marshal(req)
	if err == nil {
		b = append(b, '\n')
		_, err = c.in.Write(b)
	}
	if err != nil {
		delete(c.waiting, id)
		c.mu.Unlock()
		done <- Response{Err: err}
		return id, done
	}
	c.mu.Unlock()
	return id, done
}

// Call sends one request and waits for its response.
func (c *Client) Call(method string, params any) (json.RawMessage, error) {
	_, done := c.Send(method, params, nil)
	r := <-done
	return r.Result, r.Err
}

// Into calls method and decodes the result into out.
func (c *Client) Into(method string, params any, out any) error {
	raw, err := c.Call(method, params)
	if err != nil {
		return err
	}
	if out == nil {
		return nil
	}
	return json.Unmarshal(raw, out)
}

// Cancel asks the server to stop request id: no further probe starts and
// the request answers with what it has.
func (c *Client) Cancel(id int) {
	c.Send("cancel", map[string]any{"request": id}, nil)
}

// Close ends the session: the server exits at the end of its input.
func (c *Client) Close() {
	c.mu.Lock()
	in := c.in
	c.mu.Unlock()
	if in != nil {
		in.Close()
	}
}

// Wait waits for the server to exit after Close.
func (c *Client) Wait() { <-c.exited }

// WaitFor waits at most d for the server to exit after Close. A server
// whose stopped probes are still ending exits on its own.
func (c *Client) WaitFor(d time.Duration) {
	select {
	case <-c.exited:
	case <-time.After(d):
	}
}

// FindBinary finds rustorm: beside the running binary, then $RUSTORM_BIN,
// then on PATH (docs/tui.md). The error is one line naming the fix.
func FindBinary(self string) (string, error) {
	name := "rustorm"
	if isWindows() {
		name += ".exe"
	}
	if self != "" {
		if abs, err := filepath.Abs(self); err == nil {
			if real, err := filepath.EvalSymlinks(abs); err == nil {
				abs = real
			}
			beside := filepath.Join(filepath.Dir(abs), name)
			if isExec(beside) {
				return beside, nil
			}
		}
	}
	if env := os.Getenv("RUSTORM_BIN"); env != "" {
		if isExec(env) {
			return env, nil
		}
		return "", fmt.Errorf("RUSTORM_BIN names %s, which is not an executable rustorm. Point RUSTORM_BIN at the rustorm binary, or unset it.", env)
	}
	if p, err := exec.LookPath(name); err == nil {
		return p, nil
	}
	return "", fmt.Errorf("cannot find rustorm beside rustorm-tui, in RUSTORM_BIN or on PATH. Install rustorm next to rustorm-tui, or set RUSTORM_BIN=/path/to/rustorm.")
}

func isExec(p string) bool {
	st, err := os.Stat(p)
	if err != nil || st.IsDir() {
		return false
	}
	if isWindows() {
		return true
	}
	return st.Mode()&0o111 != 0
}

func isWindows() bool { return os.PathSeparator == '\\' }
