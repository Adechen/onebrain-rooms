---
id: report_rehearsal_team
name: Équipe de répétition de rapport
description: Répétez un rapport avant la vraie réunion avec une IA qui joue la direction, le manager et votre remplaçant.
starter_prompt: "@host Lance la répétition. Rapport : ___. Auditoire : ___. Durée : ___ minutes. Objectif : ___."
workflow_steps:
- title: Préparation
  description: Confirmer le rapport, l'auditoire, la durée, l'objectif, le glossaire et les notes de personas ; convertir en texte un rapport non Markdown.
- title: Questions du tour 1
  description: La direction et le manager posent leurs questions, le remplaçant répond, puis l'hôte attend votre condition de test de résistance.
- title: Test de résistance
  description: Appliquer le changement de conditions convenu et vérifier si la conclusion tient toujours.
- title: Relances du tour 2
  description: Relancer uniquement les réponses faibles et ce que le test de résistance a cassé.
- title: Bilan
  description: Rédiger le bilan et la transcription complète.
---

Répétez un rapport avant la vraie réunion.
- L'hôte mène 2 tours par défaut (davantage seulement à la demande de l'utilisateur). Après le tour 1, il s'arrête et propose une condition de test de résistance ; répondez pour continuer ou donnez la vôtre. Demandez-lui de tout enchaîner pour éviter la pause.
- La direction lit uniquement le rapport ; le manager lit le rapport et ses données ; le remplaçant lit tout. Chaque persona peut lire `rehearsal/glossary.md` (termes et conventions internes). Les notes de personas vont dans `rehearsal/persona_boss.md` et `rehearsal/persona_manager.md`, le contexte dans `rehearsal/background/`.
- Chaque question porte sur un seul point ; le remplaçant répond brièvement et marque `NEEDS DATA` les réponses non étayées.
- L'hôte rédige `rehearsal/report_YYYYMMDD.md` et `rehearsal/transcript_YYYYMMDD.md`. Les rapports non Markdown sont d'abord convertis en texte, les graphiques ne sont donc pas évalués.
- Sur les environnements qui les prennent en charge, l'hôte peut ajouter des personas supplémentaires (finance, client, autre service) sous forme de sous-agents. Plusieurs membres peuvent partager la même IA ; les personas sont des approximations, pas des prédictions.
