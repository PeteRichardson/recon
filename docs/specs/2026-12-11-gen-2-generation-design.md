# Gen 2 generation — design

**Date:** 2026-12-11
**Status:** draft on branch `exp/475-openai-model`, pending Pete Richardson's review. The decision to suspend Gen 1 and build a provider-backed replacement is recorded on #475 (comments of 2026-12-11).
**Terms:** *request line*, *checks*, *generated filter*, *prompt* and *request*, as `CONTEXT.md` defines them.

## 1. Why this document

Gen 1 generation (#319–#322) asks Apple's on-device model for a pattern,
in the filter editor's request line. #475 reviewed why the feature failed
in practice, and the review produced measurements instead of opinions.

### The benchmark

Seven cases on real deployment logs (`/Volumes/Disk8/data/afewlogs/`), each
with a request in plain language and must-match / must-not-match marks. The
verdict rules were set before the run: a pattern **passes usefully** when it
passes every check and matches between the expected count and three times
it; **passes weakly** when it passes the checks but the count is outside
that band; **fails** when no pattern passes in three tries. The bench lives
as an ignored test, `generate::live_bench::bench_wide_475` on
`exp/475-openai-model`.

| Backend | baseline | phrase marks on | temperature 1.0 |
|---|---|---|---|
| On-device (Apple, Gen 1) | 1 useful, 1 weak, 5 fail | 0–1 useful | 0 useful, 4 fail |
| Local Qwen4-35B-A3B (OpenAI protocol) | 6 useful, 1 weak, 0 fail | 7 useful, 0 fail | — |

Every pass on the stronger backend was on the first try. The one weak
baseline pass (two of three "skipping" variants) became exact with phrase
marks. The on-device model's failures repeat across runs and share four
pathologies: literal characters read as regex syntax (`argument(s):`),
overfitting to marked values (hardcoded step names, robot arguments),
variant overfitting (one of three lidar failure messages), and repetition
(the last try frequently identical to the second).

### The oracle

For each case, the pattern a strong model should write from the *same
request text and marks* the on-device model receives, run through the real
`verify` and the same band: **7/7 pass usefully, exact counts**. The cases
are winnable from the information given. The failure is the model's regex
ability, not the task, the checks, or the prompt. (Caveat: the oracle
patterns were written by an assistant, not by a blind API call.)

### The decision

Suspend Gen 1 as the offered feature; build Gen 2: generation through an
LLM provider the user configures. The harness levers are spent — phrase
marks are neutral-to-harmful on the weak model, temperature adds noise, and
richer retry feedback (also on the branch) changed the shape of the
attempts without changing the outcome. What moves the number is the model.

## 2. What does not change

The architecture of Gen 1 was sound and stays:

- **The `Model` trait** (`available`, `generate`, `consolidate`) is the
  seam. Gen 1's `foundation` module and Gen 2's `providers` module are two
  implementations of it. The editor does not know which it talks to.
- **The request line, the verify loop, the checks, the examples and
  `generated_from`** are model-agnostic. They work unchanged with a new
  backend.
- **The checks are the authority.** A pattern is shown only when it
  compiles and passes every mark. This holds for any model.

## 3. Protocols: two, natively

The wild settles on two wire protocols, and recon speaks both:

| | OpenAI Chat Completions | Anthropic Messages |
|---|---|---|
| Endpoint | `POST {base}/chat/completions` | `POST {base}/messages` |
| Auth | `Authorization: Bearer` | `x-api-key` + `anthropic-version` |
| System prompt | a message with role `system` | a top-level `system` parameter |
| Max tokens | optional | required (`max_tokens`) |
| Answer | `choices[0].message.content`, a string | `content` blocks; only `type: "text"` blocks are the answer (thinking blocks are not) |
| Errors | `error.message` | `error.message` inside `type: "error"` |

For recon's use case — one-shot generation, a two-line answer, no tools, no
streaming — every difference is a mechanical mapping detail, not a semantic
one. Two pitfalls, both one-liners, both unit-tested on the branch:
`max_tokens` is required, and a thinking-block-only answer is an error, not
an empty pattern.

**Why two and not five.** OpenAI Chat Completions is the lingua franca:
local servers (Ollama, LM Studio, vLLM, llama.cpp server, TGI, LocalAI),
aggregators (OpenRouter, Together, Fireworks, Groq, xAI), most cloud
providers directly, and Google Gemini through its OpenAI-compatible
endpoint. Anthropic is the one big ecosystem that does not speak it. What
is skipped, and why:

- **Gemini native** — its protocol (contents/parts, role `model`) is the
  most different of the three, and irrelevant: its compat endpoint needs no
  native code.
- **OpenAI Responses API** — OpenAI's newer API; Chat Completions remains
  fully supported and is what every compatible server implements.
- **The long tail** (Cohere, Bedrock, Vertex, and whatever appears next) —
  fronted by a proxy that normalizes to OpenAI protocol (LiteLLM,
  OpenRouter). One line of user-side config. Recon does not chase schemas;
  a `Protocol` enum with one mapping per arm is the whole extension story.

## 4. Configuration (Gen 2 work)

The branch hardcodes the configuration; the `[model]` table replaces it,
following the existing mechanism (spec `2026-08-22-configuration-mechanism`,
the `[editor]` and `[clipboard]` precedents):

```toml
[model]
protocol = "openai"        # or "anthropic"
base_url = "http://localhost:8000/v1"
model = ""                 # optional; discovered from the server's list
timeout_s = 300
```

The API key is **not** in the file: `api_key_env = "RECON_LLM_API_KEY"`
names the variable, and the key lives in the environment, as secrets should.
`system()` reads the table, picks the backend, and the feature flags gate
what compiles.

## 5. The build feature

`llm-providers` (renamed from `openai-models` on the branch) compiles the
providers module; `foundation-models` stays for Gen 1 experiments. When
both are on, `system()` prefers the providers. The feature is platform-
neutral: unlike `foundation-models`, it has no target gates, so generation
becomes available on every OS with any OpenAI-compatible or Anthropic
endpoint. CI must build it — today CI builds neither feature (#392), which
is how Gen 1's code rotted unnoticed.

## 6. Hardening (Gen 2 work)

Known gaps, each small, all on the branch's comments or in #475:

- **Availability.** `available()` is hardcoded true; a dead server surfaces
  as a request error after the user types. A probe or a clearer message
  belongs in the editor's request path.
- **Cancel.** ureq blocks; a cancel costs the wait, not correctness (the
  editor drops a cancelled reply). The 300 s timeout is the floor under a
  wedged socket. A remote provider may want a client that stops a request.
- **`--version`.** Reports `foundation-models:` only; it should name the
  active backend.
- **Consolidate.** The save-time prompt consolidation (`consolidate`,
  `PROMPT_INSTRUCTIONS`) is implemented and never exercised. It needs a
  run and a test.
- **Usefulness guard.** The one-mark verbatim pass (a pattern that is one
  marked line copied as it is, matching 1 of 3,337 lines) passed Gen 1's
  checks silently. The blunt guard in `verify` is refused by the existing
  test suite — a pattern equal to a marked line is sometimes right. The
  guard belongs in the editor, where the file is visible. **Decided
  (#696): warn, do not refuse.** A generated pattern that matches only
  the marked lines is shown with a warning — for example `matches only
  your 1 marked line (1 of 3,337)` — and the user accepts or rejects it.
  One line can be sufficient evidence, so the pattern stays available.
  Out of scope: a verbatim copy carrying a timestamp or PID, which
  matches nothing in a different log.
- **Privacy.** A remote endpoint means the file's lines leave the machine —
  these logs carry IPs, hostnames, robot IDs. Gen 1's contract was "nothing
  leaves". Gen 2 is opt-in per configuration, and the docs must say so in
  plain terms.

## 7. Acceptance

The bench is the acceptance test, and it runs any backend because every
case goes through the `Model` trait:

1. The seven cases pass usefully, repeatedly (the weak model's variance is
   why "once" is not a number), on the local server **and** on one remote
   provider (Anthropic, if a key exists; otherwise a cloud OpenAI-protocol
   provider).
2. The editor loop is exercised end to end at least once per protocol:
   request, cancel mid-request, a session's earlier requests riding along,
   and the consolidate-on-save step.
3. CI builds `llm-providers` on Linux, which also proves the platform-
   neutral claim.

### Run against the live Anthropic service (#693)

Criterion 1, on the remote provider, with a real key: the seven cases three
times each, 21 of 21 `PASS-USEFUL`, every case passing at its first try.
`protocol = "anthropic"` against `https://api.anthropic.com/v1`, both with
an explicit `model` and with an empty one, so the model-list discovery ran
too. The consolidate-on-save step of criterion 2 answered over the same
protocol. To repeat the run:

```console
RECON_BENCH_PROTOCOL=anthropic \
RECON_BENCH_BASE_URL=https://api.anthropic.com/v1 \
RECON_BENCH_MODEL=claude-haiku-5-5 \
cargo test --features llm-providers --lib generate::live_bench::bench_stability_475 \
  -- --ignored --nocapture
```

The three wire shapes the mapping depends on — the answer, the error, and
the model list — were confirmed against the service rather than only
against the documentation, and are captured as tests in
`src/generate.rs` (`…_the_live_…`), so a change to the mapping cannot pass
them by matching a hand-written guess. What the run confirmed, and needed
no change: `GET {base}/models` answers `{"data": [{"id": …}]}` with the
same `x-api-key` and `anthropic-version` auth as the answer request; the
answer's `content` array leads with a `thinking` block and holds the answer
in a `text` block; an error is a `type: "error"` envelope around
`error.message`.

## 8. Docs

The framing is a wholesale replacement, not a suspension note: the README
and the book describe provider-backed generation — what it is, the two
protocols, the privacy contract for remote endpoints, and the proxy escape
hatch for anything else. The suspension wording on
`docs/475-suspend-generation` is the fallback if Gen 2 slips past the
window where main still advertises a feature that does not work.

## 9. What was tried and dropped

- **Phrase marks and temperature as harness levers** on the on-device
  model: measured, no gain (the table in §1). Phrase marks stay in the
  product — they are an editor feature users have — but they are not the
  fix.
- **A separate generation tool called from recon.** Recon already spawns
  external processes (command views, editor templates), so it is possible.
  It splits the UX from the checks, which live in the editor, and it would
  duplicate `verify` or call back into recon. The `Model` trait gives the
  same result inside the editor; a separate tool only wins if it brings a
  fundamentally better algorithm, and even then it wraps as a `Model`.
- **A plugin system for protocols.** The catch-up trap. Two native
  protocols plus the proxy story is the whole design.