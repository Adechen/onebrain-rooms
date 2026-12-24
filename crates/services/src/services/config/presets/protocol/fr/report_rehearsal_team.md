---
id: report_rehearsal_team
name: Équipe de répétition de rapport
description: Répétez un rapport avant la vraie réunion avec une IA qui joue la direction, le manager et votre remplaçant.
workflow_steps:
- title: Préparation
  description: Confirmer le rapport, l'auditoire, la durée, l'objectif et les éventuelles notes de calibrage des personas.
- title: Questions du tour 1
  description: La direction et le manager posent leurs questions ; le remplaçant répond à partir des documents.
- title: Test de résistance
  description: Introduire un changement de conditions et vérifier si la conclusion tient toujours.
- title: Relances du tour 2
  description: Relancer uniquement les réponses faibles et ce que le test de résistance a cassé.
- title: Bilan
  description: Rédiger le bilan avec les questions ouvertes, les données manquantes, les objections, un aide-mémoire et les corrections du rapport.
---

Répétez un rapport avant la vraie réunion.
- L'hôte prépare et anime la répétition, 2 tours par défaut (davantage seulement à la demande de l'utilisateur), puis rédige `rehearsal/report_YYYYMMDD.md`.
- La direction lit uniquement le rapport ; le manager lit le rapport et ses données ; le remplaçant lit tout. Les notes de calibrage vont dans `rehearsal/persona_boss.md` et `rehearsal/persona_manager.md`, le contexte dans `rehearsal/background/`.
- Le remplaçant n'invente jamais de chiffres ; les réponses non étayées sont marquées `NEEDS DATA`.
- Plusieurs membres peuvent partager la même IA ; les personas sont des approximations, pas des prédictions.
- Sur les environnements qui les prennent en charge, l'hôte peut ajouter des personas supplémentaires (finance, client, autre service) sous forme de sous-agents, sans ajouter de membres.
