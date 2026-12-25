---
id: report_rehearsal_solo
name: 报告预演（单人版）
description: 由一位主持人以子代理扮演老板、主管和代言人来预演报告。
starter_prompt: "@host 开始预演。报告：___。听众：___。时长：___ 分钟。目标：___。"
workflow_steps:
- title: 准备
  description: 确认报告、听众、时长、目标、术语表与人设资料；非 Markdown 报告先转成文字。
- title: 第 1 轮提问
  description: 子代理扮演老板和主管提问、代言人作答，之后主持人停下等你给压力测试条件。
- title: 压力测试
  description: 套用确认后的条件变化，检查结论是否依然成立。
- title: 第 2 轮追问
  description: 只追问回答薄弱处以及压力测试暴露的问题。
- title: 汇总报告
  description: 写出汇总报告和问答全文。
---

只用一位成员预演报告。
- 主持人为每个角色启动一个子代理，只交给它该角色能看到的资料：老板拿报告，主管拿报告和数据，代言人拿全部资料；所有角色都可读 `rehearsal/glossary.md`。
- 子代理需要支持它的 AI，例如 Claude Code；其他 AI 上由主持人分段自行扮演各角色。
- 主持人跑完第 1 轮会停下并提议一个压力测试条件；回复即可继续，也可以给自己的条件。若要一次跑完，请事先说明。
- 默认 2 轮；主持人写出 `rehearsal/report_YYYYMMDD.md` 和 `rehearsal/transcript_YYYYMMDD.md`。
