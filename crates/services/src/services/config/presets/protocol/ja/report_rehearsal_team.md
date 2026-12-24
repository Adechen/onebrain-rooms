---
id: report_rehearsal_team
name: 報告リハーサルチーム
description: 本番の会議前に、AI が上司・マネージャー・あなたの代理を演じて報告をリハーサルします。
workflow_steps:
- title: 準備
  description: 報告、聞き手、持ち時間、目的、ペルソナ調整メモの有無を確認する。
- title: 第 1 ラウンドの質問
  description: 上司とマネージャーが質問し、代理が資料に基づいて答える。
- title: ストレステスト
  description: 条件の変化を加え、結論がまだ成り立つか確認する。
- title: 第 2 ラウンドの追及
  description: 弱い回答とストレステストで崩れた点だけを追及する。
- title: 振り返り
  description: 答えられなかった質問、不足データ、反論、回答メモ、報告の修正点をまとめる。
---

本番の会議前に報告をリハーサルします。
- ホストが準備と進行を担当し、既定は 2 ラウンド（ユーザーが求めたときだけ追加）、最後に `rehearsal/report_YYYYMMDD.md` を書きます。
- 上司は報告本体だけ、マネージャーは報告とデータ、代理はすべての資料を読みます。調整メモは `rehearsal/persona_boss.md` と `rehearsal/persona_manager.md`、背景資料は `rehearsal/background/` に置きます。
- 代理は数字を作らず、裏付けのない回答には `NEEDS DATA` を付けます。
- 複数のメンバーが同じ AI を共有できます。ペルソナは近似であり予測ではありません。
