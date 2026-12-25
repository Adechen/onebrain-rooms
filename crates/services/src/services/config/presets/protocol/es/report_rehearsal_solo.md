---
id: report_rehearsal_solo
name: Ensayo de informes (en solitario)
description: Un solo anfitrión ensaya un informe usando subagentes que hacen de directivo, mánager y suplente.
starter_prompt: "@host Empieza el ensayo. Informe: ___. Audiencia: ___. Tiempo: ___ minutos. Objetivo: ___."
workflow_steps:
- title: Preparación
  description: Confirmar el informe, la audiencia, el tiempo, el objetivo, el glosario y las notas de personajes; convertir a texto un informe que no sea Markdown.
- title: Preguntas de la ronda 1
  description: Los subagentes hacen de directivo y mánager, el suplente responde y el anfitrión espera tu condición para la prueba de estrés.
- title: Prueba de estrés
  description: Aplicar el cambio de condiciones acordado y comprobar si la conclusión sigue en pie.
- title: Repreguntas de la ronda 2
  description: Repreguntar solo las respuestas débiles y lo que rompió la prueba de estrés.
- title: Resumen final
  description: Redactar el resumen y la transcripción completa.
---

Ensaya un informe con un solo miembro.
- El anfitrión lanza un subagente por personaje y le da solo lo que ese personaje puede ver: el informe al directivo, el informe y sus datos al mánager, todo al suplente; todos pueden leer `rehearsal/glossary.md`.
- Los subagentes requieren un entorno que los admita, como Claude Code; en otros, el anfitrión interpreta los personajes en secciones separadas.
- El anfitrión se detiene tras la ronda 1 y propone una condición para la prueba de estrés; responde para continuar o da la tuya. Pídele que lo haga todo seguido para saltarte la pausa.
- 2 rondas por defecto; el anfitrión escribe `rehearsal/report_YYYYMMDD.md` y `rehearsal/transcript_YYYYMMDD.md`.
