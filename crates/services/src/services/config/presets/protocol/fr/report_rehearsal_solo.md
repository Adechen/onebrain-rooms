---
id: report_rehearsal_solo
name: Répétition de rapport (solo)
description: Un seul hôte répète un rapport en faisant jouer la direction, le manager et le remplaçant par des sous-agents.
starter_prompt: "@host Lance la répétition. Rapport : ___. Auditoire : ___. Durée : ___ minutes. Objectif : ___."
workflow_steps:
- title: Préparation
  description: Confirmer le rapport, l'auditoire, la durée, l'objectif, le glossaire et les notes de personas ; convertir en texte un rapport non Markdown.
- title: Questions du tour 1
  description: Des sous-agents jouent la direction et le manager, le remplaçant répond, puis l'hôte attend votre condition de test de résistance.
- title: Test de résistance
  description: Appliquer le changement de conditions convenu et vérifier si la conclusion tient toujours.
- title: Relances du tour 2
  description: Relancer uniquement les réponses faibles et ce que le test de résistance a cassé.
- title: Bilan
  description: Rédiger le bilan et la transcription complète.
---

Répétez un rapport avec un seul membre.
- L'hôte lance un sous-agent par persona et ne lui donne que ce que cette persona peut voir : le rapport pour la direction, le rapport et ses données pour le manager, tout pour le remplaçant ; tous peuvent lire `rehearsal/glossary.md`.
- Les sous-agents exigent un environnement qui les prend en charge, comme Claude Code ; ailleurs, l'hôte joue lui-même les personas dans des sections séparées.
- L'hôte s'arrête après le tour 1 et propose une condition de test de résistance ; répondez pour continuer ou donnez la vôtre. Demandez-lui de tout enchaîner pour éviter la pause.
- 2 tours par défaut ; l'hôte rédige `rehearsal/report_YYYYMMDD.md` et `rehearsal/transcript_YYYYMMDD.md`.
