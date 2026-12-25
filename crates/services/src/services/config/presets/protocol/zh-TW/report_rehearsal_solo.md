---
id: report_rehearsal_solo
name: 報告預演（單人版）
description: 由一位主持人以子代理扮演老闆、主管和代言人來預演報告。
starter_prompt: "@host 開始預演。報告：___。聽眾：___。時長：___ 分鐘。目標：___。"
workflow_steps:
- title: 準備
  description: 確認報告、聽眾、時長、目標、術語表與人設資料；非 Markdown 報告先轉成文字。
- title: 第 1 輪提問
  description: 子代理扮演老闆和主管提問、代言人作答，之後主持人停下等你給壓力測試條件。
- title: 壓力測試
  description: 套用確認後的條件變化，檢查結論是否依然成立。
- title: 第 2 輪追問
  description: 只追問回答薄弱處以及壓力測試暴露的問題。
- title: 彙整報告
  description: 寫出彙整報告和問答全文。
---

只用一位成員預演報告。
- 主持人為每個角色啟動一個子代理，只交給它該角色能看到的資料：老闆拿報告，主管拿報告和數據，代言人拿全部資料；所有角色都可讀 `rehearsal/glossary.md`。
- 子代理需要支援它的 AI，例如 Claude Code；其他 AI 上由主持人分段自行扮演各角色。
- 主持人跑完第 1 輪會停下並提議一個壓力測試條件；回覆即可繼續，也可以給自己的條件。若要一次跑完，請事先說明。
- 預設 2 輪；主持人寫出 `rehearsal/report_YYYYMMDD.md` 和 `rehearsal/transcript_YYYYMMDD.md`。
