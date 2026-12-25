---
id: report_rehearsal_team
name: 報告リハーサルチーム
description: 本番の会議前に、AI が上司・マネージャー・あなたの代理を演じて報告をリハーサルします。
workflow_steps:
- title: 準備
  description: 報告、聞き手、持ち時間、目的、用語集とペルソナメモを確認し、Markdown 以外の報告はテキストに変換する。
- title: 第 1 ラウンドの質問
  description: 上司とマネージャーが質問して代理が答え、ホストはストレステストの条件を待って止まる。
- title: ストレステスト
  description: 合意した条件の変化を加え、結論がまだ成り立つか確認する。
- title: 第 2 ラウンドの追及
  description: 弱い回答とストレステストで崩れた点だけを追及する。
- title: 振り返り
  description: 振り返りと質疑の全文を書く。
---

本番の会議前に報告をリハーサルします。
- ホストは既定で 2 ラウンド（ユーザーが求めたときだけ追加）進めます。第 1 ラウンド後に止まり、ストレステストの条件を提案します。返信すれば続行し、独自の条件も指定できます。一気に進めたい場合は事前に伝えてください。
- 上司は報告本体だけ、マネージャーは報告とデータ、代理はすべての資料を読みます。全員が `rehearsal/glossary.md`（用語と社内の慣例）を読めます。ペルソナメモは `rehearsal/persona_boss.md` と `rehearsal/persona_manager.md`、背景資料は `rehearsal/background/` に置きます。
- 1 つの質問では 1 点だけを問います。代理は短く答え、裏付けのない回答には `NEEDS DATA` を付けます。
- ホストは `rehearsal/report_YYYYMMDD.md` と `rehearsal/transcript_YYYYMMDD.md` を書きます。Markdown 以外の報告は先にテキストへ変換するため、図表は評価に含まれません。
- ホストはサブエージェント対応の実行環境で、追加のペルソナ（財務、顧客、他部門）をサブエージェントとして加えられます。複数のメンバーが同じ AI を共有でき、ペルソナは近似であり予測ではありません。
