# Deferred

What the observation layer and the Ask panel leave for later, and why.

## Archived

Findings (marks, regions, observations, the Findings panel, A / B / K / N / O) and Ask (the Ask panel, / and V) are archived: `wsi_control::archive::{FINDINGS, ASK}` are `false`. The app hides them, the control socket refuses their commands and `eosin mcp` leaves out their tools. Their code, tests and saved files stay. The silent capture log still records. Set a flag to `true` to bring a part back.

## Observation layer

- **Earlier reads aren't loaded.** Each launch starts a new capture log (`capture/read-<unix>-<pid>.json`); the steps agents get cover this session only. Loading a slide's earlier logs needs a per-slide index of reads.
- **No export.** The log follows the `CaptureLog` 0.1 shape (`spec`, `session`, `events`, `truncated`) and the `pcot-draft-1` / `steps-draft-2` rules, but nothing uploads it. An upload would need the user's consent and IDs only, never patient text or images.
- **Nobody is asked why they looked.** A dwell prompt was left out on purpose: the reason for a look is inferred from the steps by the agent, so the viewer never interrupts the read.
- **Reasoning for steps** (Pathology-CoT's VLM-drafted, pathologist-reviewed text) isn't generated; steps carry the command (`<10x-inspect>`) only.

## Ask

- **Threads live in memory.** They go when the app quits.
- **One question at a time.** A second waits until the first is answered or stopped.
- **No streaming.** An answer shows when it's complete.

## Voice

- Hold-to-talk was built against Hex's documented CLI (`hex dictation start`, then `stop --print` or `cancel`, in order on one thread per take; exit 3 not running, 4 no speech). The order is tested against a stand-in `hex`; a live run with Hex open hasn't been done.

## Agents

- **The MCP server has a view of its own** (`apps/cli/src/desk.rs`) for when the app is closed. `eosin ctl` and `eosin open` still need the app, since each call is a process of its own.
- **Screen captures ask once per session.** An agent's `screenshot` or `export` waits until the reader allows it; the answer isn't remembered across launches, and there is no way to take it back before quitting.
- **Views an agent moves are tagged** (`"driver": "agent"` on `view` events) until the reader's next input, and the steps leave them out. Other readers of `steps-draft-2` logs may not know the tag yet and would count them.
