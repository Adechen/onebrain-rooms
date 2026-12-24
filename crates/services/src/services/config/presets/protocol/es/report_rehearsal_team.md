---
id: report_rehearsal_team
name: Equipo de ensayo de informes
description: Ensaya un informe antes de la reunión real con una IA que hace de directivo, de mánager y de tu suplente.
workflow_steps:
- title: Preparación
  description: Confirmar el informe, la audiencia, el tiempo, el objetivo y las notas de calibración de los personajes.
- title: Preguntas de la ronda 1
  description: El directivo y el mánager preguntan; el suplente responde a partir del material.
- title: Prueba de estrés
  description: Introducir un cambio de condiciones y comprobar si la conclusión sigue en pie.
- title: Repreguntas de la ronda 2
  description: Repreguntar solo las respuestas débiles y lo que rompió la prueba de estrés.
- title: Resumen final
  description: Redactar el resumen con preguntas abiertas, datos que faltan, objeciones, una chuleta y cambios al informe.
---

Ensaya un informe antes de la reunión real.
- El anfitrión prepara y dirige el ensayo, 2 rondas por defecto (más solo si el usuario lo pide), y escribe `rehearsal/report_YYYYMMDD.md`.
- El directivo solo lee el informe; el mánager lee el informe y sus datos; el suplente lo lee todo. Las notas de calibración van en `rehearsal/persona_boss.md` y `rehearsal/persona_manager.md`, el contexto en `rehearsal/background/`.
- El suplente nunca inventa cifras; las respuestas sin respaldo se marcan con `NEEDS DATA`.
- Varios miembros pueden compartir la misma IA; los personajes son aproximaciones, no predicciones.
- En entornos que los admitan, el anfitrión puede añadir personajes extra (finanzas, un cliente, otro departamento) como subagentes, sin sumar miembros.
