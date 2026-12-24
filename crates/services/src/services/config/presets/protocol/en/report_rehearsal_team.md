---
id: report_rehearsal_team
name: Report Rehearsal Team
description: Rehearse a report with an AI boss, manager and stand-in presenter before the real meeting.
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
  description: Confirm the report, audience, time slot, goal and any persona calibration notes.
- title: Round 1 questions
  description: The boss and manager ask their questions; the presenter answers from the material.
- title: Stress test
  description: Inject a change of conditions and check whether the conclusion still holds.
- title: Round 2 follow-up
  description: Follow up only on weak answers and on what the stress test broke.
- title: Debrief
  description: Write the debrief with open questions, missing data, objections, a cheat sheet and report fixes.
tier: standard
enabled: true
---

Rehearse a report before the real meeting.
- The host sets up the rehearsal, runs 2 rounds by default (more only when the user asks), and writes `rehearsal/report_YYYYMMDD.md`.
- The boss reads only the report; the manager reads the report and its data; the presenter reads everything. Optional calibration notes go in `rehearsal/persona_boss.md` and `rehearsal/persona_manager.md`; background material goes in `rehearsal/background/`.
- The presenter never invents numbers; unsupported answers are marked `NEEDS DATA`.
- Members can share one AI runtime; personas are approximations, not predictions.
- The host can add extra personas (finance, a customer, another department) as sub-agents on runtimes that have them, so the group does not need more members.
