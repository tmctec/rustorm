package app

import (
	"encoding/json"
	"sync"
	"time"

	"github.com/tmctec/rustorm/tui/internal/rpc"
)

// probeRun is a probing rpc request running off the UI: its events land
// in a queue Tick drains, and its response ends it.
type probeRun struct {
	id    int
	view  modeKind
	total int
	done  int

	mu     sync.Mutex
	queue  []rpc.Event
	resp   <-chan rpc.Response
	final  *rpc.Response
	onDone func(rpc.Response)
}

func (a *App) startProbe(view modeKind, method string, params map[string]any, onDone func(rpc.Response)) *probeRun {
	p := &probeRun{view: view, onDone: onDone}
	id, resp := a.core.c.Send(method, params, func(e rpc.Event) {
		p.mu.Lock()
		p.queue = append(p.queue, e)
		p.mu.Unlock()
	})
	p.id, p.resp = id, resp
	a.probe = p
	return p
}

// abandonProbe cancels the running probe: no further probe starts, the
// running ones end within their bound, and their results are dropped.
func (a *App) abandonProbe() {
	if a.probe == nil {
		return
	}
	a.core.c.Cancel(a.probe.id)
	p := a.probe
	a.probe = nil
	// Drain the response in the background so the request ends cleanly.
	go func() { <-p.resp }()
}

// probing is true while view's probe runs.
func (a *App) probing(view modeKind) bool { return a.probe != nil && a.probe.view == view }

// stopProbe ends the running probe, drops its results and turns probing
// on open off.
func (a *App) stopProbe() {
	a.abandonProbe()
	a.autoProbe = false
	a.info("Probes stopped; nothing written. Press T to probe on open again.")
}

// toggleAutoProbe switches probing on open. True when it is on, so the
// open view probes now.
func (a *App) toggleAutoProbe() bool {
	a.autoProbe = !a.autoProbe
	if a.autoProbe {
		a.info("Probe with ssh on open: on.")
	} else {
		a.info("Probe with ssh on open: off.")
	}
	return a.autoProbe
}

const probesRunning = "Probes are running. Wait for them, or press Esc to abandon them."

// Tick takes the probe events and results that landed into the open view.
// True when the screen changed. The event loop calls it between keys.
func (a *App) Tick() bool {
	p := a.probe
	if p == nil {
		return false
	}
	p.mu.Lock()
	events := p.queue
	p.queue = nil
	p.mu.Unlock()
	changed := false
	for _, e := range events {
		changed = true
		a.probeEvent(p, e)
	}
	select {
	case r := <-p.resp:
		// Events written before the response are already queued.
		p.mu.Lock()
		rest := p.queue
		p.queue = nil
		p.mu.Unlock()
		for _, e := range rest {
			a.probeEvent(p, e)
		}
		a.probe = nil
		if p.onDone != nil {
			p.onDone(r)
		}
		return true
	default:
	}
	return changed
}

// WaitProbes ticks until no probe runs or timeout passes; true when none
// runs.
func (a *App) WaitProbes(timeout time.Duration) bool {
	deadline := time.Now().Add(timeout)
	for a.probe != nil && time.Now().Before(deadline) {
		if !a.Tick() {
			time.Sleep(5 * time.Millisecond)
		}
	}
	return a.probe == nil
}

func (a *App) probeEvent(p *probeRun, e rpc.Event) {
	if e.Kind == "probe_start" {
		var d struct {
			Total int `json:"total"`
		}
		json.Unmarshal(e.Data, &d)
		p.total = d.Total
		return
	}
	if e.Kind != "probe" {
		return
	}
	switch a.mode.kind {
	case modeCleanup:
		if p.view == modeCleanup {
			a.mode.cleanup.event(p, e.Data)
		}
	case modeConflicts:
		if p.view == modeConflicts {
			p.done++
		}
	case modeCombine:
		if p.view == modeCombine {
			p.done++
		}
	}
}
