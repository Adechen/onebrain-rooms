---
id: report_rehearsal_solo
name: Ensayo de informes (en solitario)
description: Un solo anfitrión ensaya un informe usando subagentes que hacen de directivo, mánager y suplente.
workflow_steps:
- title: Preparación
  description: Confirmar el informe, la audiencia, el tiempo, el objetivo y las notas de calibración de los personajes.
- title: Preguntas de la ronda 1
  description: Los subagentes hacen de directivo y mánager, y luego el suplente responde a partir del material.
- title: Prueba de estrés
  description: Introducir un cambio de condiciones y comprobar si la conclusión sigue en pie.
- title: Repreguntas de la ronda 2
  description: Repreguntar solo las respuestas débiles y lo que rompió la prueba de estrés.
- title: Resumen final
  description: Redactar el resumen con preguntas abiertas, datos que faltan, objeciones, una chuleta y cambios al informe.
---

Ensaya un informe con un solo miembro.
- El anfitrión lanza un subagente por personaje y le da solo lo que ese personaje puede ver: el informe al directivo, el informe y sus datos al mánager, todo al suplente.
- Los subagentes requieren un entorno que los admita, como Claude Code; en otros, el anfitrión interpreta los tres personajes en secciones separadas.
- El anfitrión se detiene tras la ronda 1 y propone una condición para la prueba de estrés; responde para continuar o da la tuya. Pídele que lo haga todo seguido para saltarte la pausa.
- 2 rondas por defecto; el resumen se escribe en `rehearsal/report_YYYYMMDD.md`.
