---
id: report_rehearsal_team
name: 報告預演團隊
description: 在正式會議前，由 AI 扮演老闆、主管和你的代言人預演報告。
starter_prompt: "@host 開始預演。報告：___。聽眾：___。時長：___ 分鐘。目標：___。"
workflow_steps:
- title: 準備
  description: 確認報告、聽眾、時長、目標、術語表與人設資料；非 Markdown 報告先轉成文字。
- title: 第 1 輪提問
  description: 老闆和主管提問、代言人作答，之後主持人停下等你給壓力測試條件。
- title: 壓力測試
  description: 套用確認後的條件變化，檢查結論是否依然成立。
- title: 第 2 輪追問
  description: 只追問回答薄弱處以及壓力測試暴露的問題。
- title: 彙整報告
  description: 寫出彙整報告和問答全文。
---

在正式會議前預演報告。
- 主持人預設跑 2 輪（使用者要求時才加輪）。第 1 輪後會停下並提議一個壓力測試條件；回覆即可繼續，也可以給自己的條件。若要一次跑完，請事先說明。
- 老闆只看報告本體；主管看報告和數據；代言人看全部資料。所有角色都可讀 `rehearsal/glossary.md`（術語與內部慣例）。人設資料放在 `rehearsal/persona_boss.md`、`rehearsal/persona_manager.md`，背景資料放在 `rehearsal/background/`。
- 每題只問一件事；代言人簡短作答，資料不足時標記 `NEEDS DATA`。
- 主持人寫出 `rehearsal/report_YYYYMMDD.md` 和 `rehearsal/transcript_YYYYMMDD.md`。非 Markdown 報告會先轉成文字，因此圖表不納入評估。
- 主持人可在支援子代理的 AI 上，以子代理加入額外角色（財務、客戶、其他部門）。多個成員可以共用同一個 AI；人設只是近似，不是預測。
