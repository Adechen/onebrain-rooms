---
id: report_rehearsal_team
name: 보고 리허설 팀
description: 실제 회의 전에 AI가 임원, 매니저, 발표 대리인을 맡아 보고를 리허설합니다.
starter_prompt: "@host 리허설을 시작해 주세요. 보고서: ___. 청중: ___. 발표 시간: ___분. 목표: ___."
workflow_steps:
- title: 준비
  description: 보고서, 청중, 발표 시간, 목표, 용어집과 페르소나 메모를 확인하고 Markdown이 아닌 보고서는 텍스트로 변환합니다.
- title: 1라운드 질문
  description: 임원과 매니저가 질문하고 대리인이 답한 뒤, 호스트는 스트레스 테스트 조건을 기다리며 멈춥니다.
- title: 스트레스 테스트
  description: 합의한 조건 변화를 적용하고 결론이 여전히 유효한지 확인합니다.
- title: 2라운드 추궁
  description: 약한 답변과 스트레스 테스트에서 무너진 부분만 추궁합니다.
- title: 디브리프
  description: 디브리프와 질의응답 전문을 작성합니다.
---

실제 회의 전에 보고를 리허설합니다.
- 호스트는 기본 2라운드(사용자가 요청할 때만 추가)를 진행합니다. 1라운드 후 멈추고 스트레스 테스트 조건을 제안하며, 답하면 계속 진행하고 직접 조건을 줄 수도 있습니다. 한 번에 끝내려면 미리 말해 주세요.
- 임원은 보고서 본문만, 매니저는 보고서와 데이터, 대리인은 모든 자료를 봅니다. 모든 페르소나가 `rehearsal/glossary.md`(용어와 사내 관례)를 볼 수 있습니다. 페르소나 메모는 `rehearsal/persona_boss.md`, `rehearsal/persona_manager.md`에, 배경 자료는 `rehearsal/background/`에 둡니다.
- 질문 하나에는 한 가지만 묻습니다. 대리인은 짧게 답하고 근거 없는 답변에는 `NEEDS DATA`를 표시합니다.
- 호스트는 `rehearsal/report_YYYYMMDD.md`와 `rehearsal/transcript_YYYYMMDD.md`를 작성합니다. Markdown이 아닌 보고서는 먼저 텍스트로 변환하므로 도표는 평가하지 않습니다.
- 호스트는 서브 에이전트를 지원하는 런타임에서 추가 페르소나(재무, 고객, 타 부서)를 서브 에이전트로 넣을 수 있습니다. 여러 멤버가 같은 AI를 공유할 수 있으며, 페르소나는 근사치일 뿐 예측이 아닙니다.
