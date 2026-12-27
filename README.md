<p align="center">
  <img src="frontend/public/logos/onebrain-logo.png" width="88" alt="OneBrain app icon">
</p>

<h1 align="center">OneBrain Rooms</h1>

<p align="center">
  <b>One memory for all your coding agents — and automatic failover when a subscription hits its limit.</b><br>
  Claude Code, Codex, Gemini CLI, DeepSeek Harness and Antigravity work in one local Mac group chat.<br>
  When Claude runs out of quota, Codex or Gemini picks up mid-task — and already knows everything your team decided.<br>
  Each agent reads only what is new to it: <b>80.9% fewer input tokens</b> on 100-turn threads, on the subscriptions you already pay for.
</p>

<p align="center">
  <a href="https://github.com/0xTaoZ/onebrain-rooms/releases/latest"><b>Download for Apple Silicon</b></a>
  · <a href="#install">Install</a>
  · <a href="#whats-new-in-v02">What's new in v0.2</a>
  · <a href="#compare-workflows">Compare</a>
  · <a href="#the-numbers">Token benchmark</a>
  · <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center">English · <a href="README.zh-CN.md">简体中文</a> · <a href="README.de.md">Deutsch</a></p>

<p align="center">
  <a href="https://github.com/0xTaoZ/onebrain-rooms/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/0xTaoZ/onebrain-rooms?style=flat-square&color=1d1d1f"></a>
  <img alt="macOS Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-1d1d1f?style=flat-square&logo=apple">
  <a href="https://github.com/0xTaoZ/brain-recall"><img alt="Memory: brain-recall" src="https://img.shields.io/badge/memory-brain--recall-1d1d1f?style=flat-square"></a>
  <a href="LICENSE"><img alt="License Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-1d1d1f?style=flat-square"></a>
</p>

<p align="center">
  <a href="docs/assets/demo/onebrain-walkthrough.mp4"><img src="docs/assets/demo/onebrain-walkthrough.gif" width="920" alt="OneBrain Rooms walkthrough: create a group, ask five agents at once, Claude builds, Codex reviews, Gemini records the decision in the team brain"></a><br>
  <a href="docs/assets/demo/onebrain-walkthrough.mp4">Watch in HD</a>
</p>

## What's new in v0.2

- **Cross-vendor quota auto-failover.** Track live quota across providers via local CLI probes, streaming rate-limit detection and learned rolling windows. Set per-member fallback chains across **vendor + exact model + thinking effort** (trigger on limit or preemptively above a threshold). When one subscription stalls, the next agent takes over with the same shared memory intact.
- **Two-layer memory powered by [brain-recall](https://github.com/0xTaoZ/brain-recall).** Built on [Raw-RAG](https://arxiv.org/abs/2610.30755): git-backed team Markdown rules (hot layer) paired with local SQLite FTS5 trigram raw evidence search (`⌘K` cold layer). Zero extra LLM rewrite calls, zero data leaving your machine, 16 built-in secret-redaction rules, and one-click history import from existing Claude Code, Codex and Gemini CLI sessions. On `brain-recall`'s real-history benchmark (305 sessions + 130 memory files), two-layer recall answered **28 of 29** past-work questions in **~2,000 tokens** versus **17 of 29** with built-in memory.
- **Precision models & expanded CLIs.** Automatically discovers exact versioned Claude models (e.g. `claude-opus-4-6`, `claude-sonnet-4-6`), native DeepSeek Harness (`dsh`), and Antigravity CLI (`agy`), plus direct manual exact model ID input.
- **Inline diff review & parallel compare.** Leave line-level annotations in the Diff tab and send them straight back to an agent to fix; compare `@all` replies side by side and adopt the best one; stay unblocked remotely with focus-aware macOS approval notifications and Tailscale WebSocket resume.

## What you get

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/team-brain.png" alt="Team brain page showing a decision file, who wrote it and its token cost"><br>
      <b>Two-layer memory, every vendor</b><br>
      <sub>Git-versioned team rules + local SQLite FTS5 raw evidence search (<a href="https://github.com/0xTaoZ/brain-recall">brain-recall</a>). Import your past sessions so new groups never start blank.</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/token-chart-en.svg" alt="Input tokens over 100 turns: 649k when rereading history, 124k with OneBrain"><br>
      <b>80.9% fewer tokens on long threads</b><br>
      <sub>Each agent reads only what is new to it. Measured, and you can rerun the test.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/group-chat.png" alt="Claude, Codex and Gemini handing work to each other in one group chat"><br>
      <b>Every CLI, one thread — with failover</b><br>
      <sub><code>@</code> one agent, <code>@all</code> to compare answers side by side, or let quota auto-failover hand off seamlessly when a provider hits its limit.</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/welcome.png" alt="Welcome screen listing the coding agents found on this Mac"><br>
      <b>Ready in a minute</b><br>
      <sub>Finds Claude Code, Codex, Gemini CLI, DeepSeek Harness, Antigravity and more on your Mac. No API keys, your own subscriptions.</sub>
    </td>
  </tr>
</table>

- **Safe to leave running.** Every agent run can be undone, and undo warns before overwriting your later edits. Commands that write outside the project or rewrite history are flagged on the approval card and can never be allowed permanently. Scheduled runs keep the same approvals.
- **Listen instead of read.** Replies can be read aloud as they stream, with macOS voices (Siri included) or, if you run [Voicebox](https://voicebox.sh), your own cloned voice. You set how technical terms are said, and any reply or script can be saved as WAV with SRT subtitles. Muted each time the app opens.

## Install

| | One-line install (recommended) | Download the `.dmg` | Homebrew Cask |
| --- | --- | --- | --- |
| **How** | Paste into Terminal:<br>`curl -fsSL https://raw.githubusercontent.com/0xTaoZ/onebrain-rooms/main/install.sh \| bash` | Download `OneBrain_x.y.z_aarch64.dmg` from [Releases](https://github.com/0xTaoZ/onebrain-rooms/releases/latest), open it, drag **OneBrain** into **Applications** | Local formula included at [`Casks/onebrain.rb`](Casks/onebrain.rb):<br>`brew install --cask ./Casks/onebrain.rb` |
| **First launch** | Opens right away. | If macOS blocks it, open **System Settings → Privacy & Security** and click **Open Anyway**. If it says the app is damaged: `xattr -dr com.apple.quarantine /Applications/OneBrain.app`<br>Step by step with screenshots: [Read me first](docs/install/OneBrain-Read-Me-First.pdf) (also inside the DMG). | Same macOS Gatekeeper notes apply on unsigned builds. |
| **Needs** | A Mac with Apple Silicon (M1 or later) and at least one coding CLI you are signed in to (e.g. Claude Code, Codex, Gemini CLI, `dsh`, `agy`) | Same | Same |

OneBrain runs the CLIs you already have, with your own subscriptions. It never sees your keys. The app shows up as **OneBrain** in Applications.

**First chat:** the welcome screen lists the agents it found on your Mac. Create a group (a chat group, or a project group tied to a code folder), import your past sessions into the Brain if you want instant context, then click one of the sample messages or write your own.

## Compare workflows

| Project | Where it runs | Claude + Codex | Cross-vendor quota failover | Two-layer shared memory | File undo | Read cursor per agent | Reproducible token replay |
| --- | --- | :---: | :---: | :---: | :---: | :---: | :---: |
| **OneBrain Rooms** | Local app | ✅ | ✅ | ✅ ([brain-recall](https://github.com/0xTaoZ/brain-recall)) | ✅ | ✅ | ✅ |
| [Orca](https://github.com/stablyai/orca) | Local app | ✅ | — | — | — | — | — |
| [Pachat](https://pachat.ai/use-cases/agent-teams) | Hosted chat | ✅ | — | — | — | — | — |
| [Octo](https://www.mininglamp.com/octo/) | Self-host option | [◐](https://github.com/Mininglamp-OSS/octo-runtime) | — | — | — | — | — |
| [OpenAgents](https://openagents.org/faq) | Self-host option | ✅ | — | — | — | — | — |
| [AionUi](https://github.com/iOfficeAI/AionUi#team-mode--coordinated-multi-agent-collaboration) | Local app | ✅ | — | — | — | — | — |
| [PiBot](https://pibot.space/en/guides/bots-and-roles/#external-agents) | Local app | ✅ | — | — | [✅ macOS](https://github.com/w01fb0ss/PiBot#what-it-does) | — | — |
| [LobeHub](https://github.com/lobehub/lobehub) | Self-host option | ✅ | — | — | — | — | — |
| [Claude Code Agent Teams](https://code.claude.com/docs/en/agent-teams) | Local CLI | ✗ | — | — | — | — | — |

**✅** documented · **◐** documented at the runtime level · **✗** outside the documented product scope · **—** no comparable feature found in the linked docs.

“Claude + Codex” means both can join the same product workspace. “Cross-vendor quota failover” means automatically switching to another vendor/model chain when a subscription hits a limit while keeping shared context. “File undo” covers restoring files changed by an agent run. The [token benchmark](docs/benchmarks/context-tokens.md) is our fixed conversation replay.

## The numbers

<p align="center">
  <img src="docs/assets/token-chart-en.svg" width="840" alt="Cumulative input tokens at 10, 30, 60 and 100 turns. At 100 turns: 649,322 with full-history reread and 123,829 with OneBrain, a reduction of 80.9%; 22.8% versus the prompt-only baseline.">
</p>

Fixed three-agent conversation with one mention per turn. Counts are input tokens from the application’s prompt builder, measured with cl100k.

| Turns | Prompt + history reread | OneBrain | Saved vs. rereading | Saved vs. prompt only |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 20,369 | 13,349 | **34.5%** | 16.8% |
| 30 | 90,014 | 37,594 | **58.2%** | 21.8% |
| 60 | 268,112 | 73,399 | **72.6%** | 23.6% |
| 100 | 649,322 | 123,829 | **80.9%** | 22.8% |

A reviewer joining at 100 turns starts with 1,775 input tokens versus 11,528 when rereading history. These are benchmark measurements, not provider bills.

[Method](docs/benchmarks/context-tokens.md) · [brain-recall recall benchmark](https://github.com/0xTaoZ/brain-recall#benchmarks)

## A closer look

<p align="center">
  <a href="docs/assets/demo/hd/onebrain-work-hd.mp4"><img src="docs/assets/demo/onebrain-work.gif" width="920" alt="Work mode: the lead drafts a plan, you approve it, steps run and another vendor reviews them"></a><br>
  <b>Work mode</b> · <sub>Describe the whole job. The lead plans who does what, Codex reviews, and you give the final OK.</sub>
</p>

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/assets/demo/hd/onebrain-members-hd.mp4"><img src="docs/assets/demo/onebrain-members.gif" alt="Members panel with each agent's model, Codex quota and a six-month activity heatmap"></a><br>
      <b>Who is busy, on what model</b><br>
      <sub>Each member shows its exact model, live quota left, failover chain and six-month activity heatmap.</sub>
    </td>
    <td width="50%" valign="top">
      <a href="docs/assets/demo/hd/onebrain-brain-hd.mp4"><img src="docs/assets/demo/onebrain-brain.gif" alt="Team brain page: decisions, who wrote them, older versions and full-text search"></a><br>
      <b>The two-layer team brain</b><br>
      <sub>Every rule change shows author provenance and staleness; raw session evidence searches locally in milliseconds.</sub>
    </td>
  </tr>
</table>

<sub>HD video: <a href="docs/assets/demo/hd/onebrain-work-hd.mp4">Work mode</a> · <a href="docs/assets/demo/hd/onebrain-members-hd.mp4">Who is busy, on what model</a> · <a href="docs/assets/demo/hd/onebrain-brain-hd.mp4">The team brain</a></sub>

## The team brain (Two-Layer Raw-RAG)

Vendor memories stay with their vendor: what Claude learns, Codex never sees. OneBrain keeps one shared memory for the whole team with two layers, integrating our standalone open-source engine [brain-recall](https://github.com/0xTaoZ/brain-recall):

- **Hot layer (`~/OneBrain/brain`, Markdown + git).** Follows the `AGENTS.md` convention so every vendor CLI reads it directly. After each run, changes are committed with the agent as author, with provenance badges, staleness checks, and one-click version restore.
- **Cold evidence layer (local SQLite FTS5 trigram).** Indexes verbatim past sessions and memory files on disk with zero LLM rewrite calls — press `⌘K` anywhere to recall exact excerpts and insert them into the conversation.
- **No cold start, no secret leaks.** Import existing Claude Code, Codex and Gemini CLI histories in one click; 16 built-in redaction rules scrub keys and tokens before writing.

## How it works under the hood

```text
  Claude Code    Codex    Gemini CLI    DeepSeek (dsh)    Antigravity (agy)
       │           │           │              │                   │
       └───────────┴───────────┼──────────────┴───────────────────┘
                               ▼
       ┌──────────────────────────────────────────────────────────┐
       │                     OneBrain Rooms                       │
       │  • incremental read cursor per agent (-80.9% tokens)     │
       │  • 3-tier quota engine + cross-vendor auto-failover      │
       │  • git checkpoint per run (safe conflict-checked undo)   │
       │  • inline diff annotations & side-by-side @all compare   │
       └───────────────────────────┬──────────────────────────────┘
                                   ▼
       ┌──────────────────────────────────────────────────────────┐
       │          Two-Layer Shared Memory (brain-recall)          │
       │  Hot:  ~/OneBrain/brain  (Markdown + git provenance)     │
       │  Cold: SQLite FTS5 trigram raw evidence + 16 redact rules│
       └──────────────────────────────────────────────────────────┘
```

| Mechanism | What happens in the app |
| --- | --- |
| [Incremental prompts](crates/services/src/services/chat_runner/prompting.rs) | The runner records a read cursor for each agent session. It checks the stable prefix and sends only messages after the last entry the agent saw. |
| [Quota & auto-failover](crates/services/src/services/chat_runner/failover.rs) | [3-tier quota tracking](crates/services/src/services/quota.rs) combines CLI probes, live rate-limit signal classification and learned windows to switch to the next configured vendor/model/effort chain automatically. |
| [Two-layer team brain](crates/services/src/services/brain.rs) | Git-tracked Markdown rules paired with [local FTS5 raw evidence recall](crates/services/src/services/brain_recall.rs), [session history import](crates/services/src/services/brain_import.rs) and [16-rule secret redaction](crates/services/src/services/brain_redact.rs). |
| [Git checkpoints](crates/git/src/checkpoint.rs) | The app can roll back files touched by a run. Later edits to those files trigger a conflict check before undo writes anything. |
| [Scheduled chat tasks](crates/services/src/services/scheduler/mod.rs) | The scheduler claims a due job before posting through the normal group-chat path, where the same approval rules apply. |

## Why I built it

I use several coding agents on the same task. Most of what they cost went into reading the same history again and again, getting a second opinion meant copying diffs between terminals, and hitting a rate limit on one subscription stopped the work cold. OneBrain puts them in one chat, gives each one only what it has not seen, keeps what the team decides in a two-layer memory every vendor reads, and hands off automatically when a quota runs out.

Keeping the team's memory in plain files that agents edit themselves was inspired by Lauren Tan's [brainmaxxing](https://github.com/poteto/brainmaxxing); the verbatim two-layer evidence recall follows [Raw-RAG](https://arxiv.org/abs/2610.30755) via [brain-recall](https://github.com/0xTaoZ/brain-recall).

## Build from source

Rust (Axum, SQLx, SQLite), React and TypeScript, Tauri.

```sh
pnpm install
pnpm run check
cargo test --workspace
```

## Follow the project

Star OneBrain Rooms to follow its development, check out [brain-recall](https://github.com/0xTaoZ/brain-recall) for the standalone CLI/MCP memory engine, or tell us what happened in your first group on [GitHub Issues](https://github.com/0xTaoZ/onebrain-rooms/issues).

---

<sub>Apache License 2.0. Built on OpenTeams (Apache-2.0); see NOTICE.</sub>
