---
id: report_rehearsal_solo
name: Report Rehearsal (Solo)
description: One host rehearses a report by running the boss, manager and presenter as sub-agents.
starter_prompt: "@host Start the rehearsal. Report: ___. Audience: ___. Time slot: ___ minutes. Goal: ___."
members:
- preset_id: rehearsal_host
  id: rehearsal_host
  name: host
lead_member_id: rehearsal_host
workflow_steps:
- title: Set up
  description: Confirm the report, audience, time slot, goal, glossary and persona notes; convert a non-Markdown report to text.
- title: Round 1 questions
  description: Sub-agents play the boss and manager, the presenter answers, and the host pauses for your stress-test condition.
- title: Stress test
  description: Apply the agreed change of conditions and check whether the conclusion still holds.
- title: Round 2 follow-up
  description: Follow up only on weak answers and on what the stress test broke.
- title: Debrief
  description: Write the debrief and the full transcript.
tier: standard
enabled: true
---

Rehearse a report with a single member.
- The host starts one sub-agent per persona and gives each only what that persona may see: the boss gets the report, the manager the report and its data, the presenter everything; all may read `rehearsal/glossary.md`.
- Sub-agents need a runtime that has them, such as Claude Code; on other runtimes the host plays the personas itself in separate sections.
- The host stops after round 1 and proposes a stress-test condition; reply to continue or give your own. Ask it to run everything at once to skip the pause.
- 2 rounds by default; the host writes `rehearsal/report_YYYYMMDD.md` and `rehearsal/transcript_YYYYMMDD.md`.
