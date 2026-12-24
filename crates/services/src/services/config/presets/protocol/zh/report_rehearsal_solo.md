---
id: report_rehearsal_solo
name: 报告预演（单人版）
description: 由一位主持人以子代理扮演老板、主管和代言人来预演报告。
workflow_steps:
- title: 准备
  description: 确认报告、听众、时长、目标以及是否有人设校正资料。
- title: 第 1 轮提问
  description: 子代理扮演老板和主管提问，再由代言人依据资料作答。
- title: 压力测试
  description: 加入条件变化，检查结论是否依然成立。
- title: 第 2 轮追问
  description: 只追问回答薄弱处以及压力测试暴露的问题。
- title: 汇总报告
  description: 输出被问倒的问题、需补数据、反对意见、回答小抄和报告修改清单。
---

只用一位成员预演报告。
- 主持人为每个角色启动一个子代理，只交给它该角色能看到的资料：老板拿报告，主管拿报告和数据，代言人拿全部资料。
- 子代理需要支持它的 AI，例如 Claude Code；其他 AI 上由主持人分段自行扮演三个角色。
- 主持人跑完第 1 轮会停下并提议一个压力测试条件；回复即可继续，也可以给自己的条件。若要一次跑完，请事先说明。
- 默认 2 轮；汇总写入 `rehearsal/report_YYYYMMDD.md`。
