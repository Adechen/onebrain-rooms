---
id: report_rehearsal_team
name: 报告预演团队
description: 在正式会议前，由 AI 扮演老板、主管和你的代言人预演报告。
starter_prompt: "@host 开始预演。报告：___。听众：___。时长：___ 分钟。目标：___。"
workflow_steps:
- title: 准备
  description: 确认报告、听众、时长、目标、术语表与人设资料；非 Markdown 报告先转成文字。
- title: 第 1 轮提问
  description: 老板和主管提问、代言人作答，之后主持人停下等你给压力测试条件。
- title: 压力测试
  description: 套用确认后的条件变化，检查结论是否依然成立。
- title: 第 2 轮追问
  description: 只追问回答薄弱处以及压力测试暴露的问题。
- title: 汇总报告
  description: 写出汇总报告和问答全文。
---

在正式会议前预演报告。
- 主持人默认跑 2 轮（用户要求时才加轮）。第 1 轮后会停下并提议一个压力测试条件；回复即可继续，也可以给自己的条件。若要一次跑完，请事先说明。
- 老板只看报告本体；主管看报告和数据；代言人看全部资料。所有角色都可读 `rehearsal/glossary.md`（术语与内部惯例）。人设资料放在 `rehearsal/persona_boss.md`、`rehearsal/persona_manager.md`，背景资料放在 `rehearsal/background/`。
- 每题只问一件事；代言人简短作答，资料不足时标记 `NEEDS DATA`。
- 主持人写出 `rehearsal/report_YYYYMMDD.md` 和 `rehearsal/transcript_YYYYMMDD.md`。非 Markdown 报告会先转成文字，因此图表不纳入评估。
- 主持人可在支持子代理的 AI 上，以子代理加入额外角色（财务、客户、其他部门）。多个成员可以共用同一个 AI；人设只是近似，不是预测。
