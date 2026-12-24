---
id: report_rehearsal_team
name: 보고 리허설 팀
description: 실제 회의 전에 AI가 임원, 매니저, 발표 대리인을 맡아 보고를 리허설합니다.
workflow_steps:
- title: 준비
  description: 보고서, 청중, 발표 시간, 목표, 페르소나 보정 메모 여부를 확인합니다.
- title: 1라운드 질문
  description: 임원과 매니저가 질문하고 대리인이 자료를 근거로 답합니다.
- title: 스트레스 테스트
  description: 조건 변화를 넣고 결론이 여전히 유효한지 확인합니다.
- title: 2라운드 추궁
  description: 약한 답변과 스트레스 테스트에서 무너진 부분만 추궁합니다.
- title: 디브리프
  description: 답하지 못한 질문, 부족한 데이터, 반론, 답변 요약, 보고서 수정 목록을 정리합니다.
---

실제 회의 전에 보고를 리허설합니다.
- 호스트가 준비와 진행을 맡고 기본 2라운드(사용자가 요청할 때만 추가)를 진행한 뒤 `rehearsal/report_YYYYMMDD.md`를 작성합니다.
- 임원은 보고서 본문만, 매니저는 보고서와 데이터, 대리인은 모든 자료를 봅니다. 보정 메모는 `rehearsal/persona_boss.md`, `rehearsal/persona_manager.md`에, 배경 자료는 `rehearsal/background/`에 둡니다.
- 대리인은 숫자를 지어내지 않으며 근거 없는 답변에는 `NEEDS DATA`를 표시합니다.
- 여러 멤버가 같은 AI를 공유할 수 있으며, 페르소나는 근사치일 뿐 예측이 아닙니다.
- 호스트는 서브 에이전트를 지원하는 런타임에서 추가 페르소나(재무, 고객, 타 부서)를 서브 에이전트로 넣을 수 있어 멤버를 늘릴 필요가 없습니다.
