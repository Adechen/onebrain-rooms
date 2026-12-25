---
id: report_rehearsal_team
name: Equipo de ensayo de informes
description: Ensaya un informe antes de la reunión real con una IA que hace de directivo, de mánager y de tu suplente.
starter_prompt: "@host Empieza el ensayo. Informe: ___. Audiencia: ___. Tiempo: ___ minutos. Objetivo: ___."
workflow_steps:
- title: Preparación
  description: Confirmar el informe, la audiencia, el tiempo, el objetivo, el glosario y las notas de personajes; convertir a texto un informe que no sea Markdown.
- title: Preguntas de la ronda 1
  description: El directivo y el mánager preguntan, el suplente responde y el anfitrión espera tu condición para la prueba de estrés.
- title: Prueba de estrés
  description: Aplicar el cambio de condiciones acordado y comprobar si la conclusión sigue en pie.
- title: Repreguntas de la ronda 2
  description: Repreguntar solo las respuestas débiles y lo que rompió la prueba de estrés.
- title: Resumen final
  description: Redactar el resumen y la transcripción completa.
---

Ensaya un informe antes de la reunión real.
- El anfitrión hace 2 rondas por defecto (más solo si el usuario lo pide). Tras la ronda 1 se detiene y propone una condición para la prueba de estrés; responde para continuar o da la tuya. Pídele que lo haga todo seguido para saltarte la pausa.
- El directivo solo lee el informe; el mánager lee el informe y sus datos; el suplente lo lee todo. Todos los personajes pueden leer `rehearsal/glossary.md` (términos y convenciones internas). Las notas de personajes van en `rehearsal/persona_boss.md` y `rehearsal/persona_manager.md`, el contexto en `rehearsal/background/`.
- Cada pregunta trata un solo punto; el suplente responde en pocas frases y marca con `NEEDS DATA` las respuestas sin respaldo.
- El anfitrión escribe `rehearsal/report_YYYYMMDD.md` y `rehearsal/transcript_YYYYMMDD.md`. Los informes que no son Markdown se convierten antes a texto, así que los gráficos no se evalúan.
- En entornos que los admitan, el anfitrión puede añadir personajes extra (finanzas, un cliente, otro departamento) como subagentes. Varios miembros pueden compartir la misma IA; los personajes son aproximaciones, no predicciones.
