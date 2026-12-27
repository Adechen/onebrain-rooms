<p align="center">
  <img src="frontend/public/logos/onebrain-logo.png" width="88" alt="OneBrain-App-Symbol">
</p>

<h1 align="center">OneBrain Rooms</h1>

<p align="center">
  <b>Ein Gedächtnis für alle deine Coding-Agents — mit automatischem Wechsel, wenn ein Kontingent erschöpft ist.</b><br>
  Claude Code, Codex, Gemini CLI, DeepSeek Harness und Antigravity arbeiten in einem lokalen Gruppenchat auf dem Mac.<br>
  Ist das Claude-Limit erreicht, übernimmt Codex oder Gemini mitten in der Aufgabe — und weiß schon, was das Team entschieden hat.<br>
  Jeder Agent liest nur, was für ihn neu ist: <b>80,9 % weniger Eingabe-Tokens</b> über 100 Runden, mit den Abos, die du schon bezahlst.
</p>

<p align="center">
  <a href="https://github.com/0xTaoZ/onebrain-rooms/releases/latest"><b>Download für Apple Silicon</b></a>
  · <a href="#installation">Installation</a>
  · <a href="#neu-in-v02">Neu in v0.2</a>
  · <a href="#arbeitsabläufe-im-vergleich">Vergleich</a>
  · <a href="#die-zahlen">Token-Benchmark</a>
  · <a href="CHANGELOG.md">Changelog</a>
</p>

<p align="center"><a href="README.md">English</a> · <a href="README.zh-CN.md">简体中文</a> · Deutsch</p>

<p align="center">
  <a href="https://github.com/0xTaoZ/onebrain-rooms/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/0xTaoZ/onebrain-rooms?style=flat-square&color=1d1d1f"></a>
  <img alt="macOS Apple Silicon" src="https://img.shields.io/badge/macOS-Apple%20Silicon-1d1d1f?style=flat-square&logo=apple">
  <a href="https://github.com/0xTaoZ/brain-recall"><img alt="Memory: brain-recall" src="https://img.shields.io/badge/memory-brain--recall-1d1d1f?style=flat-square"></a>
  <a href="LICENSE"><img alt="License Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-1d1d1f?style=flat-square"></a>
</p>

<p align="center">
  <a href="docs/assets/demo/onebrain-walkthrough.mp4"><img src="docs/assets/demo/onebrain-walkthrough.gif" width="920" alt="OneBrain Rooms im Überblick: Gruppe anlegen, fünf Agents gleichzeitig fragen, Claude baut, Codex prüft, Gemini hält die Entscheidung im Team-Gehirn fest"></a><br>
  <a href="docs/assets/demo/onebrain-walkthrough.mp4">In HD ansehen</a>
</p>

## Neu in v0.2

- **Anbieterübergreifendes Kontingent-Failover.** Kombiniert lokale CLI-Abfragen, Live-Rate-Limit-Erkennung und gelernte Zeitfenster. Lege pro Mitglied Ausweichketten über **Anbieter + exaktes Modell + Denkaufwand** fest (bei Limit oder präventiv ab einem Schwellenwert) — der nächste Agent übernimmt mit demselben geteilten Gedächtnis.
- **Zweistufiges Gedächtnis mit [brain-recall](https://github.com/0xTaoZ/brain-recall).** Basierend auf [Raw-RAG](https://arxiv.org/abs/2610.30755): Git-versionierte Team-Regeln in Markdown (heiße Schicht) kombiniert mit lokaler SQLite-FTS5-Trigram-Suche über Original-Verläufe (`⌘K` kalte Schicht). Keine zusätzlichen LLM-Aufrufe, keine Daten verlassen den Rechner, 16 integrierte Redaktionsregeln gegen geleakte Schlüssel und Ein-Klick-Import bisheriger Claude-Code-, Codex- und Gemini-Sitzungen. Im echten Verlaufs-Benchmark von `brain-recall` (305 Sitzungen + 130 Speicherdateien) beantwortete die zweistufige Suche **28 von 29** Fragen mit **~2.000 Tokens** statt **17 von 29** mit eingebautem Speicher.
- **Exakte Modellkennung & neue CLIs.** Erkennt versionierte Claude-Modelle (z. B. `claude-opus-4-6`, `claude-sonnet-4-6`), natives DeepSeek Harness (`dsh`) sowie Antigravity CLI (`agy`) und erlaubt die direkte Eingabe beliebiger Modell-IDs.
- **Diff-Zeilenkommentare & Parallelvergleich.** Kommentiere einzelne Diff-Zeilen direkt zurück an einen Agent; vergleiche `@all`-Antworten nebeneinander und übernimm die beste; bleib unterwegs handlungsfähig dank fokusbewusster macOS-Freigabemeldungen und Tailscale-WebSocket-Wiederaufnahme.

## Was du bekommst

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/team-brain.png" alt="Team-Gehirn mit Entscheidungsdatei, Autor und Token-Kosten"><br>
      <b>Zweistufiges Gedächtnis für alle Anbieter</b><br>
      <sub>Git-versionierte Team-Regeln + lokale SQLite-FTS5-Originalbelege (<a href="https://github.com/0xTaoZ/brain-recall">brain-recall</a>). Importiere alte Sitzungen gegen den Kaltstart.</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/token-chart-de.svg" alt="Input-Tokens über 100 Runden: 649k beim erneuten Lesen, 124k mit OneBrain"><br>
      <b>80,9 % weniger Tokens in langen Gesprächen</b><br>
      <sub>Jeder Agent liest nur, was für ihn neu ist. Gemessen und nachprüfbar.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/group-chat.png" alt="Claude, Codex und Gemini übergeben sich Arbeit in einem Gruppenchat"><br>
      <b>Alle CLIs in einem Verlauf — mit Failover</b><br>
      <sub><code>@</code> einen Agent, <code>@all</code> zum direkten Antwortenvergleich, oder automatische Übergabe bei erschöpftem Kontingent.</sub>
    </td>
    <td width="50%" valign="top">
      <img src="docs/assets/demo/welcome.png" alt="Startbildschirm mit den gefundenen Coding-Agents"><br>
      <b>In einer Minute startklar</b><br>
      <sub>Findet Claude Code, Codex, Gemini CLI, DeepSeek Harness, Antigravity und mehr auf deinem Mac. Keine API-Keys, deine eigenen Abos.</sub>
    </td>
  </tr>
</table>

- **Sicher im Hintergrund.** Jeder Lauf lässt sich rückgängig machen, und vorher wirst du gewarnt, wenn du die Dateien inzwischen geändert hast. Befehle, die außerhalb des Projekts schreiben oder Historie umschreiben, werden in der Freigabe markiert und lassen sich nie dauerhaft erlauben. Geplante Läufe brauchen dieselben Freigaben.
- **Zuhören statt lesen.** Antworten werden schon während des Schreibens vorgelesen, mit macOS-Stimmen (auch Siri) oder über ein lokales [Voicebox](https://voicebox.sh) mit deiner eigenen geklonten Stimme. Die Aussprache von Fachbegriffen ist einstellbar, und jede Antwort oder jedes Skript lässt sich als WAV mit SRT-Untertiteln speichern. Beim Start der App ist der Ton aus.

## Installation

| | Installation per Einzeiler (empfohlen) | `.dmg` herunterladen | Homebrew Cask |
| --- | --- | --- | --- |
| **So geht's** | Im Terminal einfügen:<br>`curl -fsSL https://raw.githubusercontent.com/0xTaoZ/onebrain-rooms/main/install.sh \| bash` | `OneBrain_x.y.z_aarch64.dmg` unter [Releases](https://github.com/0xTaoZ/onebrain-rooms/releases/latest) laden, öffnen und **OneBrain** in **Programme** ziehen | Lokale Formel in [`Casks/onebrain.rb`](Casks/onebrain.rb):<br>`brew install --cask ./Casks/onebrain.rb` |
| **Erster Start** | Öffnet sofort. | Blockiert macOS die App: **Systemeinstellungen → Datenschutz & Sicherheit → Trotzdem öffnen**. Meldet macOS, die App sei beschädigt: `xattr -dr com.apple.quarantine /Applications/OneBrain.app`<br>Schritt für Schritt mit Screenshots: [Bitte zuerst lesen](docs/install/OneBrain-Read-Me-First.pdf) (liegt auch im DMG). | Gleiche Gatekeeper-Hinweise für unsignierte Builds. |
| **Voraussetzung** | Mac mit Apple Silicon (M1 oder neuer) und mindestens ein angemeldetes Coding-CLI (z. B. Claude Code, Codex, Gemini CLI, `dsh`, `agy`) | Ebenso | Ebenso |

OneBrain nutzt die CLIs, die du schon hast, mit deinen eigenen Abos, und sieht deine Schlüssel nie. In **Programme** heißt die App **OneBrain**.

**Erster Chat:** Der Startbildschirm zeigt die Agents, die auf deinem Mac gefunden wurden. Lege eine Gruppe an (Chat-Gruppe oder Projektgruppe mit Code-Ordner), importiere bei Bedarf frühere Sitzungen ins Gehirn und klicke eine Beispielnachricht an oder schreib selbst.

## Arbeitsabläufe im Vergleich

| Projekt | Betrieb | Claude + Codex | Kontingent-Failover über Anbieter | Zweistufiges Team-Gedächtnis | Dateien zurücksetzen | Leseposition pro Agent | Reproduzierbarer Token-Benchmark |
| --- | --- | :---: | :---: | :---: | :---: | :---: | :---: |
| **OneBrain Rooms** | Lokale App | ✅ | ✅ | ✅ ([brain-recall](https://github.com/0xTaoZ/brain-recall)) | ✅ | ✅ | ✅ |
| [Orca](https://github.com/stablyai/orca) | Lokale App | ✅ | — | — | — | — | — |
| [Pachat](https://pachat.ai/use-cases/agent-teams) | Gehosteter Chat | ✅ | — | — | — | — | — |
| [Octo](https://www.mininglamp.com/octo/) | Selbst hostbar | [◐](https://github.com/Mininglamp-OSS/octo-runtime) | — | — | — | — | — |
| [OpenAgents](https://openagents.org/faq) | Selbst hostbar | ✅ | — | — | — | — | — |
| [AionUi](https://github.com/iOfficeAI/AionUi#team-mode--coordinated-multi-agent-collaboration) | Lokale App | ✅ | — | — | — | — | — |
| [PiBot](https://pibot.space/en/guides/bots-and-roles/#external-agents) | Lokale App | ✅ | — | — | [✅ macOS](https://github.com/w01fb0ss/PiBot#what-it-does) | — | — |
| [LobeHub](https://github.com/lobehub/lobehub) | Selbst hostbar | ✅ | — | — | — | — | — |
| [Claude Code Agent Teams](https://code.claude.com/docs/en/agent-teams) | Lokale CLI | ✗ | — | — | — | — | — |

**✅** dokumentiert · **◐** für die Laufzeit dokumentiert · **✗** außerhalb des dokumentierten Produktumfangs · **—** in den verlinkten Unterlagen kein entsprechendes Merkmal gefunden.

„Claude + Codex“ bedeutet, dass beide demselben Arbeitsbereich beitreten können. „Kontingent-Failover über Anbieter“ bedeutet automatisches Umschalten auf einen anderen Anbieter/ein anderes Modell bei Limit-Erreichen unter Beibehaltung des geteilten Gedächtnisses. „Dateien zurücksetzen“ bezieht sich auf Änderungen durch einen Agent-Lauf. Der [Token-Benchmark](docs/benchmarks/context-tokens.md) verwendet unser festes Gesprächs-Replay.

## Die Zahlen

<p align="center">
  <img src="docs/assets/token-chart-de.svg" width="840" alt="Kumulierte Eingabe-Tokens nach 10, 30, 60 und 100 Runden. Nach 100 Runden 649.322 mit vollständigem Verlauf und 123.829 mit OneBrain. 80,9 % weniger gegenüber dem Verlauf und 22,8 % weniger gegenüber nur Prompt.">
</p>

Festes Gespräch mit drei Agents und einer Erwähnung pro Runde. Die Eingabe-Tokens werden mit cl100k aus den vom Programm erstellten Prompts gezählt.

| Runden | Prompt + Verlauf erneut lesen | OneBrain | Ersparnis mit Verlauf | Ersparnis nur mit Prompt |
| ---: | ---: | ---: | ---: | ---: |
| 10 | 20.369 | 13.349 | **34,5 %** | 16,8 % |
| 30 | 90.014 | 37.594 | **58,2 %** | 21,8 % |
| 60 | 268.112 | 73.399 | **72,6 %** | 23,6 % |
| 100 | 649.322 | 123.829 | **80,9 %** | 22,8 % |

Ein Reviewer, der nach 100 Runden dazukommt, startet mit 1.775 Eingabe-Tokens. Beim erneuten Lesen des Verlaufs wären es 11.528. Die Zahlen stammen aus dem Benchmark; die Abrechnung hängt vom Anbieter ab.

[Methode](docs/benchmarks/context-tokens.md) · [brain-recall-Benchmark](https://github.com/0xTaoZ/brain-recall#benchmarks)

## Genauer hingeschaut

<p align="center">
  <a href="docs/assets/demo/hd/onebrain-work-hd.mp4"><img src="docs/assets/demo/onebrain-work.gif" width="920" alt="Arbeitsmodus: Der Lead entwirft einen Plan, du gibst ihn frei, die Schritte laufen und ein anderer Anbieter prüft sie"></a><br>
  <b>Arbeitsmodus</b> · <sub>Beschreib die ganze Aufgabe. Der Lead verteilt die Schritte, Codex prüft, und du nimmst das Ergebnis ab.</sub>
</p>

<table>
  <tr>
    <td width="50%" valign="top">
      <a href="docs/assets/demo/hd/onebrain-members-hd.mp4"><img src="docs/assets/demo/onebrain-members.gif" alt="Mitgliederliste mit Modell, verbleibendem Codex-Kontingent und Aktivität der letzten sechs Monate"></a><br>
      <b>Wer arbeitet, mit welchem Modell</b><br>
      <sub>Jedes Mitglied zeigt exaktes Modell, Live-Kontingent, Failover-Kette und Sechs-Monats-Aktivität.</sub>
    </td>
    <td width="50%" valign="top">
      <a href="docs/assets/demo/hd/onebrain-brain-hd.mp4"><img src="docs/assets/demo/onebrain-brain.gif" alt="Team-Gehirn: Entscheidungen, wer sie geschrieben hat, alte Versionen und Volltextsuche"></a><br>
      <b>Das zweistufige Team-Gehirn</b><br>
      <sub>Jede Regel zeigt Herkunft und Aktualität; Original-Sitzungsbelege werden lokal in Millisekunden durchsucht.</sub>
    </td>
  </tr>
</table>

<sub>Video in HD: <a href="docs/assets/demo/hd/onebrain-work-hd.mp4">Arbeitsmodus</a> · <a href="docs/assets/demo/hd/onebrain-members-hd.mp4">Wer arbeitet, mit welchem Modell</a> · <a href="docs/assets/demo/hd/onebrain-brain-hd.mp4">Das Team-Gehirn</a></sub>

## Das Team-Gehirn (Zweistufiges Raw-RAG)

Was ein Anbieter sich merkt, bleibt bei diesem Anbieter: Was Claude lernt, sieht Codex nie. OneBrain führt ein geteiltes Team-Gedächtnis in zwei Schichten und integriert unsere Open-Source-Engine [brain-recall](https://github.com/0xTaoZ/brain-recall):

- **Heiße Schicht (`~/OneBrain/brain`, Markdown + Git).** Folgt der `AGENTS.md`-Konvention, sodass jedes CLI sie direkt liest. Änderungen werden nach jedem Lauf mit dem Agent als Autor committet — samt Herkunftsangabe, Aktualitätsprüfung und Ein-Klick-Wiederherstellung.
- **Kalte Belegschicht (lokales SQLite FTS5 Trigram).** Indexiert Original-Sitzungen und Speicherdateien ohne LLM-Umschreiben; mit `⌘K` lassen sich genaue Auszüge sofort finden und in den Chat einfügen.
- **Kein Kaltstart, keine geleakten Geheimnisse.** Importiere bestehende Claude-Code-, Codex- und Gemini-Verläufe mit einem Klick; 16 lokale Redaktionsregeln entfernen Schlüssel und Tokens vor dem Schreiben.

## Wie die Technik funktioniert

```text
  Claude Code    Codex    Gemini CLI    DeepSeek (dsh)    Antigravity (agy)
       │           │           │              │                   │
       └───────────┴───────────┼──────────────┴───────────────────┘
                               ▼
       ┌──────────────────────────────────────────────────────────┐
       │                     OneBrain Rooms                       │
       │  • inkrementelle Leseposition pro Agent (-80,9 % Tokens) │
       │  • 3-stufige Kontingent-Engine + Auto-Failover           │
       │  • Git-Snapshot pro Lauf (konfliktgeprüftes Undo)        │
       │  • Diff-Zeilenkommentare & @all-Parallelvergleich        │
       └───────────────────────────┬──────────────────────────────┘
                                   ▼
       ┌──────────────────────────────────────────────────────────┐
       │        Zweistufiges Gedächtnis (brain-recall-Engine)     │
       │  Heiß: ~/OneBrain/brain  (Markdown + Git-Herkunft)       │
       │  Kalt: SQLite FTS5 Trigram Originalbelege + 16 Regeln    │
       └──────────────────────────────────────────────────────────┘
```

| Mechanismus | Umsetzung |
| --- | --- |
| [Inkrementelle Prompts](crates/services/src/services/chat_runner/prompting.rs) | Jeder Agent hat eine eigene Leseposition. Bei der Fortsetzung prüft der Runner den stabilen Präfix und sendet nur neue Nachrichten. |
| [Kontingent & Auto-Failover](crates/services/src/services/chat_runner/failover.rs) | [3-stufige Kontingent-Erkennung](crates/services/src/services/quota.rs) kombiniert CLI-Abfragen, Live-Limit-Signale und gelernte Zeitfenster für den automatischen Anbieter-/Modellwechsel. |
| [Zweistufiges Team-Gehirn](crates/services/src/services/brain.rs) | Git-verwaltetes Markdown kombiniert mit [lokaler FTS5-Belegsuche](crates/services/src/services/brain_recall.rs), [Verlaufsimport](crates/services/src/services/brain_import.rs) und [16-Regel-Redaktion](crates/services/src/services/brain_redact.rs). |
| [Git-Snapshots](crates/git/src/checkpoint.rs) | Die Rückgängig-Funktion beschränkt sich auf die Dateien eines Laufs. Spätere Änderungen werden vor dem Schreiben auf Konflikte geprüft. |
| [Zeitpläne](crates/services/src/services/scheduler/mod.rs) | Der Scheduler beansprucht fällige Aufgaben und sendet sie über den üblichen Chat-Pfad mit den normalen Freigaberegeln. |

## Warum es OneBrain gibt

Ich lasse mehrere Coding-Agents an derselben Aufgabe arbeiten. Der größte Teil der Kosten ging dafür drauf, denselben Verlauf immer wieder zu lesen, für eine zweite Meinung musste ich Diffs zwischen Terminals kopieren, und ein erreichtes Abo-Limit legte die Arbeit sofort lahm. OneBrain holt sie in einen Chat, gibt jedem nur Neues, teilt Entscheidungen in einem zweistufigen Gedächtnis für alle Anbieter und übergibt bei Limit-Erreichen automatisch weiter.

Die Idee, das Team-Gedächtnis in normalen Dateien zu halten, ist von Lauren Tans [brainmaxxing](https://github.com/poteto/brainmaxxing) inspiriert; die zweistufige Belegsuche folgt [Raw-RAG](https://arxiv.org/abs/2610.30755) über [brain-recall](https://github.com/0xTaoZ/brain-recall).

## Aus dem Quellcode bauen

Rust (Axum, SQLx, SQLite), React und TypeScript, Tauri.

```sh
pnpm install
pnpm run check
cargo test --workspace
```

## Dem Projekt folgen

Gib OneBrain Rooms einen Stern, schau dir [brain-recall](https://github.com/0xTaoZ/brain-recall) für die eigenständige CLI/MCP-Speicher-Engine an oder erzähl auf [GitHub Issues](https://github.com/0xTaoZ/onebrain-rooms/issues), was in deiner ersten Gruppe passiert ist.

---

<sub>Apache License 2.0. Basiert auf OpenTeams (Apache-2.0); siehe NOTICE.</sub>
