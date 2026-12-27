# Changelog

All notable changes to **OneBrain Rooms** are documented in this file.

## [Unreleased]

### Read aloud
- **Speaker switch next to the message box**: muted by default, and muted again each time the app opens, so sound left on at home does not follow you to the office ("Muted when the app opens" turns this off). Muting stops at once: playback, audio still being generated and everything queued; audio that arrives later is dropped, and nothing is generated while muted.
- **Read-aloud button and auto-read, set separately** (Settings → Integrations → Read aloud): the button on each reply reads that reply. Auto-read (off by default) reads only new replies in the open chat, one reply after another; it never reads history, replies that began before it was switched on or the chat was opened, or replies that came in while muted.
- **Three engines**: macOS speech (default voice Meijia, Taiwanese Mandarin; any installed voice can be picked) starts at the first sentence while a reply streams; Voicebox 0.6B (faster) and 1.7B (better) read in your cloned voice once a reply is complete. The chosen Voicebox model size is always sent, so Voicebox no longer switches models on its own.
- **Siri voices and no pauses between sentences**: "System voice (incl. Siri)" uses the voice chosen in System Settings > Accessibility > Spoken Content, the only way a Siri voice can be used. The next sentence is generated while the current one plays, and the installed-voice list is cached, so sentences follow each other without a gap.
- **Only what is sent to you, read cleanly**: auto-read skips what members send each other (reviews, handoffs), deciding while a reply streams, so nothing meant for another member is read first; the button on a reply still reads anything. Tables, commit hashes and the opening `@member` are skipped, web addresses are read as their site and file paths as their file name, and short sentences after the first are read together for fewer pauses.
- **Voicebox reads as a reply streams**: the first sentence is read at once, then a sentence or two at a time (40+ characters), each generated while the one before plays, instead of waiting for the whole reply. Replies and scripts longer than 5000 characters are read to the end: the limit now applies to each request, and a sentence over 200 characters is cut (after a comma when it can be).
- **Speed 1.0x to 1.5x**: applies at once, also to what is playing, for both engines.
- **Pronunciation dictionary** (Settings → Integrations → Read aloud → Pronunciation): terms are said as you set them, for every engine, starting with STM32 ("S T M 三十二"), MOSFET and I²C; each entry can be edited, tested, removed or restored to the defaults. A term counts only as a whole word with matching case, so STM32 leaves STM32F4 alone, and the longer term wins. All-capital words of 2 to 5 letters (LDO, UART, PCB, BOM) are spelled letter by letter unless turned off. The dictionary is shared with LAN devices, and editing it stops what is being read.
- **Save as audio with subtitles, for voice-overs**: a button on each reply, and "Save a script as audio" in Settings → Integrations → Read aloud for pasted talks or scripts, render the text with the chosen engine, voice and pronunciation dictionary into one WAV plus an SRT subtitle file (one cue per sentence, as written, timed by the real audio). Long sentences are cut by their spoken length and never inside a dictionary term. On this Mac both files go to Downloads under the same name, never replacing a file, with a preview (only while sound is on; muting stops it) and "Show in Finder" for scripts; on LAN access the browser downloads them, and the server refuses to write for LAN devices. Progress is shown and the export can be cancelled; sound may stay off. Audio is saved at 1.0x.
- **Settings kept across restarts**: engine, voice, speed and auto-read are saved by OneBrain itself. The app's server takes a new port on every launch, so the page's own storage started empty each time and these settings fell back to their defaults (auto-read off) after every restart. Mute and the launch mute stay per device (the app, or a browser on LAN access), so a phone never makes the Mac start out loud; mute still resets on each launch unless turned off.
- **Audio stays with you**: speech is rendered on the computer running OneBrain and played by the browser you are using, so on LAN access a phone plays it and the host's speaker stays silent. macOS speech gets the text on stdin and only installed voice names, with no shell; Voicebox is called on loopback only and never through a system proxy.

## [0.2.3] - 2026-12-05

### Fixes
- **App starts on Macs without Homebrew libgit2** ([#42](https://github.com/0xTaoZ/onebrain-rooms/issues/42)): releases 0.1.8 to 0.2.1 linked the build machine's `/opt/homebrew/opt/libgit2/lib/libgit2.1.9.dylib`. On a Mac without that file the backend stopped before it started, and the app reported that no agents were found. libgit2 is now built into the backend, and release builds fail if the backend links any library outside macOS itself.
- **Claude Code and Codex run without Node**: when `npx` is not installed, the app now runs your own `claude` or `codex` instead of reporting the agent as not runnable. With Node installed, the tested pinned versions are still used.
- **Agents found with unusual shell profiles**: the app reads PATH from your login shell more robustly. It now handles profiles that print banners, wait for input, start background jobs, take up to 10 seconds, only run in interactive shells, or call `exit`.
- **Startup failure is shown**: if the backend stops while the app is starting, a dialog shows the exit reason and the last error lines instead of an endless loading screen.
- **Homebrew cask**: removed `auto_updates`, so `brew upgrade` updates OneBrain, and limited the cask to Apple Silicon.

If you installed 0.1.8, 0.2.0 or 0.2.1, install 0.2.3 again by hand: those versions cannot update themselves.

## [0.2.1] - 2026-12-05

### Fixes
- **macOS GUI local CLI & Node discovery (`shell.rs`, `claude.rs`, `codex.rs`)**:
  - Added sentinel-delimited `$PATH` extraction when refreshing from login shells so Oh My Zsh / Powerlevel10k / `.zshrc` stdout output or non-zero plugin hooks never corrupt or discard discovered paths; added `fish` shell support and 30s refresh throttling to prevent repeated shell spawns.
  - Added direct filesystem fallbacks for common tool & version-manager directories (`~/.local/bin`, `~/.nvm/versions/node/*/bin` respecting `alias/default` + descending semver, `~/.fnm`, `~/.volta/bin`, `~/.bun/bin`, `~/Library/pnpm`, `~/.npm-global/bin`, `~/.yarn/bin`, `~/.n/bin`, `~/.nodenv/shims`, `~/.asdf/shims`, `~/.local/share/mise/shims`, `~/.pyenv/shims`, `~/.cargo/bin`, `/opt/homebrew/bin`, `/usr/local/bin`).
  - Expanded Claude Code and Codex availability checks to detect `~/.claude/.claude.json` and direct `claude` / `codex` executables on `PATH`.

## [0.2.0] - 2026-12-05

**Claude hit its limit? Codex or Gemini picks up mid-task — and already knows everything your team decided.**

### Quota Engine & Cross-Vendor Auto-Failover
- **3-tier adaptive quota tracking** (`runtime_quota_state`, `quota.rs`): combines local CLI quota probes, real-time streaming rate-limit/quota signal detection (`api_errors.rs`), and learned rolling window estimates across providers.
- **2D automatic failover chains** (`failover.rs`, `AgentProfileSheet.tsx`): configure per-member fallback steps across **runner + exact model + thinking effort**, with **Auto on limit** or **Preemptive** threshold switching.
- **Header Quota Pill & Quota Overview drawer** (`PaperChatHeader.tsx`, `QuotaOverviewSheet.tsx`, `QuotaBars.tsx`): shows tightest quota first, turns amber above 80% usage, and opens a full multi-provider usage breakdown in one click.

### Two-Layer Shared Memory (Powered by [brain-recall](https://github.com/0xTaoZ/brain-recall))
- **Two-layer Raw-RAG architecture** (inspired by [Raw-RAG, arXiv:2610.30755](https://arxiv.org/abs/2610.30755) and integrated from [0xTaoZ/brain-recall](https://github.com/0xTaoZ/brain-recall)):
  - **Hot layer:** git-versioned Markdown rules and decisions (`~/OneBrain/brain`) with author provenance, staleness tracking, and one-click version restore.
  - **Cold evidence layer** (`brain_recall.rs`): local SQLite FTS5 (trigram) raw session and memory search with zero extra LLM rewrite calls and zero data leaving the machine.
- **Global Quick Recall (`⌘K`)** (`RecallQuickSheet.tsx`, `BrainPage.tsx`): search raw past evidence across sessions and insert verbatim excerpts directly into the current thread.
- **One-click session history import** (`brain_import.rs`): import existing Claude Code, Codex, and Gemini CLI histories into the shared brain so new groups never start cold.
- **Built-in write redaction** (`brain_redact.rs`): 16 local secret-redaction rules scrub API keys, tokens, and private credentials before memory writes or imports.

### Precision Model Discovery & Expanded CLI Support
- **Claude Code versioned model discovery** (`model_catalog.rs`, `model_choice.rs`): extracts exact numbered models (e.g. `claude-opus-4-6`, `claude-sonnet-4-6`) from local Claude config caches, settings, and recent sessions, merged cleanly with runtime discovery.
- **Native DeepSeek Harness (`dsh`) support** (`deepseek_harness.rs`): supports native `dsh --profile acp`, `~/.dsh/.credentials.yaml` auth detection, and local profile/audit model discovery alongside legacy checkout paths.
- **Antigravity CLI (`agy`) executor** (`antigravity.rs`): full ACP stdio runtime support (`agy acp --stdio`), `agy models` parsing, reasoning effort forwarding (`low`–`max`), and frontend branding/install guidance.
- **Manual exact model ID input** (`AgentProfileSheet.tsx`): select from discovered models or type any exact model ID directly.

### Review, Comparison & Remote Workflow
- **Inline Diff line annotations** (`DiffViewTab.tsx`, `diffAnnotations.ts`): comment on specific changed lines in the diff view and dispatch annotations straight back to an agent to fix.
- **Side-by-side `@all` compare deck** (`FreeChatWorkspace.tsx`, `compareReplies.ts`): compare parallel replies from multiple agents side by side and adopt the strongest answer.
- **Focus-aware macOS notifications**: native desktop notifications when an agent waits for approval, focusing the target room on click.
- **Tailscale remote/mobile WebSocket resume**: automatic state catch-up when reconnecting from a phone or remote browser over Tailscale.
- **Homebrew Cask formula** (`Casks/onebrain.rb`): added macOS Cask definition for repeatable desktop installs.

## [0.1.8] - 2026-11-29
- Styled macOS DMG packaging (`create-dmg`), installer read-me guide, and initial stability fixes for legacy config analytics and error-reporting defaults.
