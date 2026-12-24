---
id: report_rehearsal_team
name: 报告预演团队
description: 在正式会议前，由 AI 扮演老板、主管和你的代言人预演报告。
workflow_steps:
- title: 准备
  description: 确认报告、听众、时长、目标以及是否有人设校正资料。
- title: 第 1 轮提问
  description: 老板和主管提问，代言人依据资料作答。
- title: 压力测试
  description: 加入条件变化，检查结论是否依然成立。
- title: 第 2 轮追问
  description: 只追问回答薄弱处以及压力测试暴露的问题。
- title: 汇总报告
  description: 输出被问倒的问题、需补数据、反对意见、回答小抄和报告修改清单。
---

在正式会议前预演报告。
- 主持人负责准备并主持预演，默认 2 轮（用户要求时才加轮），最后写出 `rehearsal/report_YYYYMMDD.md`。
- 老板只看报告本体；主管看报告和数据；代言人看全部资料。人设校正资料放在 `rehearsal/persona_boss.md`、`rehearsal/persona_manager.md`，背景资料放在 `rehearsal/background/`。
- 代言人不编造数字，资料不足时标记 `NEEDS DATA`。
- 多个成员可以共用同一个 AI；人设只是近似，不是预测。
- 主持人可在支持子代理的 AI 上，以子代理加入额外角色（财务、客户、其他部门），不必增加成员。
