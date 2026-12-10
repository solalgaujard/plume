# Plume

La dictée vocale partout où tu écris, sur Mac et sur Windows. Tu maintiens une touche, tu parles, tu relâches :
le texte s'écrit là où se trouve ton curseur. La transcription tourne sur ton ordinateur.

*[Read me in English](README.md)* (l'anglais est la version complète, avec la partie pour les développeurs)

![L'accueil de Plume](docs/images/home-light.png)

## Ce que fait Plume

- **Dicte dans n'importe quelle app.** Maintiens la touche de dictée (Fn sur Mac, Ctrl+Windows sur PC), parle,
  relâche. Deux appuis rapides pour dicter en mains libres.
- **Reste sur ta machine.** La voix est transcrite par whisper.cpp, en local. Pas de compte, pas de serveur,
  aucun son ne sort de l'ordinateur.
- **Reste rapide sur les longues dictées.** L'audio est découpé aux silences et transcrit pendant que tu parles ;
  quand tu t'arrêtes, il ne reste que les dernières secondes à traiter.
- **Nettoie ce que tu as dit.** Des règles locales retirent les hésitations et appliquent ton dictionnaire, les
  commandes dictées (« à la ligne ») et tes raccourcis vocaux. En option, une IA corrige la ponctuation et les
  reprises, ou reformule en plus pro, selon le type d'app (code, messages, mails). Des garde-fous écartent toute
  sortie de l'IA qui ne dit plus ce que tu as dit, et reviennent aux règles.
- **Apprend tes mots.** Corrige un nom mal écrit juste après une dictée : Plume l'ajoute à son dictionnaire. Une
  revue quotidienne peut en proposer d'autres.
- **Ne perd jamais une dictée.** L'audio est enregistré pendant que tu parles ; une dictée ratée ou annulée se
  retranscrit depuis le menu.

## Installer

Télécharge l'installateur de ton système sur la page [Releases](../../releases).

**Mac** (macOS 13 ou plus récent). Ouvre le `.dmg` et glisse Plume dans Applications. L'app n'est pas notarisée
par Apple : la première fois, clic droit sur l'app, puis Ouvrir. Plume demande deux autorisations : le micro, et
l'Accessibilité (pour entendre la touche de dictée et coller le texte).

**Windows** (10 ou 11, processeur avec AVX2 : Intel depuis 2013, AMD depuis 2015). Lance le `.exe`. Windows SmartScreen prévient que l'éditeur est inconnu : « Informations
complémentaires », puis « Exécuter quand même ».

Au premier lancement, Plume télécharge son modèle de transcription (60 à 574 Mo selon la machine, une seule fois).

Tu avais Plume 1 sur ton Mac ? Au premier lancement, Plume 2 copie tes réglages, ton dictionnaire, ton historique
et tes compteurs, sans toucher à l'ancienne version. Les deux peuvent rester installées ; ne les laisse pas tourner
en même temps avec la même touche de dictée.

## Utiliser

| | Mac | Windows |
|---|---|---|
| Dicter | Maintenir **Fn**, relâcher pour insérer | Maintenir **Ctrl+Windows**, relâcher pour insérer |
| Mains libres | Deux appuis rapides, ou touche + Espace ; un appui pour finir | pareil |
| Mode commande (transformer la sélection, ou écrire un texte d'après une consigne) | Touche + **Ctrl** | Touche + **Maj** |
| Annuler | **Échap** | **Échap** |
| Recoller la dernière dictée | **Ctrl+Cmd+V** | **Alt+Maj+V** |

La touche de dictée se change dans les Réglages. Une petite pastille en bas de l'écran montre ce que fait Plume ;
elle se clique pour dicter en mains libres, pour finir ou pour annuler.

## Confidentialité

Le son et la transcription ne quittent jamais ton ordinateur. Le nettoyage par IA, facultatif, envoie le *texte*
d'une dictée au moteur que tu choisis :

| Moteur | Où part le texte |
|---|---|
| Règles seulement | nulle part |
| Claude par Claude Code | chez Anthropic, par le CLI Claude Code et ton abonnement |
| Claude par clé API | chez Anthropic, avec ta clé (rangée dans le trousseau du système) |
| Modèle local | un serveur sur ta machine (Ollama, LM Studio, llama-server) |

Le journal de Plume note des longueurs et des durées, jamais le texte d'une dictée.

## Vitesse

Plume mesure la machine au démarrage et s'adapte : nombre de fils de calcul, fenêtre de Whisper raccourcie sur les
machines lentes, et, avec le réglage « Automatique », un modèle plus léger quand le grand ferait attendre plus de
2,5 secondes. Un modèle qui n'a pas servi depuis un moment refroidit sur une machine à court de mémoire : Plume le
réveille dès que tu commences une dictée, pendant que tu parles. Les mesures et la méthode :
[docs/benchmarks.md](docs/benchmarks.md) (en anglais).

## État

Plume 2 réécrit une app Mac utilisée tous les jours depuis octobre 2026. Ce qui est vérifié, et ce qui ne l'est pas
encore, est dit sans détour dans la section « Status » du [README anglais](README.md#status) : la version Windows
compile et ses briques sont testées, mais personne ne l'a encore utilisée au quotidien. Si tu l'essaies, la page
Diagnostic a un bouton « Copier le rapport » : c'est ce qu'il y a de plus utile à envoyer.

## Licence

[MIT](LICENSE).
