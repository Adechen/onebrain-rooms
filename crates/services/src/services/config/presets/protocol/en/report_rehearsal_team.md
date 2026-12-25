---
id: report_rehearsal_team
name: Report Rehearsal Team
description: Rehearse a report with an AI boss, manager and stand-in presenter before the real meeting.
starter_prompt: "@host Start the rehearsal. Report: ___. Audience: ___. Time slot: ___ minutes. Goal: ___."
members:
- preset_id: rehearsal_host
  id: rehearsal_host
  name: host
- preset_id: rehearsal_executive
  id: rehearsal_executive
  name: boss
- preset_id: rehearsal_manager
  id: rehearsal_manager
  name: manager
- preset_id: rehearsal_presenter
  id: rehearsal_presenter
  name: presenter
lead_member_id: rehearsal_host
workflow_steps:
- title: Set up
  description: Confirm the report, audience, time slot, goal, glossary and persona notes; convert a non-Markdown report to text.
- title: Round 1 questions
  description: The boss and manager ask their questions and the presenter answers; the host then pauses for your stress-test condition.
- title: Stress test
  description: Apply the agreed change of conditions and check whether the conclusion still holds.
- title: Round 2 follow-up
  description: Follow up only on weak answers and on what the stress test broke.
- title: Debrief
  description: Write the debrief and the full transcript.
tier: standard
enabled: true
---

Rehearse a report before the real meeting.
- The host runs 2 rounds by default (more only when the user asks). After round 1 it stops and proposes a stress-test condition; reply to continue or give your own. Ask it to run everything at once to skip the pause.
- The boss reads only the report; the manager reads the report and its data; the presenter reads everything. Every persona may read `rehearsal/glossary.md` (terms and internal conventions). Persona notes go in `rehearsal/persona_boss.md` and `rehearsal/persona_manager.md`; background goes in `rehearsal/background/`.
- Each question covers one point; the presenter answers in a few sentences and marks unsupported answers `NEEDS DATA`.
- The host writes `rehearsal/report_YYYYMMDD.md` and `rehearsal/transcript_YYYYMMDD.md`. Non-Markdown reports are first converted to text, so charts are not assessed.
- The host can add extra personas (finance, a customer, another department) as sub-agents on runtimes that have them. Members can share one AI runtime; personas are approximations, not predictions.
